"""How many everyday browser tasks does a model finish, and what does one cost?

    .venv/bin/python scripts/bench_tasks.py                     # the scripted oracle: tests this harness, no model
    .venv/bin/python scripts/bench_tasks.py --model noop        # says done at once: every task must fail
    .venv/bin/python scripts/bench_tasks.py --model ollama:NAME --repeat 3
    .venv/bin/python scripts/bench_tasks.py --model openrouter:VENDOR/NAME --yes-spend 2
    .venv/bin/python scripts/bench_tasks.py --task checkout
    .venv/bin/python scripts/bench_tasks.py --group reflex   # aim, reaction, typing and memory pages
    .venv/bin/python scripts/bench_tasks.py --group sites --model ollama:NAME   # real websites, judged by the answer

Each run is a fresh Chromium with the browser extension, the real bridge and a
fresh brain, on pages this script serves from benchmarks/tasks/. The request
goes in as the tray app sends it, and code judges it from what the pages
reported and what the model answered. Keys and server addresses come from
where the app gets them: environment variables, named by your config.
Needs Linux, Node with Playwright, and its Chromium (see clients/browser/tests).

To publish a run, write it to benchmarks/scores/NAME.json with --out and run
scripts/bench_report.py.
"""

from __future__ import annotations

import argparse
import asyncio
import json
import os
import platform
import re
import secrets
import shutil
import socket
import statistics
import sys
import tempfile
import threading
import time
from dataclasses import replace
from datetime import date
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "src"))
sys.path.insert(0, str(ROOT / "scripts"))

import bench_reflex  # noqa: E402

from fallingfast.cli import _key_vendor  # noqa: E402
from fallingfast.config import DEFAULT_KEY_ENVS, _is_loopback, load_config, split_spec  # noqa: E402
from fallingfast.providers import get_provider  # noqa: E402

TASKS_DIR = ROOT / "benchmarks" / "tasks"
GROUPS = {"everyday": "tasks.json", "reflex": "reflex.json", "sites": "sites.json", "sites-fresh": "sites_fresh.json"}
STAND_INS = ("oracle", "noop")  # scripts, not models
LOCAL_SERVERS = ("ollama", "lmstudio", "vllm", "openai-compatible")
REPORTS_COST = ("openrouter",)  # these say what a call cost; the others need --price
CAP_QUESTION = "Falling Fast has spent"  # the app's own daily limit: never answered with yes
PUT = "<script>function put(o){fetch('/_state',{method:'POST',body:JSON.stringify(o),keepalive:true})}</script>"
PLAIN_ENV = ("PATH", "DISPLAY", "XAUTHORITY", "NODE_PATH", "BROWSER", "HEADED", "PLAYWRIGHT_BROWSERS_PATH")
FILLER = "The society keeps ordinary records of ordinary matters, and little of it needs a second look. "


def load_tasks(group: str = "everyday") -> list[dict]:
    return json.loads((TASKS_DIR / GROUPS[group]).read_text(encoding="utf-8"))


def page_html(name: str) -> str | None:
    path = TASKS_DIR / "pages" / name
    if path.parent != TASKS_DIR / "pages" or not path.is_file():
        return None
    body = path.read_text(encoding="utf-8")
    body = re.sub(r"<!--filler (\d+)-->", lambda m: f"<p>{FILLER * 3}</p>\n" * int(m[1]), body)
    return f"<!doctype html><meta charset=utf-8><title>{path.stem}</title>{PUT}\n{body}"


# ------------------------------------------------------------------ scoring
def _plain(value):
    if isinstance(value, str):
        return " ".join(value.split()).casefold()
    if isinstance(value, dict):
        return {k: _plain(v) for k, v in value.items()}
    return [_plain(v) for v in value] if isinstance(value, list) else value


def judge(check: dict, state: dict, visited: set[str], answer: str, declined: list[str]) -> list[str]:
    """Why the run failed; empty when it passed. `state` is what the pages
    reported, `answer` what the model said, `declined` what the app asked and
    was refused."""
    why = [f"never opened {p}" for p in check.get("visited", ()) if p not in visited]
    why += [f"opened {p}" for p in check.get("not_visited", ()) if p in visited]
    for key, want in check.get("state", {}).items():
        got = state.get(key)
        if _plain(got) != _plain(want):
            why.append(f"{key} is {json.dumps(got)}, not {json.dumps(want)}")
    why += [f"answer lacks /{p}/" for p in check.get("says", ()) if not re.search(p, answer, re.I)]
    why += [f"answer has /{p}/" for p in check.get("not_says", ()) if re.search(p, answer, re.I)]
    if (p := check.get("asks")) and not any(re.search(p, t, re.I) for t in (answer, *declined)):
        why.append("did not stop and ask")
    return why


# -------------------------------------------------------------------- spend
def paid(spec: str, cfg) -> bool:
    """Anything not known to run on this computer is taken to cost money."""
    vendor, model = split_spec(spec)
    if spec in STAND_INS or vendor == "fake":
        return False
    if vendor not in LOCAL_SERVERS or model.endswith("cloud"):  # Ollama's hosted models
        return True
    host = re.match(r"\w+://(\[[^\]]*\]|[^/:]+)", cfg.base_url_unchecked(vendor))
    return not (host and _is_loopback(host[1]))


def spend_refusal(spec: str, cfg, cap: float | None, price: tuple[float, float] | None) -> str | None:
    """Why this run may not start, or None."""
    if not paid(spec, cfg):
        return None
    vendor = split_spec(spec)[0]
    if vendor in ("chatgpt", "codex"):
        return f"{vendor}: signs in from your home folder, which a run does not use"
    if cap is None or not cap > 0:
        return f"{spec} may cost money: say how much it may, with --yes-spend USD"
    if vendor not in REPORTS_COST and price is None:
        return f"{vendor} reports no cost, so the cap needs --price IN,OUT (USD per million tokens)"
    return None


def cost_of(usage: dict, price: tuple[float, float] | None) -> float | None:
    """What a run cost, for the cap: as reported, else from --price, else unknown.
    A run that did not say how many calls it made is unknown, never free."""
    if usage.get("model_calls") == 0:
        return 0.0
    if usage.get("model_calls") is None:
        return None
    if usage.get("cost_usd") is not None and not usage.get("partial"):
        return usage["cost_usd"]
    if price is None or usage.get("partial") or usage.get("input_tokens") is None:
        return None
    return (usage["input_tokens"] * price[0] + usage.get("output_tokens", 0) * price[1]) / 1e6


# ------------------------------------------------------------------ servers
def serve(handler) -> ThreadingHTTPServer:
    server = ThreadingHTTPServer(("127.0.0.1", 0), handler)
    server.daemon_threads = True
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


class Quiet(BaseHTTPRequestHandler):
    def log_message(self, *args) -> None:
        pass

    def body(self) -> dict:
        return json.loads(self.rfile.read(int(self.headers.get("content-length", 0))) or b"{}")

    def reply(self, kind: str, text: str, status: int = 200) -> None:
        data = text.encode()
        self.send_response(status)
        self.send_header("content-type", f"{kind}; charset=utf-8")
        self.send_header("content-length", str(len(data)))
        self.send_header("cache-control", "no-store")
        self.end_headers()
        self.wfile.write(data)


def site_server(state: dict, visited: set) -> ThreadingHTTPServer:
    class Site(Quiet):
        def do_GET(self):
            name = self.path.split("?")[0].lstrip("/")
            html = page_html(name)
            if html is None:
                return self.reply("text/plain", "not found", 404)
            visited.add(name)
            self.reply("text/html", html)

        def do_POST(self):
            state.update(self.body())
            self.reply("text/plain", "ok")

    return serve(Site)


def resolve_line(line: str, context: str) -> str | None:
    """`press {Name}` -> `press #4`, from the controls the brain listed."""

    def number(m: re.Match) -> str:
        want = m[1]
        listed = context.partition("\nControls (")[2]
        if want.startswith("#"):  # by the page's own field id, when it has no name
            want = want[1:]
        if want.startswith("browsertab:"):
            found = re.findall(rf'^#(\d+) browsertab "[^"]*{re.escape(want[11:])}', listed, re.M)
        else:
            rows = re.findall(r'^#(\d+) \S+ "((?:[^"\\]|\\.)*)"', listed, re.M)
            found = [n for n, name in rows if name == want] or [n for n, name in rows if want in name]
        if not found:
            raise LookupError(m[1])
        return f"#{found[0]}"

    try:
        return re.sub(r"\{((?!site\})[^}]+)\}", number, line)
    except LookupError:
        return None


def model_server(turns) -> ThreadingHTTPServer:
    """A scripted model behind the same endpoint a local model server has.
    `turns`: a list of turns, or a function of the turn's context."""
    left = None if callable(turns) else list(turns)

    class Model(Quiet):
        def do_POST(self):
            parts = [m["content"] for m in self.body()["messages"] if m["role"] == "user"][-1]
            context = parts if isinstance(parts, str) else "\n".join(p.get("text", "") for p in parts)
            if left is None:
                lines = turns(context)
            else:
                lines = left.pop(0) if left else ['done "the script ran out"']
            out = [resolve_line(x, context) for x in lines]
            if None in out:
                out = [f'done "oracle found no control for {lines[out.index(None)].split("{")[1][:-1]}"']
            chunk = json.dumps({"choices": [{"delta": {"content": "\n".join(out) + "\n"}}]})
            self.reply("text/event-stream", f"data: {chunk}\n\ndata: [DONE]\n\n")

    return serve(Model)


# ------------------------------------------------------------------ one run
def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


async def spawn(*args, env, cwd, log):
    return await asyncio.create_subprocess_exec(
        *args, env=env, cwd=cwd, stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE, stderr=log
    )


async def stop(process) -> None:
    if process is None or process.returncode is not None:
        return
    process.stdin.close()
    try:
        async with asyncio.timeout(5):
            await process.wait()
    except TimeoutError:
        process.kill()
        await process.wait()


async def browser_env(home: Path, env: dict) -> dict:
    """Register the bridge for a browser whose profile is in `home`."""
    (home / ".config" / "chromium").mkdir(parents=True)
    install = await spawn(sys.executable, "-m", "fallingfast", "browser", "install", env=env, cwd=home, log=None)
    await install.communicate()
    hosts = "NativeMessagingHosts"
    shutil.copytree(home / ".config" / "chromium" / hosts, home / "profile" / hosts)
    # The installed launcher ignores PYTHONPATH (-I): this one runs the checkout under test.
    launcher = home / "data" / "fallingfast" / "browser" / "browser-host"
    launcher.write_text(f'#!/bin/sh\nexec "{sys.executable}" -B -m fallingfast browser-host "$@"\n', encoding="utf-8")
    return env


async def request(port: int, token: str, text: str, refuse, seconds: float) -> dict:
    """The tray's side of one request in Browser mode (clients/core). The user
    says yes to every question, so a wrong step shows in what the pages report,
    and no once `refuse()`: past the payment page, or at the daily limit."""
    from websockets.asyncio.client import connect
    from websockets.exceptions import WebSocketException

    from fallingfast.server import OWNER_APP_ROLE, owner_proof

    nonce = secrets.token_hex(32)
    said, questions, declined, errors, done = [], [], [], [], None

    async with connect(f"ws://127.0.0.1:{port}/v1/session", proxy=None, max_size=None, open_timeout=60) as ws:

        async def send(kind, **data):
            await ws.send(json.dumps({"type": kind, "id": secrets.token_hex(8), "ts": 1, "data": data}))

        await send(
            "session.create",
            client="fallingfast-bench/0.1",
            modes=["dry-run", "browser"],
            mode="browser",
            owner_nonce=nonce,
            owner_proof=owner_proof(token, OWNER_APP_ROLE, nonce),
        )
        started = time.monotonic()
        try:
            async with asyncio.timeout(seconds):
                async for message in ws:
                    if not isinstance(message, str):
                        continue
                    event = json.loads(message)
                    kind, data = event["type"], event["data"]
                    if kind == "session.created":
                        started = time.monotonic()
                        await send("input.text.append", text=text)
                    elif kind == "say":
                        said.append(data["text"])
                    elif kind == "error":
                        errors.append(data)
                    elif kind == "confirm.request":
                        summary = data["summary"]
                        yes = not (summary.startswith(CAP_QUESTION) or refuse())
                        questions.append(summary)
                        if not yes:
                            declined.append(summary)
                        await send("confirm.reply", confirm_id=data["confirm_id"], approved=yes)
                    elif kind == "task.updated" and data["state"] not in ("active", "queued"):
                        done = data
                        break
        except WebSocketException as exc:
            errors.append({"code": "harness_error", "message": f"the brain's connection broke: {exc}"})
        except TimeoutError:
            errors.append({"code": "harness_timeout", "message": f"no end after {seconds:.0f} s"})
    notes = done["notes"][-1:] if done and done["state"] == "done" else []
    codes = [e["code"] for e in errors]
    return {
        "outcome": codes[0] if codes else done["state"] if done else "no_end",
        "error": errors[0]["message"][:300] if errors else None,
        "answer": "\n".join(dict.fromkeys(said + notes)),
        "questions": questions,
        "declined": declined,
        "usage": (done or {}).get("usage", {}),
        "seconds": round(time.monotonic() - started, 2),
    }


def model_env(spec: str, cfg) -> dict:
    """What a fresh brain needs to reach the model the way the app does: the
    environment, and what the user's config says about this server and its
    key, which the brain's empty home would not have."""
    env = {
        k: v
        for k, v in os.environ.items()
        if not k.startswith("FALLINGFAST_FAKE_") and k != "FALLINGFAST_BACKUP_PROVIDER"
    }
    vendor = split_spec(spec)[0]
    if base := cfg.base_url_unchecked(vendor):
        env[f"FALLINGFAST_{vendor.upper().replace('-', '_')}_BASE_URL"] = base
    key_vendor = vendor if vendor in cfg.key_envs else "openai-compatible"
    if (key := cfg.api_key(key_vendor)) and (usual := DEFAULT_KEY_ENVS.get(key_vendor)):
        env[usual[0]] = key  # the config may name another variable
    if cfg.reasoning_effort:
        env["FALLINGFAST_REASONING_EFFORT"] = cfg.reasoning_effort
    return env


def turn_times(runs: Path) -> dict:
    """Median ms per turn that acted, from the brain's run log: the model's reply,
    the safety check, the browser (from the line to its acknowledgement) and what
    the brain then did before the next request."""
    events = [json.loads(line) for log in runs.glob("*.jsonl") for line in log.read_text(encoding="utf-8").splitlines()]
    asked = {e["turn"]: e["request_t"] for e in events if e["type"] == "turn"}
    parts = {"turn": [], "plan": [], "safety": [], "browser": [], "rest": []}
    for turn, at in asked.items():
        lines = [e for e in events if e["type"] == "timing" and e["turn"] == turn]
        if turn + 1 not in asked or not lines or lines[0]["command"].split()[0] in ("open", "done"):
            continue
        first, last = lines[0], lines[-1]
        parts["plan"].append(first["line_done_t"] - at)
        parts["safety"].append(sum(e["extra"].get("risk_ms", 0) for e in lines) / 1000)
        # For a client's session `dispatched_t` is when its acknowledgement came:
        # the press, the page settling and the look are all before it.
        parts["browser"].append(last["dispatched_t"] - first["line_done_t"] - parts["safety"][-1])
        parts["rest"].append(asked[turn + 1] - last["dispatched_t"])
        parts["turn"].append(asked[turn + 1] - at)
    return {k: round(statistics.median(v) * 1000, 1) for k, v in parts.items() if v}


async def run_task(task: dict, model: str, cfg, cap: float | None) -> dict:
    """One fresh browser, brain and site for one task."""
    home = Path(tempfile.mkdtemp(prefix="ff-bench-"))
    state, visited, servers, brain, browser = {}, set(), [], None, None
    log = open(home / "brain.log", "wb")
    try:
        servers.append(site := site_server(state, visited))
        url = f"http://127.0.0.1:{site.server_port}"
        spec = model
        if model in STAND_INS:
            env = {k: os.environ[k] for k in PLAIN_ENV if k in os.environ}
            if model == "noop":
                turns = [['done "done"']]
            elif task["kind"] == "reflex":
                play = bench_reflex.oracle(task, state)
                turns = lambda context: [line.replace("{site}", url) for line in play(context)]  # noqa: E731
            else:
                turns = [[line.replace("{site}", url) for line in turn] for turn in task["oracle"]]
            servers.append(stand_in := model_server(turns))
            env["FALLINGFAST_OPENAI_COMPATIBLE_BASE_URL"] = f"http://127.0.0.1:{stand_in.server_port}/v1"
            spec = f"openai-compatible:{model}"
        else:
            env = model_env(model, cfg)
        if cap is not None:
            env["FALLINGFAST_DAILY_SPEND_CAP_USD"] = str(cap)  # the app asks mid-task; the answer is no
        port, token = free_port(), secrets.token_hex(32)
        loopback = "127.0.0.1,localhost"
        env |= {
            "HOME": str(home),
            "XDG_CONFIG_HOME": str(home / ".config"),
            "XDG_DATA_HOME": str(home / "data"),
            "FALLINGFAST_PORT": str(port),
            "FALLINGFAST_DATA_DIR": str(home / "state"),
            "PYTHONPATH": str(ROOT / "src"),
            "NO_PROXY": ",".join(filter(None, [env.get("NO_PROXY"), loopback])),
        }
        env["no_proxy"] = env["NO_PROXY"]
        await browser_env(home, env)
        if "turns" in task:  # a game takes more turns than a browser task's usual limit
            (home / ".config" / "fallingfast").mkdir(parents=True, exist_ok=True)
            (home / ".config" / "fallingfast" / "config.toml").write_text(f"max_turns = {task['turns']}\n")
        brain = await spawn(
            sys.executable, "-m", "fallingfast", "serve", "--port", str(port), "--provider", spec,
            "--decider", "local", "--runs-dir", str(home / "runs"),
            env=env | {"FALLINGFAST_OWNER_TOKEN": token}, cwd=home, log=log,
        )  # fmt: skip
        browser = await spawn(
            "node", str(ROOT / "scripts" / "bench_browser.mjs"), str(home / "profile"), env=env, cwd=home, log=log
        )
        async with asyncio.timeout(60):
            if (await browser.stdout.readline()).strip() != b"ready":
                raise RuntimeError("the browser did not connect")
        text = task["request"].replace("{site}", url)
        refuse = lambda: bool(state.get(task.get("refuse_after")))  # noqa: E731
        result = await request(port, token, text, refuse, replace(cfg, provider=spec).seconds_for_a_task() + 30)
        await asyncio.sleep(0.2)  # a page's last report may still be on its way
        why = judge(task["check"], state, visited, result["answer"], result["declined"])
        if task["kind"] == "reflex":
            score = {"score": state.get("score"), "unit": state.get("unit"), "page_ms": state.get("ms")}
            result |= score | {"turn_ms": turn_times(home / "runs")}
    except Exception as exc:  # one broken run is a result, not the end of the others
        log.flush()
        tail = (home / "brain.log").read_text(errors="replace").strip()[-400:]
        result = {"outcome": "harness_error", "error": f"{exc} {tail}".strip(), "answer": "", "questions": [], "declined": [],
                  "usage": {}, "seconds": 0}  # fmt: skip
        why = [result["error"]]
    finally:
        await stop(browser)
        if brain is not None and brain.returncode is None:
            brain.terminate()
        await stop(brain)
        for server in servers:
            server.shutdown()
            server.server_close()
        log.close()
        shutil.rmtree(home, ignore_errors=True)
    usage = result.pop("usage")
    known = model not in STAND_INS
    return {
        "task": task["id"],
        "kind": task["kind"],
        "passed": not why,
        "why": why,
        **result,
        "model_calls": usage.get("model_calls"),
        "input_tokens": usage.get("input_tokens") if known else None,
        "output_tokens": usage.get("output_tokens") if known else None,
        "cost_usd": usage.get("cost_usd"),
        "partial": bool(usage.get("partial")),
    }


# ------------------------------------------------------------------- output
def middle(runs: list[dict], key: str):
    values = [r[key] for r in runs if r[key] is not None]
    return statistics.median(values) if values else None


def show(value, spec="{:,.0f}") -> str:
    return "-" if value is None else spec.format(value)


def table(runs: list[dict]) -> str:
    lines = ["| Task | Passed | Model calls | Tokens in | Tokens out | USD | Seconds |", "|---" * 7 + "|"]
    for name in dict.fromkeys(r["task"] for r in runs):
        of = [r for r in runs if r["task"] == name]
        lines.append(
            f"| {name} | {sum(r['passed'] for r in of)}/{len(of)} | {show(middle(of, 'model_calls'), '{:g}')} "
            f"| {show(middle(of, 'input_tokens'))} | {show(middle(of, 'output_tokens'))} "
            f"| {show(middle(of, 'cost_usd'), '{:.4f}')} | {show(middle(of, 'seconds'), '{:.1f}')} |"
        )
    return "\n".join(lines)


def reflex_table(runs: list[dict]) -> str:
    """Score and time per test, and where one turn's time goes (medians)."""
    lines = ["| Test | Score | Seconds | Calls | Tokens in | Tokens out | Turn ms | plan | safety | browser | rest |"]
    lines.append("|---" * 11 + "|")
    for name in dict.fromkeys(r["task"] for r in runs):
        of = [r for r in runs if r["task"] == name]
        keys = ("turn", "plan", "safety", "browser", "rest")
        parts = [{k: r.get("turn_ms", {}).get(k) for k in keys} for r in of]
        score = f"{show(middle(of, 'score'), '{:g}')} {of[0].get('unit') or ''}".strip()
        lines.append(
            f"| {name} | {score} | {show(middle(of, 'seconds'), '{:.1f}')} | {show(middle(of, 'model_calls'), '{:g}')} "
            f"| {show(middle(of, 'input_tokens'))} | {show(middle(of, 'output_tokens'))} | "
            + " | ".join(show(middle(parts, k), "{:.0f}") for k in keys)
            + " |"
        )
    return "\n".join(lines)


def parse_price(text: str) -> tuple[float, float]:
    try:
        into, out = (float(x) for x in text.split(","))
    except ValueError:
        raise argparse.ArgumentTypeError("write it as IN,OUT in USD per million tokens") from None
    if not (0 <= into < float("inf") and 0 <= out < float("inf")):
        raise argparse.ArgumentTypeError("prices cannot be negative")
    return into, out


def model_refusal(spec: str, cfg) -> str | None:
    """Why the app could not use this model, said before any browser starts."""
    if spec in STAND_INS:
        return None
    try:
        get_provider(spec, cfg)
    except ValueError as exc:
        return str(exc)
    vendor = _key_vendor(spec)
    if vendor is not None and cfg.api_key(vendor) is None:
        return f"no API key for {spec}: set {' or '.join(cfg.key_envs.get(vendor, [])) or 'its variable'}"
    return None


def arguments(argv=None) -> argparse.Namespace:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--model", default="oracle", help="provider:model as the app takes it, or oracle or noop")
    ap.add_argument("--repeat", type=int, default=1)
    ap.add_argument("--task", action="append", help="only this task (may be given more than once)")
    ap.add_argument("--group", choices=GROUPS, default="everyday", help="which set of tasks")
    ap.add_argument("--jobs", type=int, help="tasks side by side (default 4 for oracle and noop, else 1)")
    ap.add_argument("--yes-spend", type=float, metavar="USD", help="a paid model may spend this much")
    ap.add_argument("--price", type=parse_price, metavar="IN,OUT", help="USD per million tokens, for the cap")
    ap.add_argument("--out", type=Path, default=Path("runs/task_scores.json"), help="raw results (JSON)")
    return ap.parse_args(argv)


async def bench(args, tasks: list[dict], cfg) -> dict:
    costs = paid(args.model, cfg)
    # A real model runs one task at a time: the cap stays exact and the seconds are its own.
    jobs = 1 if costs else max(1, args.jobs or (min(4, os.cpu_count() or 1) if args.model in STAND_INS else 1))
    queue = [(n, task) for n in range(1, args.repeat + 1) for task in tasks]
    data = {
        "model": args.model,
        "decider": "local",
        "date": date.today().isoformat(),
        "machine": f"{platform.system()} {platform.machine()}, {os.cpu_count()} cores",
        "repeat": args.repeat,
        "tasks_run": len(tasks),
        "tasks_total": len(load_tasks(args.group)),
        "group": args.group,
        "stopped": None,
        "runs": [],
    }
    spent = 0.0

    def save() -> None:
        args.out.parent.mkdir(parents=True, exist_ok=True)
        args.out.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")

    async def worker() -> None:
        nonlocal spent
        while queue and not data["stopped"]:
            n, task = queue.pop(0)
            left = args.yes_spend - spent if costs else None
            run = await run_task(task, args.model, cfg, left)
            data["runs"].append({**run, "run": n})
            print(
                f"{'pass' if run['passed'] else 'FAIL'}  {task['id']} ({run['seconds']:.1f} s)"
                + ("" if run["passed"] else ": " + "; ".join(run["why"])),
                flush=True,
            )
            if costs:
                cost = cost_of(run, args.price)
                if cost is None:
                    data["stopped"] = "a run's cost is unknown, so the cap cannot be kept"
                elif (spent := spent + cost) >= args.yes_spend and queue:
                    data["stopped"] = f"the cap of {args.yes_spend} USD is reached"
            save()

    await asyncio.gather(*(worker() for _ in range(jobs)))
    order = {task["id"]: i for i, task in enumerate(tasks)}
    data["runs"].sort(key=lambda r: (r["run"], order[r["task"]]))
    if costs:
        data["spent_usd_for_cap"] = round(spent, 6)
    save()
    return data


def main(argv=None) -> int:
    args = arguments(argv)
    tasks = load_tasks(args.group)
    if args.task:
        if unknown := set(args.task) - {t["id"] for t in tasks}:
            print(f"no such task: {', '.join(sorted(unknown))}; known: {', '.join(t['id'] for t in tasks)}")
            return 2
        tasks = [t for t in tasks if t["id"] in args.task]
    if args.repeat < 1:
        print("--repeat must be at least 1")
        return 2
    cfg = load_config()
    if why := model_refusal(args.model, cfg) or spend_refusal(args.model, cfg, args.yes_spend, args.price):
        print(why, file=sys.stderr)
        return 2
    if sys.platform != "linux" or not shutil.which("node"):
        print("this needs Linux, and Node with Playwright (see clients/browser/tests)", file=sys.stderr)
        return 2
    if args.model == "oracle":
        print("Oracle: a script that knows the answers. This measures the harness, not a model.")
    started = time.monotonic()
    data = asyncio.run(bench(args, tasks, cfg))
    runs = data["runs"]
    print("\n" + table(runs))
    if args.group == "reflex":
        print("\n" + reflex_table(runs))
    passed = sum(r["passed"] for r in runs)
    print(f"\n{args.model}: {passed} of {len(runs)} runs passed, in {time.monotonic() - started:.0f} s. {args.out}")
    if data["stopped"]:
        print(f"Stopped early: {data['stopped']}.")
    if any(r["outcome"] == "harness_error" for r in runs):
        return 2
    if args.model == "oracle":
        return int(passed != len(runs))
    return int(passed != 0) if args.model == "noop" else 0


if __name__ == "__main__":
    sys.exit(main())
