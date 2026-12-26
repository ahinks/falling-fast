"""Per-run bridge from the streaming planner to an acknowledging client."""

import asyncio
import base64
import math
import os
import time
import uuid
from contextlib import suppress
from dataclasses import replace
from io import BytesIO

from PIL import Image
from .. import draw, undo
from ..act.quartz import DryRunBackend
from ..act.executor import Executor, ExecResult
from ..brain import until
from ..brain.loop import STOPPED_BEFORE_SEND, Brain
from ..clock import ActionTiming
from ..commands import (
    BRAIN_VERBS,
    COORD_VERBS,
    ELEMENT_REF_VERBS,
    GUIDE_VERBS,
    MUTATING,
    Command,
    Rejected,
    command_element,
    describe_command,
    element_dialog,
    parse_line,
    quote,
)
from ..elements import _clean_text
from ..platforms import resolve_platform
from ..act.keys import normalize_key
from ..safety import one_yes
from ..safety.everyday import THUNAR_LIST, icons_unlisted, opens
from ..safety.gate import MODIFIER_KEYS, TEXT_VERBS, UNKNOWN_FOCUS, SafetyGate, _unside
from ..tasks.learned import OWN_DESKTOP, Recorder
from ..tasks.routines import Recording


def target(cmd, frame):
    if cmd.verb in ELEMENT_REF_VERBS:
        el = cmd.args["element"]
        return dict(x=el["x"] + el["w"] // 2, y=el["y"] + el["h"] // 2, display=frame.meta.get("display", 0))
    if cmd.verb not in COORD_VERBS:
        return None
    a = cmd.args
    return dict(
        x=a.get("x", a.get("x1")),
        y=a.get("y", a.get("y1")),
        display=frame.meta.get("display", 0),
    )


CLIPBOARD_NOTICE = "I copied a picture to your clipboard. It replaced what you had copied before."

# Windows Drive types one character per SendInput call with a 15 ms pause
# (keys.rs TYPE_GAP_MS, public #939, #1129): 1,000 characters take about 15 s,
# inside the 30 s the brain waits for a command. A longer line is refused here
# before it gets a command id, and the model is told to split it.
WINDOWS_DRIVE_TYPE_CHARS = 1_000


def type_too_long(cmd: Command, mode: str, platform: str | None) -> str | None:
    """The refusal for a Windows Drive `type` line over
    WINDOWS_DRIVE_TYPE_CHARS characters, else None."""
    if cmd.verb != "type" or mode != "drive" or resolve_platform(platform) != "windows":
        return None
    n = len(cmd.args.get("text", ""))
    if n <= WINDOWS_DRIVE_TYPE_CHARS:
        return None
    return (
        f"type of {n} characters refused: Windows Drive types at most {WINDOWS_DRIVE_TYPE_CHARS} "
        f"characters in one type line. Nothing was typed. Split the text into type lines of at most "
        f"{WINDOWS_DRIVE_TYPE_CHARS} characters each."
    )


def _presses_point(cmd) -> bool:
    """A line that presses somewhere on screen: a click, a drag, the mouse button."""
    return cmd.verb in ("click", "double", "drag") or (
        cmd.verb in ("hold", "release") and cmd.args.get("key") == "mouse"
    )


def crop_png(frame, a):
    """`copy X Y W H`: that region of `frame` as a base64 PNG with its size,
    clipped to the frame, or None when nothing of it is inside."""
    try:
        img = Image.open(BytesIO(frame.jpeg))
        box = (max(0, a["x"]), max(0, a["y"]), min(img.width, a["x"] + a["w"]), min(img.height, a["y"] + a["h"]))
        if box[2] - box[0] < 2 or box[3] - box[1] < 2:
            return None
        crop = img.crop(box).convert("RGB")
        buf = BytesIO()
        crop.save(buf, "PNG")
    except Exception:
        return None
    return dict(png=base64.b64encode(buf.getvalue()).decode("ascii"), width=crop.width, height=crop.height)


# Coordinate lines that post no input and read the turn's own frame (the
# brain crops inspect's zoom from it before the client runs the line): a
# screen that changed since cannot make them act on the wrong thing.
READS_ITS_FRAME = frozenset({"inspect"})


def stale(cmd, frame, latest, now):
    if cmd.verb in ELEMENT_REF_VERBS:
        return False  # the client re-reads the element itself before acting
    if cmd.verb in READS_ITS_FRAME:
        return False  # posts no input; its zoom comes from the turn's own frame (public #938)
    point = target(cmd, frame)
    if not point or latest is frame or now - frame.t <= 1.5:
        return False
    if (frame.width, frame.height, frame.meta.get("display")) != (
        latest.width,
        latest.height,
        latest.meta.get("display"),
    ):
        return True
    if frame.jpeg == latest.jpeg:
        return False
    x, y = point["x"], point["y"]
    u, v = cmd.args.get("x2", x), cmd.args.get("y2", y)
    box = (min(x, u) - 8, min(y, v) - 8, max(x, u) + 9, max(y, v) + 9)

    def pixels(f):
        with Image.open(BytesIO(f.jpeg)) as im:
            return im.crop(box).tobytes()

    return pixels(frame) != pixels(latest)


def _reported_name(name: str) -> str:
    """A client's held-key name as the gate names it: mouse_left -> mouse,
    ctrl -> control, alt -> option, win -> cmd, rightctrl -> control. A name
    normalize_key does not know stays as sent, lowercased."""
    k = name.strip().lower()
    if k.startswith("mouse"):
        return "mouse"
    return _unside(normalize_key(k) or k)


# A dialog a line opens is up within this time, before a question about the
# next line is dropped (WireGate.everyday).
SHOWS_S = 0.3
# How long that look at the app may take on a busy PC (a full sheet: 2 s).
LOOK_S = 4.0
# How long a question stays open. In tabs and on a desktop of its own the
# assistant holds nothing the user needs, so a missed question waits for them. On
# the user's own screen the target may be gone by then.
ANSWER_S = 60
ANSWER_LATER_S = 600


class WireGate(SafetyGate):
    def __init__(self, session, decider):
        self.s = session
        cfg = session.cfg
        live = session.mode != "dry-run"
        super().__init__(
            decider,
            live=live,
            confirm=self.ask,
            threshold=cfg.risk_threshold,
            timeout_s=cfg.risk_timeout_s,
            # risk_check = "off" only applies to dry runs. In background and
            # drive mode, sends, deletes, purchases, payments and credentials
            # are always risk-checked, whatever the config file says; they ask
            # first unless the user turned confirmations off in the app.
            mode=cfg.risk_check if not live else "mutating",
            confirmations=getattr(session, "confirmations", True),
            hard_blocks=cfg.hard_blocks,
            platform=getattr(session, "platform", None),
            fast_path=cfg.risk_fast_path,
        )

        self.held = session.held
        self.line = session.typed_line
        self.yeses = one_yes.OneYes()
        self.unanswered = None  # why the last question got no yes, for the user

    def reported_held(self) -> set[str]:
        """Keys the client says are down (client.state `held`), named as the
        gate names them (mouse_left is the mouse). The Windows and Linux
        clients send ctrl, alt and win, the gate's rules say control, option
        and cmd, so each name goes through normalize_key and loses its side
        (rightctrl is control). A report the gate cannot read counts as every
        modifier held."""
        names = self.s.state.get("held") or []
        if not isinstance(names, list) or not all(isinstance(k, str) for k in names):
            return set(MODIFIER_KEYS)
        return {_reported_name(k) for k in names}

    # The gate's own held set holds only keys it approved; the client
    # reports what is really down. After a desync (a reconnect with cmd
    # still down, the set cleared on Paused or Listening) either can miss a
    # key, so a key either one holds counts: `press delete` under a reported
    # cmd asks like `press cmd+delete`.
    def held_keys(self, held=()):
        return super().held_keys(set(held) | self.reported_held())

    def mouse_held(self, held=()):
        return super().mouse_held(set(held) | self.reported_held())

    async def ask(self, cmd, verdict):
        s = self.s
        key = uuid.uuid4().hex
        await s.label("Waiting for you")
        # A floor on the target names what the line lands on: `press space
        # (button "Delete selected")`, `press #2 (button "OK" in dialog ...)`.
        target = (
            verdict.reason.removeprefix("target is ")
            if verdict.reason.startswith("target is ")
            else (verdict.reason if verdict.reason.startswith("the focused element") else "")
        )
        what = f"{cmd.raw} ({target})" if target else describe_command(cmd)
        dialog = "" if target else element_dialog(command_element(cmd) or {})
        if dialog:  # OK to what: the box's own words
            what += f" in dialog {quote(dialog[:200])}"
        if self.one_yes_key(cmd, verdict):
            what += f". {one_yes.NOTE}"
        waits = s.browser or s.own_desktop
        longest = ANSWER_LATER_S if waits else ANSWER_S
        s.asking = key
        approved = await s.request(
            key,
            "confirm.request",
            longest,
            confirm_id=key,
            cmd_id=s.cmd_id,
            summary=what + (" (held: " + ", ".join(sorted(self.held)) + ")" if self.held else ""),
            countdown_s=longest,
            **({"waits": True} if waits else {}),
        )
        s.asking = None
        if approved is None:
            minutes = longest // 60
            self.unanswered = (
                f"it asked you about a step and got no answer for {minutes} minute{'s' if minutes > 1 else ''}. "
                "That step was not done"
            )
        elif approved is not True:
            self.unanswered = "you said no to a step. That step was not done"
        await s.label("Working")
        return approved is True

    def one_yes_key(self, cmd, v):
        """Which yes this line needs, when it is one that may count again (one_yes.py)."""
        if v.action not in ("confirm", "allow") or not (v.reason.startswith("target is button") or v.risk is not None):
            return None
        s, name = self.s, one_yes.books_only(cmd)
        place = s.learned_place() if name else None
        if place == OWN_DESKTOP:
            place = s.ax_app and f"{OWN_DESKTOP} {s.ax_app}"
        # Words the user adds make it another job: its first Book asks again.
        return (place, name, s.added.count if s.added is not None else 0) if place else None

    def booking(self):
        table = self.s.elements.latest
        return one_yes.form_of(table.elements.values() if table is not None else (), self.yeses.typed)

    async def everyday(self, cmd, v):
        """`v`, or allow when it is only a doubt and the app the keys go to
        now is an everyday one (safety/everyday.py). What the last line opened
        gets a moment to show first: a dialog must be seen before Return."""
        s = self.s
        if v.action != "confirm" or v.doubt is None or s.cfg.ask_in_everyday_apps or s.browser:
            return v
        if s.mode != "background" or "ax.query" not in s.capabilities:
            return v
        if opens(cmd):
            return self.settle(cmd, v, None, [])
        await asyncio.sleep(min(SHOWS_S, max(0.0, getattr(s, "focus_moved_t", 0.0) + SHOWS_S - time.monotonic())))
        s.ax_app = None
        try:  # not `read_ax`, which gives up after 0.3 s: this is still quicker than asking
            elements = await s.ax_query(LOOK_S)
        except Exception:
            elements = None  # unread: it asks
        settled = self.settle(cmd, v, s.ax_app, elements or [])
        box = next((d for el in elements or [] if (d := element_dialog(el))), "")
        if settled.action == "confirm" and box and settled.reason == UNKNOWN_FOCUS:
            settled = replace(settled, reason=f"the focused element is in dialog {quote(box[:200])}")  # yes to what
        return settled

    async def finalize(self, cmd, v):
        v = await self.everyday(cmd, self.ordered_verdict(cmd, v))
        s = self.s
        key = self.one_yes_key(cmd, v) if v.action == "confirm" else None
        form = self.booking() if key else None
        if key and self.yeses.covers(key, form):
            v = replace(v, action="allow", asked=True, reason=f"your yes for {key[1]!r} counts until the task is done")
        await s.emit(
            "computer.safety.finished",
            cmd_id=s.cmd_id,
            outcome="block" if v.action == "deny" else v.action,
            risk=v.risk,
            reason=v.reason,
        )
        v = await super().finalize(cmd, v)
        if v.action == "allow":
            if key:
                self.yeses.ran(key, form)
            elif cmd.verb in TEXT_VERBS or cmd.verb == "el_type":
                self.yeses.typed.append(cmd.args["text"])
        return v


class DryRunOnly(ValueError):
    """A scripted (fake:) planner asked to act outside dry-run."""

    MESSAGE = (
        "The Demo model is scripted and runs in dry-run only. "
        "Switch to Dry-run, or pick a real model for Background or Drive."
    )

    def __init__(self, message: str = MESSAGE):
        super().__init__(message)


# How the apps name each keyed vendor (Settings > Models).
VENDOR_NAMES = {
    "openrouter": "OpenRouter",
    "openai": "OpenAI",
    "anthropic": "Anthropic",
    "gemini": "Gemini",
    "deepseek": "DeepSeek",
    "vercel": "Vercel AI Gateway",
    "typesafe": "Typesafe",
}


class MissingKey(ValueError):
    """The chosen model needs an API key that is not set (code `missing_key`).

    The message leads with "No key for <provider>." so it survives the Mac
    overlay's 40 characters."""

    def __init__(self, vendor: str, env: str, platform: str | None = None):
        """`platform`: the client's, from session.create (the Mac app sends none)."""
        self.vendor, self.env = vendor, env
        name = VENDOR_NAMES.get(vendor, vendor)
        if os.environ.get("FALLINGFAST_APP_KEYS") is not None:
            # FallingFast.app started this brain (cli.APP_KEYS_ENV) and strips
            # inherited keys from it: a variable would never reach it.
            super().__init__(f"No key for {name}. Paste it in Settings > Models.")
        elif platform == "windows":
            # The Windows client has no settings screen. The brain keeps the
            # user's environment, and setx keeps the key for every later start.
            super().__init__(
                f"No key for {name}. Run setx {env} <your key> in a terminal, then start Falling Fast again."
            )
        elif platform == "linux":
            super().__init__(
                f"No key for {name}. Run export {env}=<your key>, then start Falling Fast from that terminal."
            )
        else:
            super().__init__(f"No key for {name}. Add it in Settings > Models, or export {env}=<your key>.")


SCRIPTED_VENDORS = {"fake"}


def scripted(spec: str | None) -> bool:
    """True for providers that replay a fixed script instead of looking at the screen."""
    return (spec or "").partition(":")[0].strip().lower() in SCRIPTED_VENDORS


class WireSink(Executor):
    def __init__(self, session, scripted=False):
        super().__init__(DryRunBackend(), session.clock)
        self.s = session
        # Set when a scripted planner drives this sink: its lines never leave dry-run.
        self.scripted = scripted
        self.clipboard_said = False
        # The brain's stop check (SessionBrain sets it): asked again after the
        # last await before a line is posted.
        self.stopping = lambda: False
        self.releasing = lambda: False

    async def execute(self, cmd, frame):
        s = self.s
        if self.scripted and not s.scripted_ok(s.mode):
            return ExecResult(cmd, error="dry_run_only")
        if s.mode == "guide" and cmd.verb not in GUIDE_VERBS:
            # The brain refuses these first; this holds even if a caller skips it.
            return ExecResult(cmd, error="guide_mode: Guide never acts")
        if cmd.verb == "say":
            await s.emit("say", text=cmd.args["text"])
        if cmd.verb == "task":
            await s.publish_tasks()
        if s.local:
            s.sent_cmd_id = s.cmd_id  # runs here, in the brain: not withdrawn
            res = await super().execute(cmd, frame)
            if cmd.verb == "scroll" and res.error is None:
                s.last_scroll = (s.clock.now(), cmd.args["dx"], cmd.args["dy"])
            return res
        s.validate_mode(s.mode)
        if stale(cmd, frame, s.ring.newest(), s.clock.now()):
            return ExecResult(cmd, error="stale_target")
        if cmd.verb == "inspect":
            await s.emit("ink.draw", shape="rect", params=cmd.args, color="#4285ff", ttl_ms=1200)
        item = dict(
            cmd_id=s.cmd_id,
            line=cmd.raw,
            seq=frame.seq,
            frame_seq=frame.seq,
            mode=s.mode,
        )
        if point := target(cmd, frame):
            item["target"] = point
        if s.browser:  # the extension runs what was parsed here: one grammar
            item["parsed"] = dict(verb=cmd.verb, args={k: v for k, v in cmd.args.items() if k != "element"})
        if cmd.verb == "copy":
            # The picture is cut from the frame the model looked at, so it is
            # exactly what it asked for and nothing the client did not send.
            image = crop_png(frame, cmd.args)
            if image is None:
                return ExecResult(cmd, error="bad_command: nothing to copy in that region")
            item["image"] = image
        if cmd.verb in ELEMENT_REF_VERBS:
            if cmd.args.get("table") is None:
                return ExecResult(cmd, error="no element table")
            # The client resolves #N in this table and re-reads the element.
            item["element"] = dict(table=cmd.args["table"], n=cmd.args["el"])
            if cmd.args.get("ax_only"):
                # The line took the gate's fast path: no click or keys at the
                # element's centre if AX focus fails (ax_focus_failed).
                item["ax_only"] = True
        decided = s.clock.now()
        await s.label("Working")
        if self.stopping():
            # A stop or interrupt landed while the label went out: post nothing.
            return ExecResult(cmd, error=STOPPED_BEFORE_SEND)
        if cmd.verb != "release" and not self.releasing() and s.frame_hold(frame) is not None:
            # A hold can arrive during the gate, confirmation or label. Even
            # after recovery this line still belongs to its pre-hold frame.
            return ExecResult(cmd, error=s.held_message())
        s.sent_cmd_id = s.cmd_id
        reply = await s.request(s.cmd_id, "computer.commands", 30, cmds=[item])
        if not reply or reply.get("ok") is not True:
            return ExecResult(cmd, error=(reply or {}).get("error") or "no acknowledgement")
        if cmd.verb in MUTATING:
            acked = s.clock.now()
            s.acted.append((acked, cmd.verb, cmd.raw))
            s.action_times.append(
                dict(
                    line=cmd.raw,
                    frame_t=frame.t,
                    decided_t=decided,
                    posted_t=client_to_session(reply.get("at"), s.ring.newest()),
                    acked_t=acked,
                )
            )
        if cmd.verb == "copy" and s.mode != "dry-run" and not self.clipboard_said:
            # The picture replaced whatever the user had copied: say so, once per task.
            self.clipboard_said = True
            await s.emit("say", text=CLIPBOARD_NOTICE)
        if cmd.verb == "scroll":  # "again" / "a little more" repeat it (instant.py)
            s.last_scroll = (s.clock.now(), cmd.args["dx"], cmd.args["dy"])
        at = reply.get("at")
        client_t = (
            float(at) if isinstance(at, (int, float)) and not isinstance(at, bool) and math.isfinite(at) else None
        )
        result = ExecResult(cmd, posted_t=s.clock.now(), posted_client_t=client_t)
        observed = reply.get("observed")
        if cmd.verb == "open" and isinstance(observed, dict) and observed.get("open") in OPEN_KINDS:
            result.opened_kind = observed["open"]
        if cmd.verb == "find" and isinstance(observed, dict):
            n, at_n = observed.get("found"), observed.get("place")
            if type(n) is int and type(at_n) is int and 0 < at_n <= n:
                result.found = (at_n, n)
        if cmd.verb == "open" and (s.mode == "drive" or s.own_desktop) and isinstance(observed, dict):
            display = observed.get("opened_app")
            if isinstance(display, str) and display.isprintable() and len(display) <= 256:
                result.opened_app = display
        return result


# Client refusals the planner can work around. Nothing was posted for any of
# them, so another turn is safe. A safety denial, a failed post or anything
# unknown still stops the task, and so does every refusal in Drive mode, where
# the real pointer and keyboard are in play.
# What a client's `observed.open` may say an `open` opened (docs/PROTOCOL.md).
OPEN_KINDS = frozenset({"app", "folder", "url", "draft"})

RECOVERY_HINTS = {
    "no_target_app": 'no app is receiving input yet. Write open "App name" for the app you need, or click '
    "inside one of its windows first; system-wide shortcuts such as Spotlight do not work here.",
    "open_not_found": "no app or folder has that name on this computer. Use the exact app name, or do the job "
    "in an app that is already open.",
    "open_in_use": "that app is open on the user's own desktop and allows one copy, so it cannot open here. Use "
    "another app, or ask them with say to close it there; for web pages they can switch to Browser mode.",
    "open_no_window": "that app ended without showing a window. Try another app.",
    "open_not_here": "that cannot run on your own desktop (Store apps such as the new Notepad and Calculator, "
    "File Explorer and terminals). Use another app, or ask the user with say to turn Own desktop off.",
    "off_target_app": "this session is limited to one app, so another app or a folder cannot be opened. Do the "
    "task inside the shared app, or tell the user with say what you need them to share.",
    "secure_field": "passwords, card numbers and codes are for the user to type. Ask them with say to do it in "
    "that tab, then stop.",
    "file_choice": "only the user can choose a file. Ask them with say to do it in that tab, then stop.",
    "blocked_site": "the user does not let you use that site. Do the task without it, or tell them with say.",
    "element_choice": 'that is a list of choices. Pick one with type #N "its name", exactly as the page lists it.',
    "value_not_accepted": "that field did not take the value. Write a date as YYYY-MM-DD, a time as HH:MM, "
    "a month as YYYY-MM, a week as YYYY-Www, a colour as #rrggbb and a slider as a number in its range.",
    "not_a_field": "that control does not take text. Press it, or use another one from this turn's list.",
    "page_failed": "the page did not load. Check the address, or try another site.",
    "words_not_found": "those words are not here. Try fewer or other words, another page, or scroll: a long list may "
    "name only the rows it shows.",
    "cannot_scroll_to": "this app does not scroll to its items when asked. Use scroll.",
    "not_offered": "that control does not take this. Use another one from this turn's list, such as the field "
    "or button right next to it, or click it by its position.",
    "element_disabled": "that element is disabled right now. Look at the screenshot for what must happen first.",
    "element_covered": "something is in front of that element, such as an open dialog. Deal with that first, "
    "using this turn's list.",
    "off_target_element": "that element is not in the app you are working in. Use the elements listed this turn.",
    "background_focus": "focusing that element would bring its app to the front, which Background mode never "
    "does. Click it by its position, or type into it with type #N; if it really needs focus, say so with say "
    "and ask the user to switch to Drive mode.",
}
NEW_DIALOG = (
    "A dialog opened while you wrote your reply, so none of its lines ran. See to the dialog, then write them again."
)
NEW_DIALOG_LATER = (
    "A dialog opened while you wrote your reply, so the rest of its lines did not run. What you typed just before may "
    "have gone into the dialog. See to the dialog, check what is there, then write what is missing again."
)
# Lines that open no dialog themselves: one that turns up after them came by itself.
OPENS_NOTHING = {"tab", "shift+tab", "left", "right", "up", "down"}
MAX_RECOVERIES = 2  # refusals in a row before the task stops
FOCUS_REPORT_LAG_S = 1.2  # a client.state this long after a focus move reflects it


def _cmd_serial(cmd_id) -> int:
    """c_000000000012 -> 12; 0 for anything else (no command run yet)."""
    if isinstance(cmd_id, str) and cmd_id.startswith("c_") and cmd_id[2:].isdigit() and len(cmd_id) <= 24:
        return int(cmd_id[2:])
    return 0


def recoverable(error, mode):
    """The planner hint for a client refusal it may recover from, else None."""
    if not isinstance(error, str):
        return None
    code = error.split(":")[0].strip()
    if error.startswith("bad_command: the element has no "):
        code = "not_offered"  # backend.rs NOT_OFFERED: it was asked, and nothing was done
    # A search that comes up empty touched nothing, in Drive as well.
    if mode not in ("background", "dry-run") and code not in ("words_not_found", "cannot_scroll_to"):
        return None
    return RECOVERY_HINTS.get(code)


def client_to_session(at, frame):
    """A client-clock time on the session clock, offset by the newest frame
    (its client timestamp vs when it reached the brain; on loopback the
    upload time, a few ms, is the error). None without both."""
    client_ts = frame.meta.get("client_ts") if frame is not None else None
    if not isinstance(at, (int, float)) or not isinstance(client_ts, (int, float)):
        return None
    return at + (frame.t - client_ts)


class SessionBrain(Brain):
    recording: Recording | Recorder | None = None
    undo_log: undo.Done | None = None  # what "undo that" can go back on
    _recoveries = 0
    _acted_on = None  # the list the last line that may open a dialog was written for
    _ran_on = None  # the list the last line that did anything was written for
    stops_on_refused_line = False  # _dispatch below stops or recovers on each line

    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        if isinstance(self.executor, WireSink):
            self.executor.stopping = self._stopping
            self.executor.releasing = lambda: self._releasing

    def frontmost_app(self):
        """The client's last report (client.state); None in Private mode when
        another app is in front, or before the first report."""
        name = self.executor.s.state.get("frontmost_app")
        return name if isinstance(name, str) else None

    def notes_app(self):
        """The target app when the session has one (input goes only there),
        else the app the client reports in front."""
        return self.executor.s.target_app or self.frontmost_app()

    def clicks_keep_app(self):
        """Keys go to the target's process whatever a click hits: Background
        mode with a target app, or Private capture (Drive posts keys to the
        target's pid there). In Drive with Screen capture, or without a
        target, keys follow the app in front or the app last pointed at, and a
        click on a covered part of a window moves them."""
        s = self.executor.s
        return bool(s.target_app) and (s.mode == "background" or bool(s.private_capture))

    async def front_bundle(self):
        """The bundle id the client reports for the app input goes to
        (client.state `frontmost_bundle`: in Private mode the target's, only
        while it is in front). Trusted only from a report whose focus was read
        after the last command this session sent finished (`after_cmd` is that
        command): an older one may name Notes while a scroll since sent keys
        to Slack (a move or scroll does not mark focus as moved). No report
        that fresh: None, and Return asks."""
        s = self.executor.s
        bundle = s.state.get("frontmost_bundle")
        if not isinstance(bundle, str) or len(bundle) > 255 or self.client_focus() is None:
            return None
        focus = s.state.get("ax_focus")
        if not isinstance(focus, dict) or _cmd_serial(focus.get("after_cmd")) != s.serial:
            return None
        return bundle

    def _note_focus_moved(self):
        # Kept on the session, not this brain: each task (and each Insert)
        # gets a new brain, and the client's report may predate any of them.
        super()._note_focus_moved()
        s = self.executor.s
        s.focus_moved_t = self._focus_moved_t
        s.focus_moved_serial = s.serial

    def client_focus(self):
        """The focused element of the target app (the frontmost app without
        one) from the client's last client.state `ax_focus`: {role, title,
        context?}, where context is the title and text of the dialog around
        it. Untrusted app text, read only by the safety gate.

        None when the report may predate the last line that moved focus.
        `after_cmd` names the last command the client had run when it started
        reading focus; a focus-moving line with a later id makes the report
        stale however recently it arrived (a slow read reports old focus).
        A report without `after_cmd` counts only before any line moved focus.
        Also, a report counts only once it arrived FOCUS_REPORT_LAG_S after
        that line ran."""
        s = self.executor.s
        if getattr(s, "state_t", 0.0) < getattr(s, "focus_moved_t", 0.0) + FOCUS_REPORT_LAG_S:
            return None
        f = s.state.get("ax_focus")
        if not isinstance(f, dict):
            return None
        after = _cmd_serial(f.get("after_cmd"))
        if after < getattr(s, "focus_moved_serial", 0) or after > s.serial:
            # Older than the last focus move, or naming a command this
            # session never sent (c_999999999999): not a report to trust.
            return None
        role, title, context = (_clean_text(f.get(k)) for k in ("role", "title", "context"))
        if not role:
            return None
        el = {"role": role[:64]}
        if title:
            el["title"] = title
        if context:
            el["dialog"] = context
        return el

    async def _dispatch(self, cmd, timing, frame, assessment=None, plan=None):
        if cmd.verb == "point" or cmd.verb in BRAIN_VERBS or self.refuses(cmd):
            # Not sent to the client: the pointer lane returns lines, and each
            # one comes back through this method (cmd id, gate, client ack).
            # Guide mode refuses acting lines before they get a command id.
            # `until` waits here in the brain.
            return await Brain._dispatch(self, cmd, timing, frame, assessment, plan)
        s = self.executor.s
        if (self.interrupted.is_set() or self.killswitch.stopped) and not self._releasing:
            self._not_run(cmd)
            if assessment:
                assessment.cancel()
            return
        if until.skips(self, cmd, timing, assessment):
            return  # written for the screen before an `until`: no command id
        if self.refuses_draw(cmd, timing, assessment):
            return  # over a limit or not drawable on this client: no command id, the run goes on
        if self.skips_past_stroke_limit(cmd, timing, assessment):
            return  # past this turn's mouse-drawing limit: no command id, the run goes on next turn
        if self.refuses_long_type(cmd, timing, assessment):
            return  # too long for Windows Drive: no command id, the model splits it next turn
        if self.refuses_for_a_new_dialog(cmd, timing, assessment):
            return  # planned without it: no command id, the model sees it next turn
        if cmd.verb in MUTATING:
            self._ran_on = self.table
            typed = cmd.verb == "type" and "\n" not in str(cmd.args.get("text", ""))
            if not typed and not (cmd.verb == "press" and " ".join(cmd.raw.lower().split()[1:]) in OPENS_NOTHING):
                self._acted_on = self.table
        if not s.local:
            self.executor.held.keys = list(s.state.get("held", []))
        s.serial += 1
        s.cmd_id = f"c_{s.serial:012d}"
        # Where the line will act, so the overlay can fly there while the gate
        # decides (feedback only: nothing is posted before the gate allows it,
        # and a denied or stopped line never reaches the client).
        preview = target(cmd, frame) if cmd.verb in MUTATING and cmd.verb != "copy" and s.mode != "guide" else None
        cmd_id = s.cmd_id
        if preview:
            await s.emit("computer.safety.started", cmd_id=cmd_id, target=preview, frame_seq=frame.seq)
        else:
            await s.emit("computer.safety.started", cmd_id=cmd_id)
        try:
            await super()._dispatch(cmd, timing, frame, assessment, plan)
        finally:
            if preview and s.sent_cmd_id != cmd_id:
                # It showed where it would act but never went out (blocked,
                # declined, stale target, repeat guard, stopped): the client
                # takes the overlay back instead of leaving it on that target.
                with suppress(Exception):
                    await s.emit("computer.safety.finished", cmd_id=cmd_id, withdrawn=True)
        timing.extra["cmd_id"] = s.cmd_id
        await self.report(timing)
        if timing.extra.get("repeat_skipped") or timing.extra.get("skipped"):
            # The repeat guard skipped it, or a stop landed while it was gated
            # and it was never sent: the stop or interrupt already in force
            # decides what happens next.
            return
        error = timing.extra.get("error")
        if error and (cmd.verb in draw.ALL_DRAW_VERBS or cmd.verb in READS_ITS_FRAME):
            # A drawing the client could not show (over a password field, too
            # many on screen, drawing paused), or an inspect the client failed:
            # the model gets the feedback line, nothing was acted on, the run
            # goes on. Interrupting here dropped the turn's `done` (public #938).
            return
        if timing.extra.get("not_mine"):
            # Another tab's item: nothing was sent, the rest of this reply is
            # skipped, and the model is told which are its own. A tab that
            # does nothing else ends as stuck (REFUSED_TURNS_LIMIT).
            self._done_summary = None
            self.interrupt("command rejected")
            return
        if error or timing.extra.get("verdict") == "deny":
            self._done_summary = None
            # A previous click may have succeeded. Its screen cannot verify the refused step.
            self._refused_turn = True
            self.interrupt("command rejected")
            if not error and self.added.new:
                pass  # the user answered the question with other words: the task goes on with those
            elif error == "stale_target":
                if not await s.ring.wait_for(lambda f: f.seq > frame.seq, 5):
                    self.killswitch.trigger("no fresh frame")
            elif (hint := recoverable(error, s.mode)) and self._recoveries < MAX_RECOVERIES:
                # The client refused the line and posted nothing: tell the
                # planner why and let it try another way on the next turn.
                self._recoveries += 1
                if cmd.verb == "find" and icons_unlisted(self._opened or self.notes_app()):
                    hint = THUNAR_LIST.strip()
                self.feedback.append(f"{cmd.raw} did not run ({error.split(':')[0]}): {hint}")
            else:
                self.killswitch.trigger(self.why_stopped(error))
        elif cmd.verb == "note":
            await s.publish_tasks()
        elif cmd.verb in MUTATING:
            self._recoveries = 0
            if timing.extra.get("verdict") in ("allow", "confirm"):
                hit = None
                if cmd.verb in COORD_VERBS:
                    x, y = ("x1", "y1") if cmd.verb == "drag" else ("x", "y")
                    hit = self._hit(cmd.args[x], cmd.args[y])
                if self.recording is not None:
                    self.recording.acknowledge(cmd, hit, self.table)
                if self.undo_log is not None:
                    self.undo_log.add(cmd, hit, undo.place(s))

    def why_stopped(self, error) -> str:
        """Why a line that did not run ends the task, in the user's words. No
        text of the app or the model in it: this goes to History and the log."""
        if error:
            return f"a step could not be done ({str(error).split(':')[0].replace('_', ' ')[:60]})"
        return getattr(self.gate, "unanswered", None) or "a step was refused by the safety check"

    def refuses_long_type(self, cmd, timing, assessment) -> bool:
        """A Windows Drive `type` line over WINDOWS_DRIVE_TYPE_CHARS is refused
        before it gets a command id or reaches the gate. The rest of the turn
        is skipped (a Return after it must not submit half a text) and the
        model is told to split the line; refused too often in a row, the task
        stops, as for a client refusal."""
        s = self.executor.s
        why = type_too_long(cmd, s.mode, s.platform)
        if why is None:
            return False
        self.confirmed.append(f"type ({len(cmd.args['text'])} characters) (refused: too long for Windows Drive)")
        self.print(f"  REFUSED type of {len(cmd.args['text'])} characters: over {WINDOWS_DRIVE_TYPE_CHARS}")
        self._log("type_too_long", chars=len(cmd.args["text"]))
        self._refuse_unsent(cmd, timing, assessment, "type_too_long", why)
        return True

    def refuses_for_a_new_dialog(self, cmd, timing, assessment) -> bool:
        """A line of a reply, on the assistant's own desktop, when a dialog
        opened by itself after the list the model was shown. It would take the
        keys: LibreOffice's welcome box swallowed whole tables that way."""
        if (
            not self.cfg.own_desktop
            or cmd.verb not in MUTATING
            or cmd.verb in ("open", "copy")
            or cmd.raw.split() == ["press", "escape"]
            or self.elements is None
            or self.table is None
            or self._acted_on is self.table  # an earlier line may have opened it, to be filled in by this one
        ):
            return False
        now = self.elements.latest
        if now is None or now is self.table or self.table.has_dialog() or not now.has_dialog():
            return False
        self.confirmed.append(f"{cmd.raw} (not run: a dialog had opened)")
        self.print(f"  NOT RUN {cmd.raw}: a dialog opened after the list")
        self._log("new_dialog", raw=cmd.raw)
        self._refuse_unsent(
            cmd, timing, assessment, "new_dialog", NEW_DIALOG_LATER if self._ran_on is self.table else NEW_DIALOG
        )
        return True

    def _refuse_unsent(self, cmd, timing, assessment, what: str, why: str) -> None:
        """Stop this turn at a line that never went out, and tell the model."""
        self._not_run(cmd)
        if assessment is not None:
            assessment.cancel()
        timing.dispatched_t = self.clock.now()
        timing.extra["verdict"] = "deny"
        timing.extra[what] = True
        self._finish_timing(timing)
        self._done_summary = None
        self._refused_turn = True
        self.interrupt("command rejected")
        if self._recoveries < MAX_RECOVERIES:
            self._recoveries += 1
            self.feedback.append(why)
        else:
            self.killswitch.trigger("a step could not be done")

    async def report(self, timing):
        cmd_id = timing.extra.get("cmd_id")
        if cmd_id is None:
            # Refused in the brain before it got a command id (a system
            # shortcut in Background mode, guide mode, a drawing past its
            # limit): the client never ran it, so there is nothing to time.
            # Outside dry-run such a line still gets an app-response watcher,
            # and report_updates used to crash the task here (public #1226).
            return
        c = timing.clocks()
        await self.executor.s.emit(
            "clock.report",
            cmd_id=cmd_id,
            obs=c["observation"],
            net=c["transport"],
            inf=c["inference"],
            line=c["line"],
            disp=c["dispatch"],
            app=c["app_response"],
            fb=c["feedback"],
        )

    async def report_updates(self):
        """Re-send clocks that gained app response or feedback since."""
        for t in self.timings:
            if t.app_response_t is not None and t.extra.get("reported") != (
                t.app_response_t,
                t.feedback_t,
            ):
                await self.report(t)
                t.extra["reported"] = (t.app_response_t, t.feedback_t)

    async def _turn(self, turn):
        result = await super()._turn(turn)
        await self.report_updates()
        return result

    async def run(self, task):
        result = await super().run(task)
        await self.report_updates()
        return result

    async def raw(self, lines, listed=None, seen=None):
        """`listed`: the table an MCP client was shown, which its #N refer to.
        `seen`: the controls a line was aimed at (a workflow's `click <name>`)."""
        frame = self.ring.newest()
        if not frame or not lines:
            raise ValueError("need a frame and at least one command")
        # The table read for this frame, as a planner turn waits for it
        # (BrainLoop._turn): the client sends it just after the frame.
        table = await self.elements.wait_for(frame.seq, frame.width, frame.height) if self.elements else None
        commands = [parse_line(line, width=frame.width, height=frame.height, elements=table) for line in lines]
        for i, (c, line) in enumerate(zip(commands, lines), 1):
            if not isinstance(c, Command) or "\n" in line or "\r" in line:
                why = c.reason if isinstance(c, Rejected) else "one command a line"
                raise ValueError(f"nothing was run: line {i} ({line[:60]!r}) is no command: {why}")
        for c in commands:
            n = getattr(c, "args", {}).get("el")
            if n is not None and listed is not None and listed is not table and not listed.same(n, table):
                raise ValueError(f"#{n} is not what it was in the list you saw: call fallingfast_observe again")
        if any(c.verb == "find" for c in commands) and not self.cfg.find:
            raise ValueError("find works on web pages and in apps that list their controls, and this is neither")
        if any(c.verb == "until" for c in commands):
            raise ValueError("until works only inside a task")
        self.task = "Direct commands"
        if seen is None and not self.elements and any(_presses_point(c) for c in commands):
            # No element tables (no target app): ask what is there, or a click
            # on Send runs as a click on nothing in particular.
            seen = await self.executor.s.read_ax()
        self.seen = seen or []
        # Keys an earlier act holds down turn these lines into chords, as in a turn.
        self._planned_held = set(self.gate.held)
        with self.acting():
            try:
                for i, cmd in enumerate(commands, 1):
                    if self.elements:
                        # The gate names what a pixel click lands on from this
                        # table (`_plan`, then the name and dialog floors). A
                        # direct command has no task words for the offline
                        # decider to score, so without it a click on Send ran
                        # as an ordinary click (public #1573). Each line reads
                        # the table for the newest frame: an earlier line of
                        # the batch may have opened a dialog.
                        newest = self.ring.newest() or frame
                        self.table = await self.elements.wait_for(newest.seq, frame.width, frame.height)
                    t = self.clock.now()
                    await self._dispatch(cmd, ActionTiming(1, i, cmd.raw, frame.t, t, t, t, t), frame)
                    last = self.timings[-1].extra
                    if self.interrupted.is_set() or last["verdict"] == "deny" and not last.get("soft"):
                        break
            finally:
                # MCP act, Live act and Insert end here, and the caller then goes
                # back to Listening: never leave the mouse button down.
                await self._let_go_bounded("direct commands ended")
        return self.confirmed

    async def _release_after_stalled_move(self):
        """The move back stalled: send `release mouse` without waiting for
        its acknowledgement. The client runs lines in order, so the button
        goes up after the move, where it went down."""
        s = self.executor.s
        frame = self.ring.newest()
        if s.local or frame is None:
            return
        s.serial += 1
        s.cmd_id = f"c_{s.serial:012d}"
        item = dict(cmd_id=s.cmd_id, line="release mouse", seq=frame.seq, frame_seq=frame.seq, mode=s.mode)
        await s.emit("computer.commands", cmds=[item])
