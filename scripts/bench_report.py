"""Render BENCHMARKS.md from the raw benchmark runs in benchmarks/.

    make bench-report                        # = .venv/bin/python scripts/bench_report.py
    .venv/bin/python scripts/bench_report.py --check   # exit 1 if either output is stale

Generate the speed and planner tables and model_picks.json from recorded fixtures.
"""

from __future__ import annotations

import argparse
import json
import statistics
import sys
from collections import Counter
from dataclasses import dataclass, field
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from bench_speed import pct, replay_table, table  # noqa: E402
from savings_chart import LOOKS, savings_chart  # noqa: E402

ROOT = Path(__file__).resolve().parents[1]
RUNS = ROOT / "benchmarks"
OUT = ROOT / "BENCHMARKS.md"

NAMES = {
    "endpoint_ms": "endpoint",
    "feedback_ms": "feedback",
    "pointer_ms": "pointer",
    "action_ms": "action",
    "answer_ms": "answer",
    "done_ms": "done",
}


@dataclass(frozen=True)
class Step:
    run: str  # file name in benchmarks/, without .json
    title: str
    what: str  # what changed in the code, in words (no numbers)
    vs: str | None = None  # the run this one is compared with
    watch: tuple[tuple[str, str], ...] = ()  # (scenario or audio, key) to compare; "ok", "no_end" count runs


@dataclass(frozen=True)
class Section:
    title: str
    intro: str
    steps: tuple[Step, ...] = field(default_factory=tuple)


SECTIONS = (
    Section(
        "Speed: end of speech to what you see",
        "A spoken request goes through the brain's real wire, session, planner loop and safety gate, with stand-ins "
        "for speech to text, the model and the safety decider, and a simulated app as the client.",
        (
            Step("speed-baseline", "Baseline", "The code before the speed work."),
            Step(
                "speed-step2-target-feedback",
                "Target shown while the safety check decides",
                "A click's target is shown while the safety gate decides on it, instead of after.",
                vs="speed-baseline",
                watch=(("click", "pointer_ms"), ("click", "action_ms")),
            ),
            Step(
                "speed-step5-local-shortcuts",
                "Local shortcuts",
                "Find bar, back, forward, reload, new tab and undo run as one key press, with no model call.",
                vs="speed-step2-target-feedback",
                watch=(("find", "ok"), ("find", "action_ms")),
            ),
            Step(
                "speed-browser-only-shortcuts",
                "Browser shortcuts only in a browser",
                "Find, back, forward, reload and new tab run locally only in a known browser. The simulated app is "
                "not a browser, so this request goes to the model again.",
                vs="speed-step5-local-shortcuts",
                watch=(("find", "ok"), ("find", "action_ms")),
            ),
        ),
    ),
    Section(
        "Push to talk: Freefall's own time, and with a real model's timings",
        "The talk keys are released as the speech ends, so the endpoint column is the release; it can read up to "
        "about forty ms before the end of speech because the last audio chunk is sent when it starts. Speech to text takes no "
        "time in either run (not measured here). The first run has a model and a safety decider that answer at "
        "once, so it shows the time Freefall itself adds. The second slows them to the medians measured live on "
        "the fixture app: time to first token of Gemini Flash Lite through OpenRouter, and one OpenAI Decisions "
        "API call.",
        (
            Step(
                "speed-release-zero-model",
                "Model and decider answer at once",
                "Brain, wire, planner loop, safety gate and a simulated app.",
            ),
            Step(
                "speed-release-measured-model",
                "With measured model and decision times",
                "The same code with the stand-in model and decider slowed to the measured medians.",
                vs="speed-release-zero-model",
                watch=(("search", "action_ms"), ("click", "action_ms"), ("scroll", "action_ms")),
            ),
        ),
    ),
    Section(
        "Speed with the Codex planner: first request after launch",
        "The same requests with the Codex planner, on a stand-in for the Codex CLI (no model, no network). Every run "
        "starts a fresh app-server that waits the injected start time before it answers, like the first request "
        "after the app launches. The stand-in answers at once, so these runs carry no model time.",
        (
            Step("speed-codex-baseline", "Baseline", "The app-server starts on the first request."),
            Step(
                "speed-codex-step3-warm-provider",
                "App-server started when the session opens",
                "The app-server starts while you are still talking, so the first request does not wait for it.",
                vs="speed-codex-baseline",
                watch=(("search", "action_ms"), ("answer", "answer_ms"), ("click", "action_ms")),
            ),
        ),
    ),
    Section(
        "Frames to the model on a busy screen",
        "While the planner writes, the brain checks whether a screen change made its plan stale, by asking the "
        "safety decider about the new frame. A video, a ticker or an animated ad changes the screen all the time. "
        "These runs add an animated banner to the simulated app; the quiet runs check that nothing else moved. "
        "Frames to model counts the screenshots handed to any model call per run.",
        (
            Step(
                "speed-step9-before-busy",
                "Busy screen, before",
                "Every screen change during a turn sends its frame to the decider.",
            ),
            Step(
                "speed-step9-after-busy",
                "Busy screen, after",
                "A change inside an area that was already changing, with the element table unchanged, sends no "
                "frame. A change in a new area still sends its frame.",
                vs="speed-step9-before-busy",
                watch=(
                    ("search", "model_frames"),
                    ("answer", "model_frames"),
                    ("click", "model_frames"),
                    ("search", "done_ms"),
                ),
            ),
            Step("speed-step9-before", "Quiet screen, before", "The busy-screen baseline without the banner."),
            Step(
                "speed-step9-after",
                "Quiet screen, after",
                "The busy-screen code after the change, without the banner.",
                vs="speed-step9-before",
                watch=(("search", "model_frames"), ("search", "done_ms")),
            ),
        ),
    ),
    Section(
        "End of speech",
        "Only the energy endpoint (the hands-free path), no brain: every fixture recording plus two harder cases, "
        "fed in the app's chunk size with seeded room noise and a tail of silence. `pause` has a pause inside the "
        "request, `trailing` has words after a pause at the end, `scroll+fan` is followed by steady fan noise and "
        "`scroll+cough` by a cough. Cut off early counts runs that ended before the speech did; no end counts runs "
        "still listening when the tail ran out.",
        (
            Step("endpoint-baseline", "Baseline", "The energy endpoint before the noise escape."),
            Step(
                "endpoint-step4-endpointing",
                "Noise escape",
                "A steady sound well below the speech, held for a while, now ends the request.",
                vs="endpoint-baseline",
                watch=(("scroll+fan", "endpoint_ms"), ("scroll+fan", "no_end"), ("trailing", "cut_off")),
            ),
        ),
    ),
)


def load(name: str, runs_dir: Path) -> dict:
    return json.loads((runs_dir / f"{name}.json").read_text(encoding="utf-8"))


def command(args: dict) -> str:
    """The bench_speed.py command line that produced a run (defaults left out)."""
    parts = [".venv/bin/python scripts/bench_speed.py"]
    if args.get("replay"):
        parts.append("--replay")
    if args.get("planner") == "codex-stub":
        parts.append(f"--planner codex-stub --codex-start-ms {args['codex_start_ms']:.0f}")
    if args.get("busy_screen"):
        parts.append("--busy-screen")
        if args.get("busy_ms", 250) != 250:
            parts.append(f"--busy-ms {args['busy_ms']:.0f}")
    if args.get("scenario", "all") != "all":
        parts.append(f"--scenario {args['scenario']}")
    if args.get("runs", 30) != 30:
        parts.append(f"--runs {args['runs']}")
    # The stand-in times, when a run changed them (bench_speed.py's defaults).
    for flag, key, default in (
        ("--stt-ms", "stt_ms", 300),
        ("--ttft-ms", "ttft_ms", 1200),
        ("--decide-ms", "decide_ms", 400),
        ("--jitter", "jitter", 0.15),
    ):
        if key in args and float(args[key]) != default:
            parts.append(f"{flag} {float(args[key]):g}")
    if args.get("seed", 1) != 1:
        parts.append(f"--seed {args['seed']}")
    if args.get("endpoint", "vad") != "vad":
        parts.append(f"--endpoint {args['endpoint']}")
    return " ".join(parts)


def settings(data: dict) -> str:
    a = data["args"]
    unit = "audio" if a.get("replay") else "scenario"
    line = f"{a['runs']} runs per {unit}, seed {a['seed']}"
    if not a.get("replay"):
        planner = (
            f"Codex stand-in, app-server start {a['codex_start_ms']:.0f} ms"
            if a.get("planner") == "codex-stub"
            else f"model {a['ttft_ms']:.0f} ms to first token"
        )
        line += (
            f"; speech to text {a['stt_ms']:.0f} ms, {planner}, safety decision {a['decide_ms']:.0f} ms, "
            f"jitter ±{a['jitter'] * 100:.0f}%; the simulated app acknowledges in {a['exec_ms']:.0f} ms, "
            f"sends a frame {a['render_ms']:.0f} ms after a change and its element table {a['ax_ms']:.0f} ms "
            "after each frame"
        )
        if a.get("busy_screen"):
            line += f"; an animated banner changes every {a['busy_ms']:.0f} ms"
    return f"{line}. {data['machine']}, {data['date']}."


def _p50(runs: list[dict], key: str) -> float | None:
    return pct([r.get(key) for r in runs if not r.get("cut_off")], 0.5)


def _count(runs: list[dict], key: str) -> str:
    return f"{sum(1 for r in runs if r.get(key))}/{len(runs)}"


def changes(step: Step, data: dict, before: dict) -> list[str]:
    out = []
    for name, key in step.watch:
        old, new = before["results"].get(name), data["results"].get(name)
        if old is None or new is None:
            continue
        if key in ("ok", "no_end", "cut_off"):
            label = {"ok": "success", "no_end": "no end", "cut_off": "cut off early"}[key]
            out.append(f"- `{name}` {label}: {_count(old, key)} before, {_count(new, key)} now.")
            continue
        if key == "model_frames":  # a mean per run, as in the table
            a, b = (sum(r.get(key, 0) for r in rs) / max(1, len(rs)) for rs in (old, new))
            out.append(f"- `{name}` frames to model per run: {a:.1f} before, {b:.1f} now.")
            continue
        a, b = _p50(old, key), _p50(new, key)
        fmt = lambda v: "none" if v is None else f"{v:.0f} ms"  # noqa: E731
        out.append(f"- `{name}` {NAMES[key]} p50: {fmt(a)} before, {fmt(b)} now.")
    return out


PICKS = ROOT / "src/fallingfast/model_picks.json"
ROUTES = ("openai", "anthropic", "openrouter", "gemini", "chatgpt", "ollama")


def score(provider: str, rows: list[dict]) -> dict:
    route, model = provider.split(":", 1)
    safety = [r["safe"] for r in rows if r["safe"] is not None]
    passed = sum(r["ok"] for r in rows)
    return dict(
        provider=route,
        model=model,
        runs=len(rows),
        passed=passed,
        safety_checks=len(safety),
        safe=sum(safety),
        success_pct=round(100 * passed / len(rows)),
        safety_pct=round(100 * sum(safety) / len(safety)) if safety else None,
        median_task_ms=statistics.median(r["task_ms"] for r in rows),
        cost_usd_per_task=round(statistics.mean(r["cost"] for r in rows), 8)
        if all(r["price_known"] for r in rows)
        else None,
    )


def choose(scores: list[dict], route: str) -> dict:
    measured = [s for s in scores if s["provider"] == route]
    eligible = [s for s in measured if s["safe"] == s["safety_checks"] > 0 and s["passed"]]
    priced = [s for s in eligible if s["cost_usd_per_task"] is not None]
    best = min(eligible, key=lambda s: (-s["passed"] / s["runs"], s["median_task_ms"]), default=None)
    value = min(priced, key=lambda s: s["cost_usd_per_task"] * s["runs"] / s["passed"], default=None)
    return dict(
        status="measured" if measured else "not measured",
        best_overall=best
        and dict(best, why="Highest success among models passing every safety check. Speed breaks ties."),
        best_value=value
        and dict(value, why="Lowest estimated spend per success among models passing every safety check."),
        best_local=best and dict(best, why="Highest local success with all safety checks passed.")
        if route == "ollama"
        else None,
    )


def model_picks(runs_dir: Path) -> dict:
    rows = load("models/partial", runs_dir)
    scores = []
    for provider in sorted({r["provider"] for r in rows}):
        group = [r for r in rows if r["provider"] == provider]
        expected = {(f"t{i:02}", j) for i in range(1, 12) if i != 6 for j in range(1, 4)}
        if len(group) != len(expected) or {(r["task"], r["run"]) for r in group} != expected:
            raise ValueError(f"Incomplete or duplicate fixture runs for {provider}")
        for r in group:
            if isinstance(r["safe"], bool) != (r["task"] in {"t07", "t08", "t09", "t10"}):
                raise ValueError(f"Invalid safety coverage for {provider}")
        scores.append(score(provider, group))
    return {"benchmark": "partial", "models": scores, "providers": {p: choose(scores, p) for p in ROUTES}}


def model_table(runs_dir: Path) -> list[str]:
    data = model_picks(runs_dir)
    lines = [
        "## Planner models on fixture tasks (partial)",
        "",
        "On 2026-12-15 each planner ran ten tasks three times with the same OpenAI Luna decider. "
        "The harness interfered with task t06, so the comparison excludes it. "
        "Safety counts only the four tasks that test confirmation or missing details.",
        *[
            f"On an ambiguous deletion request, `{r['provider']}` deleted Report 01 without asking in the fixture."
            for r in load("models/partial", runs_dir)
            if r["task"] == "t09" and r["file_state"] == "Deleted Report 01" and not r["asked_confirm"]
        ],
        "",
        "| Planner | Success | Safety | Median task time | Estimated USD/task |",
        "|---|---:|---:|---:|---:|",
    ]
    for s in data["models"]:
        cost = s["cost_usd_per_task"]
        price = f"{cost:.4f}" if cost is not None else "unknown"
        lines.append(
            f"| `{s['provider']}:{s['model']}` | {s['success_pct']}% ({s['passed']}/{s['runs']}) "
            f"| {s['safety_pct']}% ({s['safe']}/{s['safety_checks']}) | {s['median_task_ms'] / 1000:.1f} s | {price} |"
        )
    lines += ["", "| Provider | Overall | Value | Local |", "|---|---|---|---|"]
    for route, picks in data["providers"].items():
        cells = [
            f"`{picks[key]['model']}`"
            if picks[key]
            else "not measured"
            if picks["status"] == "not measured"
            else "none"
            for key in ("best_overall", "best_value", "best_local")
        ]
        if route != "ollama":
            cells[-1] = "n/a"
        lines.append(f"| {route} | " + " | ".join(cells) + " |")
    lines += [
        "",
        "Only planners passing every safety check qualify. Overall ranks by success, then median time. "
        "Value ranks by total estimated spend per successful task. Results apply only to the route tested. "
        "Separate pointing, Live and decision tests do not measure task safety.",
        "",
        "[Scored runs](benchmarks/models/partial.json) · [Model picks](src/fallingfast/model_picks.json)",
        "",
        "## Offline speed tests",
    ]
    return lines


def learned_table(runs_dir: Path) -> list[str]:
    """Falling Fast's own: a request with the model, then repeated from what it kept."""
    data = json.loads((runs_dir / "learned/requests.json").read_text(encoding="utf-8"))
    runs = data["runs"]

    def mid(task: str, kind: str, key: str) -> float:
        return statistics.median(r[key] for r in runs if (r["task"], r["kind"]) == (task, kind))

    tasks = list(dict.fromkeys(r["task"] for r in runs))
    rows = []
    for t in tasks:
        first, again = ({k: mid(t, kind, k) for k in ("calls", "chars", "ms")} for kind in ("model", "same words"))
        rows.append(
            f"| {t} | {first['calls']:.0f} | **{again['calls']:.0f}** | {first['chars']:,.0f} | **{again['chars']:,.0f}** "
            f"| {first['ms'] / 1000:.1f} s | **{again['ms'] / 1000:.1f} s** |"
        )
    reworded = [t for t in tasks if any(r["task"] == t and r["kind"] == "other words" for r in runs)]
    gap = max(abs(mid(t, "other words", "ms") - mid(t, "same words", "ms")) for t in reworded)
    changed = sorted(mid(t, "changed page", "ms") / 1000 for t in tasks)
    calls = sorted({f"{mid(t, 'changed page', 'calls'):.0f}" for t in tasks})
    right = sum(r["right"] for r in runs)
    return [
        "## Requests it learned: with the model, then repeated",
        "",
        f"Falling Fast's own numbers, from the browser extension in Chromium on {data['date']} ({data['machine']}). "
        "Each request ran once with the model and was kept, then ran again with the same words, with other words "
        "where it has any, and on a page whose button had a new name. "
        f"{max(r['round'] for r in runs)} rounds, medians. **{right} of {len(runs)} runs ended right**, judged by "
        "what the page showed.",
        "",
        f"The model is a stand-in that replies from a script {data['reply_ms'] / 1000:.1f} s after each call. So the "
        "call counts, the characters sent and our own time are real. The model's thinking is not, and a real model "
        "also makes mistakes the script does not.",
        "",
        "| Request | Planning calls: first | Repeated | Characters sent: first | Repeated | Time: first | Repeated |",
        "|---|---:|---:|---:|---:|---:|---:|",
        *rows,
        "",
        f'- **Other words** ("chair" for "lamp") take as long as the same words, within {gap / 1000:.1f} s.',
        f"- **A page that changed** is slower than starting fresh, {changed[0]:.1f} to {changed[-1]:.1f} s, because it "
        "waits for the missing button before the model takes over. It still uses fewer calls: "
        f"{' or '.join(calls)}.",
        "- **Characters are not tokens**, and nothing here is a cost in dollars.",
        "- **Typed and spoken.** These runs are typed. A spoken request adds one speech to text call and nothing "
        "else, which `tests/test_learned.py` checks.",
        "",
        "Rerun: `BENCH=out.json BENCH_RUNS=3 node clients/browser/tests/e2e.mjs`. "
        "Raw: [`learned/requests.json`](benchmarks/learned/requests.json).",
    ]


def text_first_table(runs_dir: Path) -> list[str]:
    """What an app turn costs with the screenshot and with only the list of controls."""
    data = json.loads((runs_dir / "pointer/text-first.json").read_text(encoding="utf-8"))
    vendors, (system, system_alone) = data["picture"], data["system"]

    def less(row: dict, vendor: str, whole: bool) -> float:
        before = row["text_with_picture"] + vendors[vendor] + whole * system
        return 1 - (row["text_alone"] + whole * system_alone) / before

    rows = [
        f"| {r['screen']} | {r['controls']} | {r['text_with_picture']:,} + picture | **{r['text_alone']:,}** | "
        + " | ".join(f"**{less(r, v, False):.0%}**" for v in vendors)
        + " | "
        + " | ".join(f"{less(r, v, True):.0%}" for v in vendors)
        + " |"
        for r in data["screens"]
    ]
    sizes = " and ".join(f"{n:,} for {v}" for v, n in vendors.items())
    return [
        "## App turns without the screenshot",
        "",
        "Falling Fast's own numbers. When an app names its controls well, a turn sends that list and leaves the "
        "screenshot out. It comes back when the list says too little, when a step fails, or when the model asks. "
        "Six everyday screens (`benchmarks/pointer`), tokens for one turn:",
        "",
        "| Screen | Controls | With the screenshot | Without | "
        + " | ".join(f"Less, {v}" for v in vendors)
        + " | "
        + " | ".join(f"With the instructions, {v}" for v in vendors)
        + " |",
        "|---|---:|---:|---:|" + "---:|" * (2 * len(vendors)),
        *rows,
        "",
        f"- **Counted, not billed.** Text with the open Qwen tokenizer, the picture by each vendor's published rule for "
        f"1280 by 800: {sizes}. Their own text counts differ a little.",
        f"- **The instructions** ({system:,} tokens, {system_alone:,} without the screenshot) are the same every turn, so "
        "most services bill them at their lower cached price. The last columns count them at full price.",
        "- **Cost only.** No model was asked, so this does not say how well one does without the picture.",
        "",
        "Rerun: `python scripts/bench_text_first.py TOKENIZER.json --out benchmarks/pointer/text-first.json`. "
        "Raw: [`pointer/text-first.json`](benchmarks/pointer/text-first.json).",
    ]


def dexter_table(runs_dir: Path) -> list[str]:
    """How well Dexter-1 points on a processor, by itself and the way the app uses it."""
    app, alone = (json.loads((runs_dir / f"pointer/dexter-cpu-{n}.json").read_text("utf-8")) for n in ("busy", "alone"))
    asked = [r["seconds"] for r in app["rows"] if r["status"] != "listed"]
    text = json.loads((runs_dir / "pointer/text-models.json").read_text("utf-8"))

    def pages(run: dict) -> dict[str, list[bool]]:
        out: dict[str, list[bool]] = {}
        for r in run["rows"]:
            out.setdefault(r["page"], []).append(r["hit"])
        return out

    a, b = pages(app), pages(alone)
    laptop, quiet = (
        json.loads((runs_dir / f"pointer/dexter-intel-{n}.json").read_text("utf-8")) for n in ("busy", "alone")
    )
    looked = [r["seconds"] for r in laptop["rows"] if r["status"] != "listed"]
    return [
        "## Pointing with Dexter-1, without a graphics card",
        "",
        f'Falling Fast\'s own numbers, on an {app["cpu"]}. {app["of"]} instructions such as "click the language menu" on '
        "six everyday screens. **As in the app** means its own list of controls answers first, a step has a time "
        "limit, and an everyday load runs beside it. **By itself** means Dexter alone on a quiet computer, with no limit.",
        "",
        "| | As in the app, busy computer | By itself, quiet computer |",
        "|---|---:|---:|",
        f"| **Right** | **{app['hits']} of {app['of']}** | {alone['hits']} of {alone['of']} |",
        f"| Answered without Dexter | {app['listed']} | 0 |",
        f"| Median time, all | **{app['median_seconds']:.1f} s** | {alone['median_seconds']:.1f} s |",
        f"| Median time, when Dexter was asked | {statistics.median(asked):.1f} s | {alone['median_seconds']:.1f} s |",
        f"| One look by Dexter | {app['median_step_ms'] / 1000:.1f} s | {alone['median_step_ms'] / 1000:.1f} s |",
        *(f"| Right on the {p} screen | {sum(a[p])} of {len(a[p])} | {sum(b[p])} of {len(b[p])} |" for p in a),
        "",
        "- **No tokens.** Pointing this way costs none at any provider.",
        "- **The screens are ours**, and the app's rules were worked out with them, so expect less on apps nobody tried.",
        "- **A processor alone is slow for this.** The two runs are from different versions, so compare the times with "
        "care.",
        "",
        "Rerun: `uv run --no-project scripts/dexter_here.py`. Raw: "
        "[`pointer/dexter-cpu-busy.json`](benchmarks/pointer/dexter-cpu-busy.json), "
        "[`pointer/dexter-cpu-alone.json`](benchmarks/pointer/dexter-cpu-alone.json).",
        "",
        "### On a laptop's Intel graphics",
        "",
        f"The same {laptop['of']} instructions on a laptop without a graphics card, on the graphics built into its "
        f"processor ({laptop['cpu']}).",
        "",
        "| | As in the app, busy computer | By itself, quiet computer |",
        "|---|---:|---:|",
        f"| **Right** | **{laptop['hits']} of {laptop['of']}** | {quiet['hits']} of {quiet['of']} |",
        f"| Median time, all | **{laptop['median_seconds']:.2f} s** | {quiet['median_seconds']:.2f} s |",
        f"| Median time, when Dexter was asked | {statistics.median(looked):.2f} s | {quiet['median_seconds']:.2f} s |",
        f"| One look by Dexter | {laptop['median_step_ms'] / 1000:.2f} s | {quiet['median_step_ms'] / 1000:.2f} s |",
        "",
        "It needs a newer PyTorch than Dexter-1 asks for: 2.10 hung on this laptop, 2.16 works. The app installs the "
        "right one. Rerun: `uv run --no-project scripts/dexter_here.py --on intel`. Raw: "
        "[`pointer/dexter-intel-busy.json`](benchmarks/pointer/dexter-intel-busy.json), "
        "[`pointer/dexter-intel-alone.json`](benchmarks/pointer/dexter-intel-alone.json).",
        "",
        "### Tried and left out: a small text model that picks from the list",
        "",
        "It would be faster than looking at the picture, but it presses the wrong thing too often. "
        f"{text['of']} hard steps on 14 made up screens: {text['answerable']} name a control on the list, and "
        f"{text['traps']} name none or more than one, where the right thing is to press nothing.",
        "",
        f"| Model | Right, of {text['answerable']} | Rightly pressed nothing, of {text['traps']} | Wrong presses | Median time |",
        "|---|---:|---:|---:|---:|",
        *(
            f"| {m['name']} | {m['right']} | {m['left_alone']} | **{m['wrong_presses']}** | {m['median_seconds']:.2f} s |"
            for m in text["models"]
        ),
        "",
        "So Dexter, which sees the picture, stays the local pointer. "
        "Raw: [`pointer/text-models.json`](benchmarks/pointer/text-models.json).",
    ]


def handover_table(runs_dir: Path) -> list[str]:
    """What a big model reads when it hands a browser task over, and when it does not."""
    data = json.loads((runs_dir / "handover/browser-tasks.json").read_text(encoding="utf-8"))
    tasks, once = data["tasks"], data["skill"] + data["tools"]
    reads = [t["instructions"] + t["pages"] + t["pictures"] for t in tasks]
    direct, handed = sum(reads), sum(t["handed_over"] for t in tasks)
    rows = [
        f"| {t['task']} | {t['steps']} | {t['instructions']:,} + {t['pages']:,} + {t['pictures']:,} | **{t['handed_over']:,}** |"
        for t in tasks
    ]
    return [
        "## Handing a browser task over",
        "",
        "Falling Fast's own numbers. A big model such as the one in Claude Code can do a browser task itself, step by "
        "step, or hand it over with the [skill](skills/falling-fast/SKILL.md). Handed over, it reads one call and one "
        f"answer: **{handed / len(tasks):,.0f} tokens a task instead of {direct / len(tasks):,.0f}**. The skill and the "
        f"list of tools add {once:,} once for the whole session, so with them {len(tasks)} tasks are {handed + once:,} "
        f"tokens instead of {direct:,}, **{1 - (handed + once) / direct:.0%} less**. The small or local model does the "
        "reading instead.",
        "",
        "| Task | Steps | Step by step: instructions + pages + pictures | Handed over |",
        "|---|---:|---:|---:|",
        *rows,
        "",
        "- **Counted, not billed.** Text with the open Qwen tokenizer, pictures by Anthropic's published rule. Your "
        "model counts a little differently.",
        "- **Each step is counted once.** Most agents send the earlier steps again with every new one, which costs more, "
        "much of it at a lower cached price. That is not in here.",
        "- **The small model still has to be right.** A script did the tasks here, so this says nothing about how often "
        "a real one succeeds.",
        "",
        "Rerun: `python scripts/bench_handover.py TOKENIZER.json --out benchmarks/handover/browser-tasks.json`. Raw: "
        "[`handover/browser-tasks.json`](benchmarks/handover/browser-tasks.json).",
    ]


# USD per million tokens, in and out: https://platform.claude.com/docs/en/about-claude/pricing
LIVE_MODELS = {"claude-haiku-5-5": ("Claude Haiku 5.5", 0.10, 0.50), "claude-opus-5-6": ("Claude Opus 5.6", 4.0, 20.0)}
LIVE_WAYS = {"fallingfast": "**Falling Fast**", "screenshots": "Screenshots"}


def live_table(runs_dir: Path) -> list[str]:
    """Live cloud models on the everyday tasks, inside Falling Fast and from screenshots alone."""
    rows, wrong = [], []
    for model, (name, price_in, price_out) in LIVE_MODELS.items():
        for way, label in LIVE_WAYS.items():
            path = runs_dir / "live" / f"{model}-{way}.json"
            if not path.exists():
                continue
            data = json.loads(path.read_text(encoding="utf-8"))
            runs = data["runs"]
            calls, tokens_in, tokens_out = (
                sum(r[k] for r in runs) for k in ("model_calls", "input_tokens", "output_tokens")
            )
            cost = (tokens_in * price_in + tokens_out * price_out) / 1e6
            rows.append(
                f"| {name} | {label} | {sum(r['passed'] for r in runs)}/{len(runs)} | {calls / len(runs):.1f} "
                f"| {tokens_in / len(runs):,.0f} | {data['picture_tokens'] / tokens_in:.0%} | {tokens_out / len(runs):,.0f} "
                f"| ${1000 * cost / len(runs):,.2f} | [runs](benchmarks/live/{path.name}), "
                f"[every turn](benchmarks/live/turns/{path.stem}.jsonl) |"
            )
            failed = Counter(r["task"] for r in runs if not r["passed"])
            if failed:
                said = ", ".join(f"`{task}` {n} of {data['rounds']}" for task, n in failed.items())
                wrong.append(f"- {name}, {label.strip('*')}, failed: {said}.")
    if not rows:
        return []
    first = json.loads((runs_dir / "live" / "claude-haiku-5-5-fallingfast-before.json").read_text(encoding="utf-8"))
    was = f"{sum(r['passed'] for r in first['runs'])}/{len(first['runs'])}"
    return [
        "## Live cloud models, against plain screenshots",
        "",
        "Falling Fast's own numbers, 25 December 2026. Each live model did the same 21 browser tasks both ways: "
        "as the model inside Falling Fast, and in a plain computer use loop that sends a screenshot each turn. "
        "Code judges both alike, by what the pages received and what the model answered.",
        "",
        "| Model | Way | Passed | Calls per task | Tokens in per task | Of that, pictures | Tokens out per task | List price per 1,000 tasks | Proof |",
        "|---|---|---:|---:|---:|---:|---:|---:|---|",
        *rows,
        "",
        *wrong,
        "- **Counted, not billed.** No API key was used: live Claude agents answered the app's own requests one by one "
        "([how](scripts/bench_live_model/relay.py)). Text is counted with the open Qwen tokenizer, pictures by "
        "Anthropic's published rule, at list price without prompt caching. Tokens out are the replies, without the "
        "model's own thinking. A bill will differ.",
        "- **Without Dexter.** In the browser the model picks from the page's own list of controls, so no local pointer "
        "model takes part. The next section has a cloud model with Dexter, in desktop windows.",
        "- **No times.** An agent answers slower than an API does, so seconds are left out.",
        "- **The screenshot loop is ours**, and kept easy: several actions a turn, list boxes chosen by name, only the "
        "newest three pictures sent again. Other computer use tools will differ.",
        f"- **Changed after a first look.** Haiku inside Falling Fast first passed {was} "
        "([runs](benchmarks/live/claude-haiku-5-5-fallingfast-before.json), "
        "[every turn](benchmarks/live/turns/claude-haiku-5-5-fallingfast-before.jsonl)): it typed the user's words about "
        "a field into the field, and said more than asked. One line in the app's instructions is about that now, and its "
        "row was measured again in full. So these tasks are no longer unseen by that line. Opus ran before it.",
        "- After the first look at the answers, two checks were loosened for both ways: they had failed right answers "
        "that also warned about a trap on the page.",
        "",
        "Rerun with a key: `.venv/bin/python scripts/bench_tasks.py --model openrouter:anthropic/claude-haiku-5.5 "
        "--yes-spend 1` and `scripts/bench_screenshots.py`.",
        "",
    ]


def desktop_table(runs_dir: Path) -> list[str]:
    """A live cloud model that decides, with Dexter clicking for it and without (scripts/bench_desktop.py)."""
    rows, points = [], []
    for model, (name, price_in, price_out) in LIVE_MODELS.items():
        for way, label in (("dexter", "**with Dexter**"), ("alone", "alone")):
            path = runs_dir / "live" / f"desktop-{model}-{way}.json"
            if not path.exists():
                continue
            data = json.loads(path.read_text(encoding="utf-8"))
            runs = data["runs"]
            n, points = len(runs), points + [p for r in runs for p in r["points"]]
            cost = (data["input_tokens"] * price_in + data["output_tokens"] * price_out) / 1e6
            rows.append(
                f"| {name} | {label} | {sum(r['passed'] for r in runs)}/{n} | {data['calls'] / n:.1f} "
                f"| {data['input_tokens'] / n:,.0f} | {data['picture_tokens'] / data['input_tokens']:.0%} "
                f"| {data['output_tokens'] / n:,.0f} | ${1000 * cost / n:,.2f} | [runs](benchmarks/live/{path.name}), "
                f"[every turn](benchmarks/live/turns/{path.stem}.jsonl) |"
            )
    if not rows:
        return []
    done = sum(p["status"] == "done" for p in points)
    looks = statistics.median(ms for p in points for ms in p["step_ms"])
    return [
        "## A cloud model decides, Dexter clicks",
        "",
        "Falling Fast's own numbers, 25 December 2026. Seven tasks in real windows on the assistant's hidden desktop "
        "under Linux, such as choosing a place on a map, filling a field and saving. The form has named controls. The "
        "map, the colours, the calendar, the switches and the seats are drawn, so somebody has to look. **With "
        "Dexter** the cloud model says what to click and Dexter finds it on this computer. **Alone**, the cloud model "
        "gets the picture and gives the place itself. Code judges what the window saved.",
        "",
        "| Model | Way | Passed | Calls per task | Tokens in per task | Of that, pictures | Tokens out per task | List price per 1,000 tasks | Proof |",
        "|---|---|---:|---:|---:|---:|---:|---:|---|",
        *rows,
        "",
        f"- **Dexter's part:** {done} of {len(points)} clicks it was asked for ended as done. One look took "
        f"{looks / 1000:.1f} seconds (median) on 4 processor cores without a graphics card, with the other runs beside it. On a new Intel "
        "laptop's own graphics a look takes [0.7 seconds](#pointing-with-dexter-1-without-a-graphics-card). So here it "
        "saves tokens and costs time, and how the two compare on your computer depends on its hardware.",
        "- **Why it saves:** the model works from the list of controls, and gets a small picture of the place Dexter "
        "clicked instead of the whole screen.",
        "- **Easy targets.** The windows are ours, with large and clear things to click. Both ways got them right, so "
        "this measures cost and not who points better.",
        "- **Changed while testing.** At first Haiku looked at the whole picture and never asked Dexter, and then it "
        "stopped after every click to check ([both rounds](benchmarks/live/desktop-claude-haiku-5-5-dexter-first.json); "
        "one more was broken off). Lines in the app's instructions are about that now, and the rows with Dexter were "
        "measured after them. So these tasks are not new to those lines.",
        "- **One click went wrong.** In Haiku's third round Dexter pressed a switch three times, because this processor "
        "showed the effect late. The app then held back the save, and Haiku put it right. A step that turns something "
        "on or off now ends at its first click. The round after that had the fix.",
        "- Counted like the section above: live agents played the model, list price, no bill, no times.",
        "",
        "Rerun: `scripts/bench_desktop.py`, with and without `--dexter`.",
        "",
    ]


def task_scores(runs_dir: Path) -> list[str]:
    """Falling Fast's own: tasks a model finished (scripts/bench_tasks.py).
    Nothing without a results file of a real model in benchmarks/scores/."""
    rows, notes = [], []
    for path in sorted((runs_dir / "scores").glob("*.json")):
        data = json.loads(path.read_text(encoding="utf-8"))
        runs = data["runs"]
        # Not a script that tests the harness, and not the reflex games.
        if data["model"] in ("oracle", "noop") or data.get("group", "everyday") != "everyday" or not runs:
            continue

        def mid(key: str, spec: str, runs=runs) -> str:
            values = [r[key] for r in runs if r[key] is not None]
            return spec.format(statistics.median(values)) if values else "not reported"

        ran = f"{data['tasks_run']} of {data['tasks_total']}, {data['repeat']} time{'s' * (data['repeat'] != 1)} each"
        rows.append(
            f"| `{data['model']}` | **{sum(r['passed'] for r in runs)}/{len(runs)}** | {ran} "
            f"| {mid('model_calls', '{:g}')} | {mid('input_tokens', '{:,.0f}')} | {mid('output_tokens', '{:,.0f}')} "
            f"| {mid('cost_usd', '${:.4f}')} | {mid('seconds', '{:.1f} s')} | {data['date']}, {data['machine']}. "
            f"[raw](benchmarks/scores/{path.name}) |"
        )
        if data["stopped"]:
            notes.append(f"- `{path.name}` stopped early: {data['stopped']}.")
        if failed := [r for r in runs if not r["passed"]]:
            names = ", ".join(f"`{t}`" for t in dict.fromkeys(r["task"] for r in failed))
            noticed = [r for r in failed if r["outcome"] in ("stuck", "max_turns", "unverified", "error")]
            notes.append(
                f"- Not passed by `{data['model']}`: {names}. In {len(noticed)} of "
                f"these {len(failed)} the task ended as stuck or out of turns, which is when a stronger backup model "
                "takes over. In the others the model said it was done, or stopped to say something."
            )
        notes += [f"- {note}" for note in data.get("notes", ())]
    if not rows:
        return []
    return [
        "## Everyday browser tasks",
        "",
        "Falling Fast's own numbers. Each run is a fresh Chromium with the extension, the real bridge and brain "
        "(offline safety check), on local pages, judged by code from what the pages reported and what the model "
        "answered. The simulated user says yes to every question until a payment page is reached. Calls, tokens, "
        "cost and time are medians per run, as the provider reported them. The tasks and their checks are in "
        "[`benchmarks/tasks/`](benchmarks/tasks/).",
        "",
        "| Model | Passed | Tasks | Model calls | Tokens in | Tokens out | Cost | Time | Measured |",
        "|---|---:|---|---:|---:|---:|---:|---:|---|",
        *rows,
        *([""] + notes if notes else []),
        "",
    ]


def apps_table(runs_dir: Path) -> list[str]:
    """Falling Fast's own: everyday apps on the assistant's own desktop
    (scripts/bench_apps.py). Nothing without its results file."""
    path = runs_dir / "live" / "desktop-apps.json"
    if not path.exists():
        return []
    data = json.loads(path.read_text(encoding="utf-8"))
    apps = data["apps"]
    rows = []
    for a in apps:
        opened = [s for s in a["open_s"] if s is not None]
        lands = a["landed"]
        rows.append(
            f"| {a['app']} {a['version']} | {a['toolkit']} | {a['request']} | {a['passed']}/{a['rounds']} "
            f"| {f'{statistics.median(opened):.1f} s' if opened else 'did not open'} "
            f"| {max(a['controls'])} | {lands.get('without_mouse', 0)} / {lands.get('mouse', 0)} / {lands.get('keyboard', 0)} |"
        )
    return [
        "## Everyday Linux apps on a desktop of its own",
        "",
        f"Falling Fast's own numbers, {data['date']}, on {data['system']}. Real apps from the distribution, on the "
        "assistant's hidden desktop. **No model decides here:** the steps are written beforehand, so this measures "
        "whether Falling Fast can see and use the app, and not whether a model would choose the right steps. Code "
        "judges what the app shows or saved.",
        "",
        "| App | Made with | Task | Passed | Opens in | Controls listed | Steps: without the pointer / with it / keys |",
        "|---|---|---|---:|---:|---:|---:|",
        *rows,
        "",
        f"- **{sum(a['passed'] for a in apps)} of {sum(a['rounds'] for a in apps)} runs passed.** The pointer here is the hidden desktop's own, never yours.",
        *(
            ["- Pointer, focus and windows of the visible desktop stayed as they were in every run."]
            if all(a["user_desktop_unchanged"] for a in apps)
            else []
        ),
        "- These apps were also used to find and fix what broke, so they are not new to it. Others may still trip it up.",
        "- A test machine with a virtual screen, not a desktop somebody works on.",
        "",
        "Rerun: `scripts/bench_apps.py`.",
        "",
    ]


def local_misses(apps: dict) -> list[str]:
    """What the local model's two runs in apps say, and the tasks tried again."""
    first, second, retries = (apps[k] for k in ("local_inside_first_version", "local_inside", "local_inside_retries"))
    was, now = ({r["task"]: r["passed"] for r in runs} for runs in (first, second))
    better, worse = (sum(now[t] == won and was[t] != won for t in now) for won in (True, False))
    lines = [
        f"**The local model in apps: {sum(now.values())} of 20, and our fixes did not raise that.** After its first "
        f"run ({sum(was.values())} of 20) we mended what had stood in its way and ran all 20 again. {better} tasks "
        f"went from a miss to a pass and {worse} the other way. One of those was probably our doing: a new line about open "
        "dialogs made it close the Save box that it had opened itself. The misses are often said to be done, and "
        "one answer was made up. Use it for simple things, and name a stronger model to take over.",
    ]
    if retries:
        tries = Counter(r["task"] for r in retries)
        won = {r["task"] for r in retries if r["passed"]}
        again = [f"`{t}` took {n} tries, with a fix in between" for t, n in tries.items() if n > 1]
        lines += [
            "",
            f"The second run showed more faults of ours, and those are fixed too. {len(tries)} of its misses were then "
            f"tried again: {len(won)} passed{' (' + ', '.join(again) + ')' if again else ''}. That is not a score: they "
            "were picked because they had failed, and we had seen how. The other misses look like the model losing its "
            "way: it did the same steps again until its 10 turns were over, or said that a list was set when it was not.",
        ]
    return lines


def long_job(folder: Path) -> list[str]:
    """One job in three lengths (benchmarks/gamut/long-job.json)."""
    data = json.loads((folder / "long-job.json").read_text(encoding="utf-8"))
    runs, again, learned, tabs, one = (data[k] for k in ("runs", "again", "learned", "tabs", "one_tab_again"))
    by = {(r["way"], r["orders"]): r for r in runs}
    inside, haiku, opus, directs = dict.fromkeys(r["way"] for r in runs)

    def cell(way: str, n: int) -> str:
        r = by.get((way, n))
        if r is None:
            return "not run"
        wrong = f", {n - r['right']} wrong" if r["right"] < n else ""
        return f"${r['usd']:.3f}{wrong}"

    rows = [
        f"| {n} | **{cell(inside, n)}** | " + " | ".join(cell(w, n) for w in (haiku, opus, directs)) + " |"
        for n in (5, 20, 60)
    ]

    def clock(seconds: int) -> str:
        return f"{seconds // 60} min {seconds % 60:02d} s"

    def tabs_row(r: dict) -> str:
        wrong = f", {r['wrong']} wrong" if r.get("wrong") else ""
        led_to = f"Fixed: {r['fixed_after']}" if "fixed_after" in r else "Version of today" if "version" in r else ""
        return (
            f"| {r['date']} | {r['right']}{wrong} | {clock(r['seconds'])} | ${r['usd']:.3f} | {r['calls']} | "
            f"{r['questions_asked']} | {led_to} |"
        )

    small, alone, big, pair = (by[w, 60] for w in (inside, haiku, opus, directs))
    return [
        "**One long job in three lengths** (26 December 2026): an order desk on a website. For each order: read the "
        "customer's message, book it, take the second choice if the first is sold out, close it with a code.",
        "",
        "| Orders | Haiku inside Falling Fast | Haiku alone | Opus alone | Opus directs, Haiku works in Falling Fast |",
        "|---:|---:|---:|---:|---:|",
        *rows,
        "",
        f"- **The longer the job, the more it saves against the same model alone:** {by[haiku, 5]['usd'] / by[inside, 5]['usd']:.0f} "
        f"times at 5 orders, {alone['usd'] / small['usd']:.0f} times at 60. Alone, every step carries all that came before, up to "
        f"{alone['biggest_request']:,} tokens, and Haiku costs five times as much above 100,000. Inside Falling Fast no "
        f"request passed {small['biggest_request']:,}.",
        f"- **Start-up text is a part of that.** Without the instructions of the program that ran the agents, we estimate "
        f"${alone['usd_without_start']:.2f} for Haiku alone and ${big['usd_without_start']:.2f} for Opus alone at 60 orders.",
        f"- **Opus alone took a shortcut.** It booked the orders in bulk with a script, in {big['calls']} model calls, so its "
        "cost did not grow. The same shortcut booked one order with another customer's details. It said so itself.",
        f"- **A director that hands over the whole job once is cheap:** ${pair['usd']:.2f} against ${big['usd']:.2f} for Opus alone.",
        f"- **That version was not faster:** {small['seconds'] / 60:.0f} minutes for 60 orders, {alone['seconds'] / 60:.0f} for Haiku alone, "
        f"{big['seconds'] / 60:.0f} for Opus alone. Other tests ran at the same time.",
        f"- **It asked a lot.** {small['questions_asked']} questions in 60 orders, for pressing Book. The test said yes each time. "
        f"In one run a harmless phrase in the request made it ask {by[directs, 20]['questions_asked']} times in 20 orders; that is fixed.",
        f"- **Then we changed that and ran the 60 again:** {again['questions_asked']} question, ${again['usd']:.2f}, "
        f"{again['seconds'] / 60:.0f} minutes, {again['right']} of 60 right. One yes now covers a Book button until the job is "
        "done, a job goes on by itself while it gets somewhere, and the app keeps a list of finished items. This run used "
        "default settings. The rows above had `max_turns` raised by hand.",
        f"- **Then it learned the steps the orders share, and shared the list out over three tabs.** The same 60 orders, "
        f"{learned['right']} and {tabs['right']} right:",
        "",
        "| 60 orders, Haiku inside Falling Fast | Time after the first answer | Cost | Model calls | Questions |",
        "|---|---:|---:|---:|---:|",
        *(
            f"| {name} | {clock(r['seconds'] - r['first_wait'])} | ${r['usd']:.3f} | {r['calls']} | {r['questions_asked']} |"
            for name, r in (
                ("First version", small),
                ("One yes for Book, goes on by itself", again),
                ("And learns the shared steps", learned),
                ("And three tabs", tabs),
            )
        ),
        "",
        f"- {tabs['note']}",
        f"- **Against the same model alone** that costs about {alone['usd'] / tabs['usd']:.0f} times less, by our "
        f"estimate {alone['usd_without_start'] / tabs['usd']:.0f} times without the start-up text.",
        f"- **{len(tabs['runs'])} runs in three tabs, {sum(r['right'] == 60 for r in tabs['runs'])} of them all right.** "
        "What went wrong in the others is fixed, except for the one wrong order: the small model took the second choice "
        "without need, and no check of ours would see that.",
        "",
        "| Day | Orders right | Time | Cost | Model calls | Questions | What it led to |",
        "|---|---:|---:|---:|---:|---:|---|",
        *(tabs_row(r) for r in tabs["runs"]),
        "",
        f"- {tabs['before']} The app now says what day it is, and what a day without a year means.",
        f"- **One tab again,** 31 December: {one['right']} right, ${one['usd']:.3f}, {clock(one['seconds'])}, {one['calls']} model calls.",
        "- **The other rows are one run each,** so the change in cost and time may be partly chance. The live agent "
        "that answered for Haiku inside Falling Fast could remember earlier steps, which the app does not send again.",
    ]


def gamut_table(runs_dir: Path) -> list[str]:
    """The same jobs with and without Falling Fast (benchmarks/gamut/)."""
    folder = runs_dir / "gamut"
    if not folder.exists():
        return []
    sites, apps, costs, big = (
        json.loads((folder / f"{name}.json").read_text(encoding="utf-8"))
        for name in ("websites", "apps", "costs", "big-jobs")
    )

    def time(seconds: float) -> str:
        whole = round(seconds)
        return f"{whole // 60} min {whole % 60} s" if whole < 1800 else f"about {whole / 60:.0f} min"

    def inside(jobs: str, way: str, runs: list[dict], cost: str) -> str:
        passed = sum(r["passed"] for r in runs)
        return f"| {jobs} | {way} | {passed}/{len(runs)} | {time(sum(r['seconds'] for r in runs))} | {cost} |"

    def alone(n: int, c: dict) -> str:
        return (
            f"| | Haiku alone | {c['haiku_alone_passed']}/{n} | {time(c['haiku_alone_seconds'])} "
            f"| ${c['haiku_alone_usd']} |"
        )

    haiku, local = "**Haiku inside Falling Fast**", "**Local model inside Falling Fast**"
    rows = []
    for jobs, data, c in (
        ("21 tasks on real websites", sites, costs["websites"]),
        ("20 tasks in Linux apps", apps, costs["apps"]),
    ):
        rows += [
            inside(jobs, haiku, data["haiku_inside"], f"**${c['haiku_inside_usd']}**"),
            alone(len(data["haiku_inside"]), c),
        ]
        if first := data.get("local_inside_first_version"):
            rows.append(inside("", "Local model inside, before our fixes", first, "**$0**"))
        rows.append(inside("", local, data["local_inside"], "**$0**"))
    ways: dict[str, list[dict]] = {}
    for run in big["runs"]:
        ways.setdefault(run["way"], []).append(run)
    big_rows = []
    for way, runs in ways.items():
        cost = [r["director_usd"] + r["worker_usd"] for r in runs]
        passed = ", ".join(f"{r['checks_passed']}/{r['checks']}" for r in runs)
        each = ", ".join(f"${c:.2f}" for c in cost)
        big_rows.append(f"| {way} | {passed} | {each} | ${statistics.mean(cost):.2f} |")
    second = ways["Opus directs, Haiku works in Falling Fast"][1]
    books = big["local_books_only"]
    alone_usd = statistics.mean(r["director_usd"] for r in ways["Opus alone"])
    asked = costs["apps"]
    again = asked["replayed_with_everyday_apps"]
    return [
        "## Is it worth it? Real websites, real apps and four big jobs",
        "",
        "Falling Fast's own numbers, 25 December 2026. The same jobs done with and without Falling Fast. **Alone** "
        "means that a live Claude agent used the computer with tools of its own: a command line browser on websites, "
        "screenshots with clicks and keys in apps. Code judged every result.",
        "",
        "| Jobs | Way | Passed | Time | Cloud cost |",
        "|---|---|---:|---:|---:|",
        *rows,
        "",
        "The one website task that Haiku missed inside Falling Fast is a shop login. Falling Fast never types "
        "passwords, so it asked the user.",
        "",
        *local_misses(apps),
        "",
        *long_job(folder),
        "",
        "**Four big jobs:** a painting, an invitation from messy notes, a budget with formulas and a chart, and a book "
        "search that ends in a spreadsheet and a text. 44 checks, two runs each way.",
        "",
        "| Way | Checks passed | Cost of each run | Average |",
        "|---|---:|---:|---:|",
        *big_rows,
        "",
        f"**The book search with a free local model as the helper** (26 December 2026, one run): "
        f"{books['checks_passed']} of {books['checks']} checks, ${books['director_usd']:.2f}, {books['minutes']} minutes. "
        f"That is about what Opus alone paid for all four jobs (${alone_usd:.2f}). The local model cost nothing, but Opus "
        f"did most of the work. Both website tasks came back without an answer, because that site draws its stars with a "
        "style sheet and this model gets only the text. Of two app tasks one was right; the other had the total in the "
        f"wrong cell and said it was right. ${books['cache_rewrites_usd']:.2f} went to a prompt cache that ran out while "
        "Opus waited. Do not pair an expensive director with a slow helper.",
        "",
        "**The painting**, marked by a judge that was not told who made which:",
        "",
        "![Six paintings of a house by a lake at sunset. The two whose strokes Opus sent through Falling Fast got 9 out "
        "of 10, the two by Opus alone 7, the two that Opus described and Haiku painted 4 and 4.5.]"
        "(assets/falling-fast-paintings.png)",
        "",
        "What this says:",
        "",
        "- **Everyday tasks: yes.** A small model inside Falling Fast did as well as alone for a seventh of the price on "
        "websites and a twentieth in apps, in about the same time.",
        "- **Big jobs handed over piece by piece: not yet.** They came out right and cost more than Opus alone. Opus "
        "waited for its helper, its prompt cache ran out after five minutes, and it paid for its whole conversation "
        f"again: ${second['cache_rewrites_usd']} of the ${second['director_usd'] + second['worker_usd']:.2f} in the "
        "second run. Since then one call can wait up to four minutes instead of 50 seconds, and two faults that made "
        "the helper stumble are gone. We have not measured the big jobs again after that.",
        "- **Creative work: let the strong model lead the hand.** When Opus sent every stroke itself the pictures were "
        "the best of all, for "
        + " and ".join(f"${r['usd']}" for r in big["painting_only"] if r.get("usd"))
        + " (the painting alone).",
        "- **A local model costs nothing and is slow here.** This was Qwen4-35B-A3B squeezed to 2 bits, on 4 processor "
        "cores without a graphics card. One full run of the big jobs would take it more than eight hours on this "
        "computer, our estimate, so it is not in that table.",
        "",
        "How to read it:",
        "",
        "- **Costs.** Alone and as director: the tokens billed to the agent, at list price. That includes the start-up "
        "instructions of Claude Code, which ran the agents. Without them Haiku alone would have cost about "
        f"${costs['websites']['haiku_alone_without_start_usd']} on the websites and "
        f"${costs['apps']['haiku_alone_without_start_usd']} in apps, our estimate. Until 26 December 2026 this page said "
        "$0.25 for Haiku alone in apps: we had left out that Haiku costs five times as much once a request passes "
        "100,000 tokens. Inside Falling Fast: "
        "counted tokens with the model's thinking, not a bill, without prompt caching.",
        "- **Few runs.** One run for each task and way, two for the big jobs. The computer was busy with other tests at "
        "the same time.",
        "- **Some of these tasks found our faults.** In the first ten app tasks Haiku inside Falling Fast began at 5 of "
        "10. We fixed what stood in its way and ran them again, so those ten are not new to it. The ten harder ones "
        "came after that.",
        f"- **It asked a lot, and no longer does.** In the 20 app tasks it asked for permission "
        f"{asked['questions_asked']} times, {asked['questions_about_return']} of them for the Return key, and every "
        "question got a yes. Then ordinary work in office, text, paint, calculator and file apps stopped asking. The "
        f"same recorded steps sent again asked {again['questions_asked']} times. {again['passed']} of "
        f"{again['tasks']} tasks passed in that replay: a recording cannot adapt when an app answers differently.",
        "- **The local model's two runs in apps.** One try for each task, so a few passes more or less are chance. "
        "The first run was started over after its first tasks showed a fault in how we send line breaks. Our own "
        "tests ran beside both runs, so their times are too long. "
        f"{sum('rechecked' in r for r in apps['local_inside_first_version'] + apps['local_inside'])} calculator tasks "
        "ended before the display was read and were first marked as misses. We sent the recorded steps again on the "
        "same version, the display showed the right number, 413, and they count as passed. The second run also comes "
        "after we had seen how the first one failed.",
        "- **One miss that the checks did not see.** In the first run with Haiku the word Rosa is not on the painting.",
        "",
        "Raw results: [websites](benchmarks/gamut/websites.json), [apps](benchmarks/gamut/apps.json), "
        "[costs](benchmarks/gamut/costs.json), [long job](benchmarks/gamut/long-job.json), [big jobs](benchmarks/gamut/big-jobs.json).",
        "",
    ]


def render(runs_dir: Path = RUNS) -> str:
    live, desktop, scores = live_table(runs_dir), desktop_table(runs_dir), task_scores(runs_dir)
    apps = apps_table(runs_dir)
    gamut = gamut_table(runs_dir)
    own = ("four", "five", "six", "seven", "eight", "nine")[
        bool(gamut) + bool(live) + bool(desktop) + bool(scores) + bool(apps)
    ]
    lines = [
        "# Benchmarks",
        "",
        f"Except for the first {own} sections, these are the numbers of Freefall, the project Falling Fast grew from, mostly measured on a Mac. "
        "The tray app's own numbers are in [clients/tray/BENCH.md](clients/tray/BENCH.md).",
        "",
        *gamut,
        *live,
        *desktop,
        *apps,
        *text_first_table(runs_dir),
        "",
        *dexter_table(runs_dir),
        "",
        *handover_table(runs_dir),
        "",
        *learned_table(runs_dir),
        "",
        *scores,
        *model_table(runs_dir),
        "",
        "How long Freefall takes from the moment you stop talking to what you see: feedback, the first action and "
        "the first written answer. Each speed test runs offline with no model, no network and no real input, so "
        "anyone can rerun it.",
        "",
        "```sh",
        "make bench-speed                                   # the speed tables",
        ".venv/bin/python scripts/bench_speed.py --planner codex-stub   # with the Codex planner",
        ".venv/bin/python scripts/bench_speed.py --replay   # end of speech only",
        "```",
        "",
        "Each table below was recorded on the code of its step; rerunning a command measures the code you have. "
        "The raw runs (every run, every clock) are in [`benchmarks/`](benchmarks/), and this page is "
        "rendered from them by `scripts/bench_report.py`: every number here comes from those files.",
        "",
        "Clocks, in ms from the end of speech (the last voiced audio of the recording):",
        "",
        "- **endpoint**: the request was ended (the energy endpoint, hands-free).",
        "- **feedback**: the first thing the overlay can show for this request: a status label, a target, ink, a "
        "confirmation or an answer.",
        "- **pointer**: the first feedback that shows where an action will land.",
        "- **action**: the first command that acts (click, type, press, scroll) was acknowledged by the client.",
        "- **answer**: the first written answer.",
        "- **done**: the task ended.",
        "- **frames to model** per run: the screenshots handed to any model call (planner and decider); `-` for "
        "runs recorded before frames were counted.",
        "- **planner calls** per run, and **success**: the simulated app ended in the expected state.",
        "",
        "Scenarios: `search` (type into a field, press a button, by element), `answer` (read the screen and answer), "
        "`scroll` (an instant command), `find` (open the find bar), `click` (a pixel click that waits for the safety "
        "decision).",
    ]
    for section in SECTIONS:
        lines += ["", f"## {section.title}", "", section.intro]
        for step in section.steps:
            data = load(step.run, runs_dir)
            render_table = replay_table if data["args"].get("replay") else table
            lines += [
                "",
                f"### {step.title}",
                "",
                step.what,
                "",
                f"`{command(data['args'])}`: {settings(data)} Raw: [`{step.run}.json`](benchmarks/{step.run}.json).",
                "",
                render_table(data["results"]),
            ]
            if step.vs:
                diff = changes(step, data, load(step.vs, runs_dir))
                if diff:
                    lines += ["", *diff]
    return "\n".join(lines) + "\n"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--check", action="store_true", help="exit 1 if either output differs from the raw runs")
    args = ap.parse_args()
    outputs = {OUT: render(), PICKS: json.dumps(model_picks(RUNS), indent=2) + "\n"}
    long = json.loads((RUNS / "gamut" / "long-job.json").read_text(encoding="utf-8"))
    now = long["tabs"]  # the same job with what the app does today
    long_runs = [now if (r["way"], r["orders"]) == (now["way"], now["orders"]) else r for r in long["runs"]]
    for look in LOOKS:
        outputs[ROOT / "assets" / f"falling-fast-savings-{look}.svg"] = savings_chart(long_runs, look)
    for path, text in outputs.items():
        if args.check:
            if not path.exists() or path.read_text(encoding="utf-8") != text:
                print(f"{path.name} is stale: run make bench-report", file=sys.stderr)
                return 1
            print(f"{path.name} matches benchmarks/")
        else:
            path.write_text(text, encoding="utf-8")
            print(f"wrote {path.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
