#!/usr/bin/env python3
"""Local review sheet and paired image viewer. No classifier or network access."""

import argparse
import html
import json
import os
from pathlib import Path
from urllib.parse import quote

from PIL import Image, ImageDraw


def frames(root):
    return {
        row["slot"]: row
        for row in map(json.loads, (root / "frames.jsonl").read_text().splitlines())
        if row["status"] == "ok"
    }


def sheet(root, rows):
    # Spread the samples through the ordered survey instead of showing one seed.
    count = min(16, len(rows))
    if not count:
        raise ValueError("No usable images")
    sheet = Image.new("RGB", (4 * 384, ((count + 3) // 4) * 241), "#151b1a")
    draw = ImageDraw.Draw(sheet)
    samples = list(rows.values())
    for i in range(count):
        r = samples[i * len(samples) // count]
        x, y = i % 4 * 384, i // 4 * 241
        with Image.open(root / r["file"]) as im:
            sheet.paste(im.resize((380, 214), Image.Resampling.LANCZOS), (x, y))
        draw.text(
            (x + 6, y + 218),
            f"#{r['slot']:04d}    Seed {r['seed']}    {r['clearance']:.0f} m above surface",
            fill="white",
        )
    sheet.save(root / "sheet.jpg", quality=95)


def pair(root, rows, other):
    later = frames(other)
    out = [
        '<!doctype html><meta charset="utf-8"><title>Paired flyovers</title>',
        "<style>body{background:#171b1c;color:#ddd;font:15px system-ui}"
        "img{width:49.8%}header{position:sticky;top:0;background:#171b1c;padding:10px}</style>",
        f"<header>Left　{html.escape(root.name)}　　　 Right　{html.escape(other.name)}</header>",
    ]
    missing = 0
    for k, a in rows.items():
        b = later.get(k)
        out.append(f"<p>#{k}　Seed {a['seed']}</p>")
        if b is None:
            missing += 1
            out.append("Missing or rejected comparison")
            continue
        # JSON float round trips can differ by one ULP after adding a
        # spring offset. A nanometer remains far below one native cell.
        moved = any(abs(x - y) > 1e-9 for x, y in zip(a["eye"], b["eye"], strict=True))
        if moved or any(
            a[field] != b[field] for field in ("seed", "direction", "far", "fov")
        ):
            raise ValueError(f"Unmatched camera in slot {k}. Use --replay.")
        for path, r in [(root, a), (other, b)]:
            url = quote(os.path.relpath(path / r["file"], other))
            out.append(f'<a href="{url}"><img loading="lazy" src="{url}"></a>')
    (other / "compare.html").write_text("\n".join(out))
    print(f"{len(rows) - missing} matched, {missing} missing · {other}/compare.html")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("survey", type=Path)
    parser.add_argument("comparison", type=Path, nargs="?")
    args = parser.parse_args()
    baseline = frames(args.survey)
    sheet(args.survey, baseline)
    if args.comparison:
        pair(args.survey, baseline, args.comparison)
