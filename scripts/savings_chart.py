"""The cost of one long job as a picture for the README, light and dark.

Drawn from benchmarks/gamut/long-job.json by bench_report.py, so it changes
with the runs. The faded part of a bar is what the start-up text of the agent
program cost, by our estimate."""

from __future__ import annotations

ORDERS = 60
LOOKS = {
    "light": dict(ink="#1f2328", soft="#59636e", line="#d1d9e0", ours="#6d28d9", other="#6b7280", back="#ffffff"),
    "dark": dict(ink="#f0f6fc", soft="#9198a1", line="#3d444d", ours="#8b5cf6", other="#8b93a1", back="#0d1117"),
}
LEFT, RIGHT, TOP, BAND, BAR, WIDE = 300, 90, 96, 46, 22, 860


def _bar(x: float, y: float, w: float, fill: str, opacity: float, end: bool) -> str:
    r = min(4, w) if end else 0
    path = f"M{x:.1f} {y}h{w - r:.1f}q{r} 0 {r} {r}v{BAR - 2 * r}q0 {r} -{r} {r}h-{w - r:.1f}z"
    return f'<path d="{path}" fill="{fill}" fill-opacity="{opacity}"/>'


def savings_chart(runs: list[dict], look: str) -> str:
    c = LOOKS[look]
    rows = sorted((r for r in runs if r["orders"] == ORDERS), key=lambda r: r["usd"])
    top = 1.25
    scale = (WIDE - LEFT - RIGHT) / top
    high = TOP + BAND * len(rows) + 62
    foot = TOP + BAND * len(rows)
    said = "; ".join(f"{r['way']} ${r['usd']:.2f}" for r in rows)
    out = [
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {WIDE} {high}" width="{WIDE}" height="{high}" role="img" '
        f"font-family=\"-apple-system, 'Segoe UI', 'Noto Sans', Helvetica, Arial, sans-serif\">",
        f"<title>Cost of booking {ORDERS} orders on a website: {said}</title>",
        f'<rect width="{WIDE}" height="{high}" rx="8" fill="{c["back"]}"/>',
        f'<text x="24" y="36" font-size="19" font-weight="600" fill="{c["ink"]}">One long job: {ORDERS} orders '
        "booked on a website</text>",
        f'<text x="24" y="60" font-size="14" fill="{c["soft"]}">Cloud cost in dollars at list price, one run each. '
        "Purple: with Falling Fast. Grey: without.</text>",
    ]
    for tick in (0, 0.25, 0.5, 0.75, 1, 1.25):
        x = LEFT + tick * scale
        out.append(f'<path d="M{x:.1f} {TOP - 8}V{foot}" stroke="{c["line"]}" stroke-width="1"/>')
        out.append(
            f'<text x="{x:.1f}" y="{foot + 20}" font-size="13" text-anchor="middle" fill="{c["soft"]}">${tick:.2f}</text>'
        )
    for i, r in enumerate(rows):
        y = TOP + BAND * i + (BAND - BAR) // 2 - 4
        fill = c["ours"] if "Falling Fast" in r["way"] else c["other"]
        own, all_ = r["usd_without_start"] * scale, r["usd"] * scale
        name = r["way"].replace("Opus directs, Haiku works in Falling Fast", "Opus directs Haiku in Falling Fast")
        wrong = r["orders"] - r["right"]
        name += f" ({wrong} order wrong)" if wrong else ""
        out.append(
            f'<text x="{LEFT - 14}" y="{y + 16}" font-size="14" text-anchor="end" fill="{c["ink"]}">{name}</text>'
        )
        split = all_ - own > 3
        out.append(_bar(LEFT, y, own, fill, 1, not split))
        if split:
            out.append(_bar(LEFT + own + 2, y, all_ - own - 2, c["back"], 1, True))  # hides the grid
            out.append(_bar(LEFT + own + 2, y, all_ - own - 2, fill, 0.4, True))
        out.append(
            f'<text x="{LEFT + all_ + 10:.1f}" y="{y + 16}" font-size="15" font-weight="600" fill="{c["ink"]}">'
            f"${r['usd']:.2f}</text>"
        )
    out.append(
        f'<text x="24" y="{high - 14}" font-size="13" fill="{c["soft"]}">Faded part: start-up text of the program that '
        "ran the AI, our estimate. Haiku inside Falling Fast has none.</text>"
    )
    return "\n".join([*out, "</svg>"]) + "\n"
