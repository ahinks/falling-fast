"""What leaving the screenshot out of a turn saves, on six everyday screens.

    python scripts/bench_text_first.py TOKENIZER.json [--out FILE]

The request is the app's own (brain/prompt.py), once with the screenshot and
once with only the list of controls (config.text_first). Text is counted with
the open tokenizer you name; the picture by the vendors' published rules for a
picture this size. No model is asked, so this says what a turn costs, not how
well a model does with it. Needs `tokenizers`.
"""

import argparse
import json
import math
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "src"))

from fallingfast.brain.prompt import build_context, system_prompt  # noqa: E402
from fallingfast.elements import ElementTable  # noqa: E402
from fallingfast.types import Frame  # noqa: E402

W, H = 1280, 800
# https://platform.claude.com/docs/en/build-with-claude/vision and
# https://developers.openai.com/api/docs/guides/images-vision, read 22 December 2026.
PICTURE = {
    "Claude": math.ceil(W / 28) * math.ceil(H / 28),
    "OpenAI": round(math.ceil(W / 32) * math.ceil(H / 32) * 1.2),
}


def main() -> None:
    from tokenizers import Tokenizer

    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("tokenizer", type=Path)
    p.add_argument("--out", type=Path)
    args = p.parse_args()
    count = Tokenizer.from_file(str(args.tokenizer))
    rows = []
    for name, controls in json.loads((ROOT / "benchmarks/pointer/controls.json").read_text(encoding="utf-8")).items():
        table = ElementTable("t", 1, W, H, dict(enumerate(controls, 1)))
        frame = Frame(b"", W, H, time.monotonic(), 1)

        def text(picture: bool, table=table, frame=frame) -> tuple[int, int]:
            system = system_prompt(elements=True, platform="linux", app_client=True, text_first=not picture)
            turn = build_context(
                task="Do what I asked", frame=frame, turn=2, max_turns=20, held="none", confirmed=[], feedback=[],
                elements=table.lines(picture=picture), picture=picture,
            )  # fmt: skip
            return len(count.encode(system).ids), len(count.encode(turn).ids)

        (_, seen), (_, read) = text(True), text(False)
        rows.append(
            {"screen": name, "controls": len(controls), "says_enough": table.says_enough()}
            | {"text_with_picture": seen, "text_alone": read}
        )
        saved = {v: 1 - read / (seen + n) for v, n in PICTURE.items()}
        print(f"{name:9} {len(controls):3} controls  {seen} + picture -> {read}", end="  ")
        print(
            ", ".join(f"{v} {s:.0%} less" for v, s in saved.items()), "" if table.says_enough() else "(sees it anyway)"
        )
    print("system prompt:", text(True)[0], "->", text(False)[0], "tokens (the same every turn, so it can be cached)")
    if args.out:
        result = {"picture": PICTURE, "system": [text(True)[0], text(False)[0]], "screens": rows}
        args.out.write_text(json.dumps(result, indent=1) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
