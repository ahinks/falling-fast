"""WebSocket sessions and an owner-only local control channel.

POSIX uses a unix socket in ~/.fallingfast (0700). Windows has no asyncio unix
server, so there the control channel is a loopback TCP port; its port and a
random per-run token go to ~/.fallingfast/control-<port>.json, protected by the
user profile's ACLs, and every request must carry that token.
"""

import asyncio
import functools
import hashlib
import hmac
import itertools
import json
import logging
import os
import secrets
import struct
import sys
import tempfile
from pathlib import Path

from websockets.asyncio.server import serve as listen
from websockets.exceptions import ConnectionClosed

from ..browser.channel import BROWSER_OP, Channel
from ..safety.acting import SharedActing
from ..brain.added import CannotAdd
from .dispatch import DryRunOnly, MissingKey
from .scheduler import Scheduler
from .session import Session


def socket_path(port):
    directory = Path.home() / ".fallingfast"
    if sys.platform == "win32":
        directory.mkdir(parents=True, exist_ok=True)
        return directory / f"control-{port}.json"
    directory.mkdir(mode=0o700, exist_ok=True)
    info = directory.stat()
    if info.st_uid == os.getuid() and info.st_mode & 0o077 and not info.st_mode & 0o022:
        # Made earlier under the default umask: others could read it but never
        # write to it, so nothing can have been planted and tightening is safe.
        directory.chmod(0o700)
        info = directory.stat()
    if info.st_uid != os.getuid() or info.st_mode & 0o077:
        raise PermissionError("~/.fallingfast must be private (0700)")
    return directory / f"control-{port}.sock"


# The app that starts this brain puts a fresh random token here (public
# #958). Read once and removed from the environment, so programs the brain
# starts never inherit it; never logged, never written anywhere.
OWNER_TOKEN_ENV = "FALLINGFAST_OWNER_TOKEN"

# The token itself never crosses the socket. The app sends a fresh nonce and
# HMAC(token, APP_ROLE + nonce); the brain answers HMAC(token, BRAIN_ROLE +
# nonce) in session.created. Each side proves it holds the token, and the
# two labels keep one side's proof from being replayed as the other's.
OWNER_APP_ROLE = b"fallingfast owner app\n"
OWNER_BRAIN_ROLE = b"fallingfast owner brain\n"


def take_owner_token() -> str | None:
    token = os.environ.pop(OWNER_TOKEN_ENV, None)
    return token if token and len(token) >= 32 else None


def owner_proof(token: str, role: bytes, nonce: str) -> str:
    return hmac.new(token.encode(), role + nonce.encode(), hashlib.sha256).hexdigest()


def _valid_nonce(nonce) -> bool:
    return isinstance(nonce, str) and 32 <= len(nonce) <= 128 and nonce.isascii() and nonce.isalnum()


# Task ids stay numeric and fit a JSON safe integer, but each brain process
# starts in its own block: a random 35-bit prefix times the block size. A
# reconnect keeps counting from the same Hub, while an id from before a brain
# restart never names a newer task (public #1159). Hubs in one process get
# successive blocks so their ids cannot collide either.
_TASK_ID_BLOCK = 100_000
_TASK_ID_PREFIX_BITS = 35  # max id ~3.4e15, below 2**53
_PROCESS_TASK_BASE = secrets.randbelow(1 << _TASK_ID_PREFIX_BITS) * _TASK_ID_BLOCK
_HUB_TASK_BLOCKS = itertools.count()


HAND_OVER_S = 20  # for the browser to open a tab and show it
NOT_TAKEN = {
    "off": "the user has not let other AIs use their browser. They can turn on 'Let other AIs hand it tasks' in the "
    "Falling Fast side panel. Ask them; do not look for another way in",
    "agree": "the user has not agreed yet that what the browser shows goes to the AI model. They can press Agree in the "
    "Falling Fast side panel. Ask them; do not look for another way in",
    "busy": "all its helpers in the browser are busy: wait for one of your tasks to end",
    "failed": "the browser could not open a tab for this task",
}
BROWSER_WAIT_S = 70  # time to open the browser; without its bridge the extension tries each minute
BROWSER_SAY_S = 3  # that long before asking the user to open it
OPEN_BROWSER = (
    "Your browser is not connected yet. Open it, and I will start there. "
    "First time? Add the extension: Settings, Browser, Set up."
)
NO_BROWSER = (
    "Your browser did not connect. Is it open, with the Falling Fast extension on? "
    "To add the extension, open Settings, find Browser and press Set up."
)
NOT_TAKEN_FROM_YOU = {
    "off": "Your browser does not take tasks from the tray. Turn that on in its Falling Fast panel, under Tray and other AIs.",
    "agree": "One thing first: open the Falling Fast panel in your browser, read what goes to the AI model and press Agree.",
    "busy": "All three helpers in your browser are working. Wait for one to finish, or stop one.",
    "failed": "Your browser could not open a tab for this.",
}


def _task_id_start() -> int:
    # +1: never 0, even when the random prefix is 0 (code reads a task id 0 as no task).
    return _PROCESS_TASK_BASE + next(_HUB_TASK_BLOCKS) * _TASK_ID_BLOCK + 1


class Hub:
    def __init__(self, cfg, owner_token=None):
        self.cfg = cfg
        self.sessions = {}  # insertion-ordered set: control goes to the oldest
        self.browsers = {}  # the browser extension's sessions: control never goes to them
        self.shared_acting = SharedActing()  # the owning app's sessions that share one input lease
        self.scheduler = Scheduler(getattr(cfg, "data_dir", ""))  # for the owning app's sessions
        # A session that proves this token in session.create is the app that
        # started the brain: it may set the user's settings (Drive,
        # confirmations, the Live provider). A brain started with a token
        # serves that app only; a brain started by hand (no token) serves any
        # local client, and those can only make settings stricter.
        self._owner_token = owner_token
        # Task ids for every session of this brain: a reconnect starts a new
        # session but never reuses an id, so an MCP client polling an id from
        # before it gets "unknown task", not a newer task (public #1039). The
        # starting block is per process, so a task id from before a brain
        # restart cannot name a task of the new process either (public #1159).
        self.task_ids = functools.partial(next, itertools.count(_task_id_start()))
        self._hand_overs: dict[str, asyncio.Future] = {}  # asked of the browser, not answered yet
        self._nonces = set()  # owner nonces already used: a proof is good once
        self._control_tasks: set[asyncio.Task] = set()  # control requests in flight

    @property
    def owner_only(self) -> bool:
        return self._owner_token is not None

    def owner_proof(self, data) -> str | None:
        """The brain's answer when `data` proves the owner token, else None.
        Pops the owner fields so nothing after this sees them."""
        nonce = data.pop("owner_nonce", None)
        presented = data.pop("owner_proof", None)
        data.pop("owner_token", None)  # the old form: the raw token is no longer accepted
        token = self._owner_token
        if token is None or not _valid_nonce(nonce) or not isinstance(presented, str) or nonce in self._nonces:
            return None
        if not hmac.compare_digest(presented.encode(), owner_proof(token, OWNER_APP_ROLE, nonce).encode()):
            return None
        self._nonces.add(nonce)
        return owner_proof(token, OWNER_BRAIN_ROLE, nonce)

    def is_owner(self, data) -> bool:
        return self.owner_proof(data) is not None

    async def websocket(self, ws):
        if ws.request.path != "/v1/session":
            await ws.close(1008, "expected /v1/session")
            return
        await self.session(ws)

    async def session(self, ws, *, browser=False):
        """One client session over `ws`. browser: over the owner-only control
        channel, from the browser extension's bridge (fallingfast.browser)."""
        s = Session(self.cfg, ws, task_ids=self.task_ids)
        s.browser = browser
        s.on_hand_over = self.taken
        s.lend = None if browser else self.lend
        s.part = self.part if browser else None
        sessions = self.browsers if browser else self.sessions
        try:
            async with asyncio.timeout(10):
                raw = await ws.recv()
            if not isinstance(raw, str):
                raise ValueError
            first = json.loads(raw)
            if not isinstance(first["data"], dict):
                raise ValueError
            if first["type"] != "session.create":
                raise ValueError
            proof = self.owner_proof(first["data"])  # pops the owner fields before anything sees the data
            if proof is None and self.owner_only and not browser:
                # The app's brain: another local process or user gets no
                # session, so no planning on the user's keys and no notes.
                await ws.close(1008, "this brain serves only the app that started it")
                return
            s.owner = proof is not None
            s.owner_proof = proof
            s.shared_acting = self.shared_acting
            await s.create(first["data"])
            sessions[s] = None
            if s.owner and not browser:
                s.scheduler = self.scheduler
                await self.scheduler.attach(s)
            async for msg in ws:
                try:
                    await s.receive(msg)
                except CannotAdd as exc:
                    await s.emit("error", code="cannot_add", message=str(exc))
                except DryRunOnly as exc:
                    await s.emit("error", code="dry_run_only", message=str(exc))
                except MissingKey as exc:
                    await s.emit("error", code="missing_key", message=str(exc))
                except (
                    ValueError,
                    TypeError,
                    KeyError,
                    AttributeError,
                    RecursionError,
                    OverflowError,
                    SyntaxError,
                    struct.error,
                    OSError,
                ):
                    await s.emit(
                        "error",
                        code="bad_event",
                        message="Invalid event or busy session",
                    )
        except (ValueError, TypeError, KeyError, IndexError, RecursionError, TimeoutError):
            await ws.close(1008, "invalid session.create or missing consent")
        except ConnectionClosed:
            pass
        finally:
            sessions.pop(s, None)
            await self.scheduler.detach(s)
            await s.close()

    async def control(self, reader, writer, *, token=None):
        # Tracked so a brain shutdown can cancel it (cancel_control).
        task = asyncio.current_task()
        self._control_tasks.add(task)
        try:
            try:
                async with asyncio.timeout(5):
                    line = await reader.readline()
                req = json.loads(line)
                if token is not None:  # Windows loopback port: anyone local can connect
                    presented = req.pop("token", None) if isinstance(req, dict) else None
                    if not isinstance(presented, str) or not hmac.compare_digest(presented, token):
                        raise ValueError("unauthorized")
                if isinstance(req, dict) and req.get("op") == BROWSER_OP:
                    writer.write(b'{"value": "attached"}\n')
                    await writer.drain()
                    await self.session(Channel(reader, writer), browser=True)
                    return
                result = await self.route(**req)
            except ValueError as exc:
                result = {"error": str(exc)}
            except Exception:
                result = {"error": "control request failed"}
            writer.write(json.dumps(result).encode() + b"\n")
            await writer.drain()
        finally:
            # Also on cancellation, which propagates: nothing is answered then.
            self._control_tasks.discard(task)
            writer.close()

    async def route(self, op, **args) -> dict:
        """One MCP request: to the app's oldest session, or to the browser for
        the tasks handed over to it. What the user does in the browser
        themselves is never listed, answered for or stopped here."""
        if op == "browsers":  # `fallingfast check`
            return {"value": len(self.helpers())}
        if op == "run_task" and (place := args.pop("place", "screen")) != "screen":
            if place != "browser":
                raise ValueError("place must be screen or browser")
            return {"value": await self.hand_over(**args)}
        if op == "task_status":
            for s in self.browsers:
                if args.get("id") in s.handed:
                    return {"value": await s.call(op, **args)}
        if op == "stop":
            for s in list(self.browsers):
                if s.current in s.handed:
                    await s.stop()
        if not self.sessions:
            return {"offline": True}
        value = await next(iter(self.sessions)).call(op=op, **args)
        if op == "tasks" and (handed := [s for s in self.browsers if s.handed]):
            value = value + [t for s in handed for t in await s.call(op) if t["task_id"] in s.handed]
        return {"value": value}

    async def hand_over(self, text, wait_s=0, **args) -> dict:
        """A task from another AI for the browser extension. The browser first
        makes a helper with a tab of its own ready, or says why not."""
        if not isinstance(text, str) or not text.strip():
            raise ValueError("empty task")
        helper, why = await self.ready(text)
        if helper is not None:
            started = await helper.call("run_task", text=text, **args)
            helper.handed.add(started["task_id"])
            return await helper.call("task_status", id=started["task_id"], wait_s=wait_s)
        if why is None:
            raise ValueError("the browser is not connected: the user opens the Falling Fast side panel there first")
        raise ValueError(NOT_TAKEN.get(why, NOT_TAKEN["failed"]))

    def helpers(self) -> list:
        return [s for s in self.browsers if "handover" in s.capabilities]

    async def lend(self, app, text):
        """A helper for what the user asked for in `app`, the one it had
        before if it can. Only the app that started the brain speaks for the
        user; any other needs the switch for other AIs."""
        clock = asyncio.get_running_loop().time
        since, told = clock(), False
        while not self.helpers():
            if clock() - since > BROWSER_WAIT_S:
                raise ValueError(NO_BROWSER)
            if not told and clock() - since > BROWSER_SAY_S:
                told = True
                await app.emit("say", text=OPEN_BROWSER)
            await asyncio.sleep(0.1)
        says = NOT_TAKEN_FROM_YOU if app.owner else NOT_TAKEN
        helper, why = await self.ready(text, app.helper, **({"sender": "user"} if app.owner else {}))
        if helper is None:
            raise ValueError(says.get(why, says["failed"]))
        return helper

    async def part(self, session, text):
        """Another helper in the browser of `session`, for a share of its job, or None."""
        if "handover" not in session.capabilities:
            return None
        helper, _ = await self.ready(text, only=session, part=True)
        return helper if helper is not session else None

    async def ready(self, text, before=None, only=None, **sender) -> tuple:
        """(helper, None): a browser session with a tab ready for `text`.
        (None, why): there is none; why is None without a browser."""
        why = None
        for asked in [only] if only else sorted(self.helpers(), key=lambda s: s is not before):
            key = secrets.token_hex(8)
            answer = self._hand_overs[key] = asyncio.get_running_loop().create_future()
            try:
                again = {"again": True} if asked is before else {}
                await asked.emit("handover.request", request_id=key, text=text.strip()[:2000], **sender, **again)
                async with asyncio.timeout(HAND_OVER_S):
                    helper, why = await answer
            except (TimeoutError, ConnectionClosed):
                why = "failed"
                continue
            finally:
                self._hand_overs.pop(key, None)
            if helper is not None:
                return helper, None
        return None, why

    def taken(self, session, request_id, why) -> None:
        """handover.reply: `session` is ready for the task, or `why` nobody is."""
        answer = self._hand_overs.get(request_id)
        if answer is not None and not answer.done():
            answer.set_result((session if why is None else None, why))

    async def cancel_control(self) -> None:
        """Brain shutdown: cancel the control requests still running and wait
        for them to end. Without this, closing the control server waits for
        each one (Python 3.12 waits for open connections), so a request that
        waits on the app (observe before the first frame) held the shutdown
        for seconds before the app sessions closed (public #974)."""
        tasks = [t for t in self._control_tasks if t is not asyncio.current_task() and not t.done()]
        for t in tasks:
            t.cancel()
        if tasks:
            await asyncio.gather(*tasks, return_exceptions=True)


class _WindowsControl:
    """Loopback control server plus its endpoint file, removed on exit."""

    def __init__(self, server, path):
        self.server = server
        self.path = path

    async def __aenter__(self):
        return self

    async def __aexit__(self, *exc):
        self.path.unlink(missing_ok=True)
        self.server.close()
        await self.server.wait_closed()
        return False


async def _start_windows_control(hub, path):
    token = secrets.token_hex(32)
    server = await asyncio.start_server(lambda r, w: hub.control(r, w, token=token), "127.0.0.1", 0, limit=256 << 10)
    path = Path(path)
    tmp = None
    try:
        fd, name = tempfile.mkstemp(dir=str(path.parent), prefix=path.name + ".", suffix=".tmp")
        tmp = Path(name)
        with os.fdopen(fd, "w", encoding="utf-8") as fh:
            fh.write(json.dumps({"port": server.sockets[0].getsockname()[1], "token": token}))
        os.replace(tmp, path)
    except BaseException:
        if tmp is not None:
            tmp.unlink(missing_ok=True)
        server.close()
        await server.wait_closed()
        raise
    return _WindowsControl(server, path)


def ws_logger() -> logging.Logger:
    return logging.getLogger("fallingfast.server.ws")


async def serve(host, port, cfg):
    hub = Hub(cfg, owner_token=take_owner_token())
    path = socket_path(port)
    async with listen(hub.websocket, host, port, max_size=8 << 20, origins=[None], logger=ws_logger()):
        if sys.platform == "win32":
            control = await _start_windows_control(hub, path)
        else:
            control = await asyncio.start_unix_server(hub.control, path)
        async with control:
            try:
                await asyncio.Future()
            finally:
                # Before the control server closes: it would wait for them.
                await hub.cancel_control()
                await hub.scheduler.close()
