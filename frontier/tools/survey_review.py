#!/usr/bin/env python3
"""Local review sheet and paired image viewer. No classifier or network access."""

import argparse
import html
import json
import math
import os
from pathlib import Path
import tempfile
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


def ascent_streak(reference, replay, previous, pose):
    """Excess directional contrast in percentage points. Positive suggests radial trails."""
    # Fixed orientation, unrolled, downward ascent only. Project world Y
    # using the vertical FOV. The focus need not be at the image centre.
    old, new = previous["eye"], pose["eye"]
    dx, dy, dz = pose["direction"]
    if (old[::2] != new[::2] or old[1] >= new[1] or dy >= 0
            or previous["direction"] != pose["direction"] or previous.get("roll") or pose.get("roll")
            or previous["fov"] != pose["fov"] or not 0 < pose["fov"] < 180):
        return None
    h, w = reference.shape
    focus = .5 - .5 * math.hypot(dx, dz) / (dy * math.tan(math.radians(pose["fov"]) / 2))
    if focus > .75 or min(h, w) < 48:
        return None
    x, y = w // 2, round(focus * h)
    gap = min(h, w) // 6
    half = gap // 4

    def bias(image):
        # Four narrow strips outside the low-motion centre, within
        # ~14 degrees of axial flow. Transpose so motion runs across columns.
        rows = image[y-half:y+half]
        cols = image[:, x-half:x+half].T
        along = across = 0
        for strip in (rows[:, :x-gap], rows[:, x+gap:], cols[:, :y-gap], cols[:, y+gap:]):
            base = strip[:-1, :-1]
            along += np.abs(strip[:-1, 1:] - base).sum()
            across += np.abs(strip[1:, :-1] - base).sum()
        if along + across:
            return float((across - along) / (across + along))

    a, b = bias(reference), bias(replay)
    if a is not None and b is not None:
        return 100 * (b - a)


def mean_square(values):
    # Signed luma and first differences can reach ±255 and ±510.
    # Each square is exact in float32, sum in float64 for a full frame.
    return float(np.square(values, dtype=np.float32).mean(dtype=np.float64))


def gradient_mse(residual):
    edges = 2 * residual.size - sum(residual.shape)
    return float(sum(np.square(np.diff(residual, axis=i), dtype=np.float32).sum(dtype=np.float64)
                     for i in (0, 1)) / max(1, edges))


def block_luma_mse(residual):
    """Squared error of 8×8 means, weighted by the number of actual pixels."""
    h, w = residual.shape
    y, x = np.arange(0, h, 8), np.arange(0, w, 8)
    rows = np.add.reduceat(residual, y, axis=0, dtype=np.int32)
    sums = np.add.reduceat(rows, x, axis=1, dtype=np.int32)
    area = np.minimum(h - y, 8)[:, None] * np.minimum(w - x, 8)
    return float(np.sum(np.square(sums, dtype=np.float64) / area) / residual.size)


def compare_images(before, after, prior=None, *, ascent=None, meadow_detail=False):
    with Image.open(before) as a, Image.open(after) as b:
        if a.size != b.size:
            raise ValueError("Mismatched capture dimensions")
        left_rgb, right_rgb = (np.asarray(im.convert("RGB"), dtype=np.int16) for im in (a, b))
        delta = np.abs(right_rgb - left_rgb)
        left, right = (np.asarray(im.convert("L"), dtype=np.int16) for im in (a, b))
    # Keep sharpness and temporal residuals next to colour error. A
    # blurred image can suppress noise while losing individual branches.
    # All values are display codes. None establishes perceptual quality.
    def variation(x):
        return float(sum(np.abs(np.diff(x, axis=i)).sum() for i in (0, 1))
                     / max(1, 2 * x.size - sum(x.shape)))

    residual = right - left
    report = dict(changed_pixels=int(np.any(delta, axis=2).sum()),
                  rgb_mse=mean_square(delta), luma_mse=mean_square(residual),
                  luma_bias=float(residual.mean()), block_luma_mse=block_luma_mse(residual),
                  gradient_mse=gradient_mse(residual),
                  mean_absolute_channel_error=float(delta.mean()),
                  max_channel_error=int(delta.max()),
                  reference_edge_contrast=variation(left), replay_edge_contrast=variation(right),
                  edge_residual=variation(residual),
                  luma_p95=int(np.percentile(np.abs(residual), 95)))
    if ascent is not None:
        score = ascent_streak(left, right, *ascent)
        if score is not None:
            report["ascent_streak_pp"] = score
    # A distant treeline may cover less than one percent of the screen.
    # Select both endpoints of strong reference edges independently of
    # the candidate. This also catches flower heads and foreground edges.
    mask = np.zeros(left.shape, dtype=bool)
    vertical = np.abs(np.diff(left, axis=0)) >= 48
    horizontal = np.abs(np.diff(left, axis=1)) >= 48
    mask[1:] |= vertical
    mask[:-1] |= vertical
    mask[:, 1:] |= horizontal
    mask[:, :-1] |= horizontal
    if mask.any():
        report["strong_edge_pixels"] = int(mask.sum())
        report["strong_edge_luma_error"] = float(np.abs(residual[mask]).mean())
    # A central crop keeps the meadow over the same ground during a
    # vertical climb and excludes most shore, tree and image boundaries.
    h, w = left.shape
    half = min(h, w) // 6

    # During a pure pitch sweep the centre travels at nearly constant
    # speed across this small square. Outer pixels move farther.
    radius = min(h, w) // 12
    if radius:
        core = np.s_[h//2-radius:h//2+radius, w//2-radius:w//2+radius]
        report["centre_detail"] = dict(rgb_mse=mean_square(delta[core]),
                                       gradient_mse=gradient_mse(residual[core]),
                                       reference_edge_contrast=variation(left[core]),
                                       replay_edge_contrast=variation(right[core]))

    def green(patch):
        return patch[:, :, 1] - .5 * (patch[:, :, 0] + patch[:, :, 2])

    centre = np.s_[h//2-half:h//2+half+1, w//2-half:w//2+half+1]
    ref, current = green(left_rgb[centre]), green(right_rgb[centre])
    report.update(green_bias=float((current - ref).mean()),
                  green_error=float(np.abs(current - ref).mean()))
    # The gallery's 2× view shows the right half of a centred 960 × 720
    # crop. Measure the original PNGs before video compression or scaling.
    detail = None
    if meadow_detail and (w, h) == (1280, 720):
        box = np.s_[180:540, 640:1120]
        a, b = green(left_rgb[box]), green(right_rgb[box])
        x, y = left[box].copy(), right[box].copy()
        detail = a, b, x, y
        # The second box covers sparse flowers below the tree at
        # x [1000,1120), y [440,536) in the original image. The region
        # stays independent of candidate colours and coverage flags.
        for label, crop in (("meadow_2x", np.s_[:, :]), ("meadow_sparse", np.s_[260:356, 360:480])):
            a, b, x, y = (image[crop] for image in detail)
            error = delta[box][crop]
            region = dict(mean_absolute_channel_error=float(error.mean()),
                          rgb_mse=mean_square(error), luma_mse=mean_square(y - x),
                          gradient_mse=gradient_mse(y - x),
                          reference_edge_contrast=variation(x), replay_edge_contrast=variation(y),
                          green_error=float(np.abs(b - a).mean()))
            if prior is not None and prior[3] is not None:
                old_a, old_b, old_x, old_y = (image[crop] for image in prior[3])
                da, db = a - old_a, b - old_b
                dx, dy = x - old_x, y - old_y
                region.update(green_ref=float(np.abs(da).mean()), green_current=float(np.abs(db).mean()),
                              green_change_mse=mean_square(db - da),
                              green_outliers=float((np.abs(db - da) > 32).mean()),
                              green_motion=float(np.abs(db - da).mean()),
                              luma_ref=float(np.abs(dx).mean()), luma_current=float(np.abs(dy).mean()),
                              temporal_mse=mean_square(dy - dx),
                              temporal_residual=float(np.abs(dy - dx).mean()))
            report[label] = region
    if prior is not None:
        prior, old_ref, old_current, _ = prior
        a, b = ref - old_ref, current - old_current
        report.update(green_motion=float(np.abs(b - a).mean()),
                      green_current=float(np.abs(b).mean()),
                      green_ref=float(np.abs(a).mean()),
                      green_flash=float(((b - a) > 32).mean()),
                      green_tile=float(np.abs((b - a).mean())))
        # Subtract the reference's change at each screen pixel. This is
        # an error in frame differences, with no estimated optical flow.
        change = residual - prior
        report["temporal_mse"] = mean_square(change)
        report["temporal_residual"] = float(np.abs(change).mean())
        # A single hillside can jump while the whole-frame mean barely
        # changes. Sum signed errors first so independent sparkle tends
        # to cancel. Zero pad partial edge tiles to the same area.
        h, w = change.shape
        padded = np.pad(change, ((0, -h % 16), (0, -w % 16)))
        tiles = padded.reshape(padded.shape[0] // 16, 16, -1, 16)
        report["peak_tile_change"] = float(np.abs(tiles.mean(axis=(1, 3))).max())
    return report, (residual, ref, current, detail)


def adjacent(a, b, distance=32):
    return (a is not None and b["slot"] == a["slot"] + 1
            and a["seed"] == b["seed"] and a["fov"] == b["fov"]
            and a["far"] == b["far"] and math.dist(a["eye"], b["eye"]) <= distance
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


def cached_pair(root, other):
    """Re-score saved visual captures without modifying either inventory."""
    from evaluate import OUT, reusable

    for folder in (root, other):
        record = json.loads((folder / "complete.json").read_text())
        if not reusable(folder, record["key"]):
            raise ValueError(f"Gallery changed since capture: {folder}")
        if "frames.jsonl" not in record["files"] or any(
                r["file"] not in record["files"] for r in frames(folder).values()):
            raise ValueError(f"Missing verified frames in {folder}")
    baseline = frames(root)
    if not baseline or baseline.keys() != frames(other).keys():
        raise ValueError("Cached galleries need the same complete frame sequence")
    output = Path(tempfile.mkdtemp(prefix="comparison-", dir=OUT))
    pair(root, baseline, other, output=output)
    return output


def print_errors(label, items):
    scores = []
    for metric, name in (("rgb_mse", "RGB"), ("luma_mse", "luma"), ("block_luma_mse", "8×8 luma"),
                         ("gradient_mse", "gradient"),
                         ("temporal_mse", "change"), ("fast_temporal_mse", "fast change"),
                         ("green_change_mse", "green change")):
        values = [item[metric] for item in items if metric in item]
        if values:
            suffix = f" ({len(values)} steps)" if "change" in name else ""
            scores.append(f"{name} {sum(values) / len(values):.3f}{suffix}")
    print(f"{label} · {len(items)} frames · MSE in display codes² · " + " · ".join(scores))


def pair(root, rows, other, *, horizon_pair=False, output=None):
    output = other if output is None else output
    later = frames(other)
    # Only the published continuous ascent has the labelled 78–137 window.
    meadow = (len(rows) == 216 and rows.get(0, {}).get("eye") == [11148, 55.65, 19126]
              and rows.get(215, {}).get("eye") == [11148, 110.85, 19126]
              and all(r["seed"] == 3744885251 for r in rows.values()))
    short_climb = (len(rows) == 128 and rows.get(0, {}).get("eye") == [11148, 82.800177, 19126]
                   and all(rows.get(i, {}).get("seed") == 3744885251 for i in range(32)))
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
        consecutive = adjacent(previous, a, 48)
        result, prior = compare_images(root / a["file"], other / b["file"],
                                       prior if consecutive else None,
                                       ascent=(previous, a) if consecutive else None,
                                       meadow_detail=meadow or (short_climb and k < 32))
        # Preserve the 32 m metric. Report larger supersonic steps separately.
        if "temporal_residual" in result and not adjacent(previous, a):
            result["fast_temporal_residual"] = result.pop("temporal_residual")
            result["fast_temporal_mse"] = result.pop("temporal_mse")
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
            url = quote(os.path.relpath(path / r["file"], output))
            out.append(f'<a href="{url}"><img loading="lazy" src="{url}"></a>')
    if meadow:
        detail = [measurements.get(k, {}).get("meadow_2x", {}) for k in range(78, 138)]
        if all("green_motion" in r for r in detail):
            def avg(key):
                return sum(r[key] for r in detail) / len(detail)
            label = (f"Meadow 2× detail · slots 78–137 · x [640,1120), y [180,540) · "
                     f"green change {avg('green_ref'):.3f} → {avg('green_current'):.3f}, "
                     f"change error {avg('green_motion'):.3f} · "
                     f"luma change {avg('luma_ref'):.3f} → {avg('luma_current'):.3f}, "
                     f"change error {avg('temporal_residual'):.3f} · "
                     f"RGB error {avg('mean_absolute_channel_error'):.3f} / 255")
            out.insert(3, f"<p>{label}</p>")
            print(label)
            print_errors("Meadow 2× detail", detail)
    if meadow or short_climb:
        window = range(78, 138) if meadow else range(32)
        sparse = [measurements.get(k, {}).get("meadow_sparse") for k in window]
        if all(sparse):
            print_errors("Sparse meadow", sparse)
    (output / "compare.html").write_text("\n".join(out))
    (output / "comparison.json").write_text(json.dumps(measurements, indent=2))
    identical = sum(v["changed_pixels"] == 0 for v in measurements.values())
    audited = [v["identical_hits"] for v in measurements.values() if "identical_hits" in v]
    print(f"{identical}/{len(measurements)} identical RGB images")
    if measurements:
        print_errors("All", list(measurements.values()))
        groups = {}
        for k, score in measurements.items():
            groups.setdefault(rows[k]["seed"], []).append(score)
        if len(groups) > 1:
            for seed, items in groups.items():
                if len(items) > 1:
                    print_errors(f"Seed {seed}", items)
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
        if any("strong_edge_pixels" in r for r in metrics):
            print(f"Strong edge luma error {mean('strong_edge_luma_error'):.3f} / 255")
        climbs = sum("ascent_streak_pp" in r for r in metrics)
        if climbs:
            print(f"Excess axial streak bias across {climbs} ascending steps {mean('ascent_streak_pp'):+.3f} pp")
        count = sum("temporal_residual" in r for r in metrics)
        if count:
            print(f"Change error across {count} adjacent poses {mean('temporal_residual'):.3f} / 255")
        fast = sum("fast_temporal_residual" in r for r in metrics)
        if fast:
            print(f"Change error across {fast} steps (32, 48] m {mean('fast_temporal_residual'):.3f} / 255")
    print(f"{len(rows) - missing} matched, {missing} missing · {output}/compare.html")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("survey", type=Path)
    parser.add_argument("comparison", type=Path, nargs="?")
    args = parser.parse_args()
    baseline = frames(args.survey)
    sheet(args.survey, baseline)
    if args.comparison:
        pair(args.survey, baseline, args.comparison)
