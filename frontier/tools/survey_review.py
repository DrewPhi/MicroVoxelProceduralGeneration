#!/usr/bin/env python3
"""Local review sheet and paired image viewer. No classifier or network access."""

import argparse
import html
import json
import math
import os
from pathlib import Path
from urllib.parse import quote

import numpy as np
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


def compare_images(before, after, prior=None):
    with Image.open(before) as a, Image.open(after) as b:
        if a.size != b.size:
            raise ValueError("Mismatched capture dimensions")
        delta = np.abs(np.asarray(a.convert("RGB"), dtype=np.int16)
                       - np.asarray(b.convert("RGB"), dtype=np.int16))
        left, right = (np.asarray(im.convert("L"), dtype=np.int16) for im in (a, b))
    # Keep sharpness and temporal residuals next to colour error. A
    # blurred image can suppress noise while losing individual branches.
    # All values are display codes. None establishes perceptual quality.
    def variation(x):
        return float(sum(np.abs(np.diff(x, axis=i)).sum() for i in (0, 1))
                     / max(1, 2 * x.size - sum(x.shape)))

    residual = right - left
    report = dict(changed_pixels=int(np.any(delta, axis=2).sum()),
                  mean_absolute_channel_error=float(delta.mean()),
                  max_channel_error=int(delta.max()),
                  reference_edge_contrast=variation(left), replay_edge_contrast=variation(right),
                  edge_residual=variation(residual),
                  luma_p95=int(np.percentile(np.abs(residual), 95)))
    if prior is not None:
        # Subtract the reference's change at each screen pixel. This is
        # an error in frame differences, with no estimated optical flow.
        report["temporal_residual"] = float(np.abs(residual - prior).mean())
    return report, residual


def adjacent(a, b):
    return (a is not None and b["slot"] == a["slot"] + 1
            and a["seed"] == b["seed"] and a["fov"] == b["fov"]
            and a["far"] == b["far"] and math.dist(a["eye"], b["eye"]) <= 32
            and math.dist(a["direction"], b["direction"]) <= .125
            and abs(a.get("roll", 0) - b.get("roll", 0)) <= 10
            and "garden" not in (b.get("native") or {}))


def compare_ranges(before, after, ranges):
    """Quantify the two sides of the aperture separately from unknown sky."""
    with np.load(ranges, allow_pickle=False) as data:
        tags = data["tags"]
    with Image.open(before) as a, Image.open(after) as b:
        if (tags.dtype != np.uint8 or tags.shape != (a.height, a.width) or a.size != b.size
                or np.any((tags != 0) & ((tags < 8) | (tags > 30) | ((tags & 7) == 7)))):
            raise ValueError("Mismatched native range data")
        error = np.asarray(b.convert("RGB"), dtype=np.int16) - np.asarray(a.convert("RGB"), dtype=np.int16)
        left, right = (np.asarray(im.convert("L"), dtype=np.int16) for im in (a, b))
    rows = {}
    for band, label in enumerate(("under_5400", "5400_5850", "5850_6000", "6000_6150",
                                  "6150_6600", "6600_8000", "over_8000")):
        valid = (tags != 0) & ((tags & 7) == band)
        if not valid.any():
            continue
        region = error[valid]
        # Only edges whose two reference endpoints fall in this band.
        down = valid[1:, :] & valid[:-1, :]
        across = valid[:, 1:] & valid[:, :-1]
        pairs = int(down.sum() + across.sum())

        def contrast(image):
            if not pairs:
                return None
            delta = np.abs(image[1:, :] - image[:-1, :])[down].sum()
            delta += np.abs(image[:, 1:] - image[:, :-1])[across].sum()
            return float(delta / pairs)

        row = dict(count=len(region), mean_absolute_channel_error=float(np.abs(region).mean()),
                   bias_rgb=region.mean(axis=0).tolist(), pairs=pairs,
                   reference_edge_contrast=contrast(left), replay_edge_contrast=contrast(right))
        for code, kind in enumerate(("ground_and_edits", "water", "plants"), 1):
            diff = error[tags == band + 8 * code]
            if len(diff):
                row[kind] = dict(count=len(diff), mean_absolute_channel_error=float(np.abs(diff).mean()),
                                 bias_rgb=diff.mean(axis=0).tolist())
        rows[label] = row
    return rows


def pair(root, rows, other, *, horizon_pair=False):
    later = frames(other)
    out = [
        '<!doctype html><meta charset="utf-8"><title>Paired flyovers</title>',
        "<style>body{background:#171b1c;color:#ddd;font:15px system-ui}"
        "img{width:49.8%}header{position:sticky;top:0;background:#171b1c;padding:10px}</style>",
        "<header>Left · reference　　　 Right · replay</header>",
    ]
    if horizon_pair:
        out.append("<p>Extended native reference and 6 km horizon preview. "
                   "Use the per-range scores in comparison.json for the join. "
                   "Whole-frame scores also include pixels beyond the reference range.</p>")
    missing = 0
    measurements = {}
    previous = prior = None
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
        if moved or a.get("roll", 0) != b.get("roll", 0) or any(
            a[field] != b[field] for field in ("seed", "direction", "fov")
        ) or (a["far"] != b["far"] and not horizon_pair):
            raise ValueError(f"Unmatched camera in slot {k}. Use --replay.")
        result, prior = compare_images(root / a["file"], other / b["file"],
                                       prior if adjacent(previous, a) else None)
        previous = a
        if horizon_pair:
            ranges = a.get("hits", {}).get("ranges")
            if (not ranges or ranges != f"{k:06d}.ranges.npz" or a["far"] <= 6000 or b["far"] != 6000
                    or (b.get("native") or {}).get("horizon", "none") == "none"):
                raise ValueError(f"Missing extended native range data or horizon preview in slot {k}")
            result["native_range_m"] = compare_ranges(root / a["file"], other / b["file"], root / ranges)
        elif "hits" in a and "hits" in b:
            result["identical_hits"] = a["hits"]["sha256"] == b["hits"]["sha256"]
        measurements[k] = result
        hits = (" · identical hits" if result["identical_hits"] else " · differing hits") if "identical_hits" in result else ""
        out.append(f"<p>{result['changed_pixels']:,} changed pixels · mean channel difference "
                   f"{result['mean_absolute_channel_error']:.3f} / 255{hits}</p>")
        for path, r in [(root, a), (other, b)]:
            url = quote(os.path.relpath(path / r["file"], other))
            out.append(f'<a href="{url}"><img loading="lazy" src="{url}"></a>')
    (other / "compare.html").write_text("\n".join(out))
    (other / "comparison.json").write_text(json.dumps(measurements, indent=2))
    identical = sum(v["changed_pixels"] == 0 for v in measurements.values())
    audited = [v["identical_hits"] for v in measurements.values() if "identical_hits" in v]
    print(f"{identical}/{len(measurements)} identical RGB images")
    if horizon_pair:
        for band in ("5850_6000", "6000_6150", "6150_6600", "6600_8000", "over_8000"):
            values = [row["native_range_m"][band] for row in measurements.values()
                      if band in row["native_range_m"]]
            pixels = sum(v["count"] for v in values)
            if pixels:
                error = sum(v["count"] * v["mean_absolute_channel_error"] for v in values)
                print(f"Native range {band} m · {pixels:,} hits · mean channel error {error / pixels:.3f} / 255")
    if audited:
        print(f"{sum(audited)}/{len(audited)} identical native first-hit buffers")
    if measurements and identical < len(measurements):
        metrics = list(measurements.values())
        def mean(key):
            return np.mean([r[key] for r in metrics if key in r])
        print(f"Mean channel error {mean('mean_absolute_channel_error'):.3f} / 255 · "
              f"edge contrast {mean('reference_edge_contrast'):.3f} → {mean('replay_edge_contrast'):.3f} · "
              f"edge error {mean('edge_residual'):.3f}")
        count = sum("temporal_residual" in r for r in metrics)
        if count:
            print(f"Change error across {count} adjacent poses {mean('temporal_residual'):.3f} / 255")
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
