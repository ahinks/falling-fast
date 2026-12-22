"""What a big model saves when it hands a browser task to Falling Fast.

    python scripts/bench_handover.py TOKENIZER.json [--out FILE] [--task ID]

It runs the everyday browser tasks (scripts/bench_tasks.py) with the scripted
oracle and keeps every request the app sent for a model. That is what somebody
has to read to do the task. Handed over with the skill, the big model reads
only the skill and the tools once, and then one call and one answer per task.
Text is counted with the open tokenizer you name, pictures by Anthropic's
published rule. No model is asked, so this counts reading, not how well a
small model does the task. Needs `tokenizers` and what bench_tasks.py needs.
"""

from __future__ import annotations

import argparse
import asyncio
import base64
import json
import math
import sys
from io import BytesIO
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))

import bench_tasks  # noqa: E402  (adds src to the path)


def picture_tokens(url: str) -> int:
    # https://platform.claude.com/docs/en/build-with-claude/vision, read 22 December 2026.
    from PIL import Image

    w, h = Image.open(BytesIO(base64.b64decode(url.partition(",")[2]))).size
    return math.ceil(w / 28) * math.ceil(h / 28)


def tools() -> list[dict]:
    """The tools as a big model's app lists them."""
    from fallingfast.mcp import build

    listed = asyncio.run(build().list_tools())
    return [{"name": t.name, "description": t.description, "input_schema": t.input_schema} for t in listed]


def main() -> None:
    from tokenizers import Tokenizer

    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("tokenizer", type=Path)
    p.add_argument("--out", type=Path)
    p.add_argument("--task", help="one task only")
    args = p.parse_args()
    encoder = Tokenizer.from_file(str(args.tokenizer))
    count = lambda text: len(encoder.encode(text).ids)  # noqa: E731

    asked: list[dict] = []
    read_body = bench_tasks.Quiet.body

    def body(handler):
        got = read_body(handler)
        if isinstance(got, dict) and "messages" in got:
            asked.append(got)
        return got

    bench_tasks.Quiet.body = body
    cfg = bench_tasks.load_config()
    rows = []
    for task in bench_tasks.load_tasks():
        if args.task not in (None, task["id"]):
            continue
        asked.clear()
        ran = asyncio.run(bench_tasks.run_task(task, "oracle", cfg, None))
        system = turns = pictures = 0
        for request in asked:
            for m in request["messages"]:
                parts = m["content"] if isinstance(m["content"], list) else [{"type": "text", "text": m["content"]}]
                words = sum(count(x["text"]) for x in parts if x["type"] == "text")
                pictures += sum(picture_tokens(x["image_url"]["url"]) for x in parts if x["type"] == "image_url")
                system, turns = (system + words, turns) if m["role"] == "system" else (system, turns + words)
        call = json.dumps({"text": task["request"], "place": "browser", "wait_s": 45})
        answer = json.dumps(
            {"id": 1, "title": task["request"], "state": "done", "outcome": "completed", "notes": [ran["answer"]]}
        )
        rows.append(
            {"task": task["id"], "passed": ran["passed"], "steps": len(asked), "instructions": system}
            | {"pages": turns, "pictures": pictures, "handed_over": count(call) + count(answer)}
        )
        print(rows[-1], flush=True)
    skill = count((ROOT / "skills/falling-fast/SKILL.md").read_text(encoding="utf-8"))
    result = {"skill": skill, "tools": count(json.dumps(tools())), "tasks": rows}
    print({k: result[k] for k in ("skill", "tools")})
    if args.out:
        args.out.write_text(json.dumps(result, indent=1) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
