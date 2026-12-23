#!/usr/bin/env python3
"""Diagnostic only. Read two sets of images. Never call the generator or change a preset."""

import argparse
import csv
import hashlib
import json
from pathlib import Path

import numpy as np
from PIL import Image, ImageFilter, ImageOps


def features(path):
    with Image.open(path) as original:
        image = ImageOps.fit(
            ImageOps.exif_transpose(original).convert("RGB"),
            (160, 90),
            method=Image.Resampling.LANCZOS,
        )
    # Identical processing on both classes. The classifier sees no filenames or metadata.
    small = image.resize((8, 4), Image.Resampling.BOX)
    grey = (
        image.convert("L")
        .filter(ImageFilter.GaussianBlur(5))
        .resize((8, 4), Image.Resampling.BOX)
    )
    return (
        np.asarray(small).flatten() / 255.0,
        np.asarray(grey).flatten() / 255.0,
        image.tobytes(),
    )


def fit(x, y, test, weights, seed):
    """One four-unit hidden layer, full-batch training with fixed L2 and iteration budget."""
    mu = np.average(x, axis=0, weights=weights)
    scale = np.sqrt(np.average((x - mu) ** 2, axis=0, weights=weights)).clip(0.09)
    x, test = (x - mu) / scale, (test - mu) / scale
    x, test = x / np.sqrt(x.shape[1]), test / np.sqrt(x.shape[1])
    rng = np.random.default_rng(seed)
    w = rng.normal(0, 0.25, (x.shape[1], 4))
    b = np.zeros(4)
    v = rng.normal(0, 0.25, 4)
    c = 0.0
    for _ in range(140):
        h = np.tanh(x @ w + b)
        errors = (1 / (1 + np.exp(-(h @ v + c))) - y) * weights
        grad = errors[:, None] * v * (1 - h * h)
        w -= 0.4 * (x.T @ grad + 0.012 * w)
        b -= 0.4 * grad.sum(axis=0)
        v -= 0.4 * (h.T @ errors + 0.012 * v)
        c -= 0.4 * errors.sum()
    return np.tanh(test @ w + b) @ v + c


def score(x, groups, labels, folds):
    correct = np.zeros(len(x), dtype=bool)
    per_fold = []
    for f in np.unique(folds):
        train = folds != f
        y = labels[train]
        wt = np.zeros(len(y))
        for k in (0, 1):
            mask = y == k
            _, inv, sizes = np.unique(
                groups[train][mask], return_inverse=True, return_counts=True
            )
            wt[mask] = 0.5 / len(sizes) / sizes[inv]
        logits = fit(x[train], y, x[~train], wt, 41 + int(f))
        correct[~train] = (logits >= 0) == labels[~train]
        per_fold.append(balanced(correct[~train], groups[~train], labels[~train]))
    return dict(balanced_accuracy=balanced(correct, groups, labels), folds=per_fold)


def balanced(correct, groups, labels):
    # One vote per group, then equal weight to the two classes.
    return round(
        float(
            np.mean(
                [
                    np.mean(
                        [
                            correct[groups == g].mean()
                            for g in np.unique(groups[labels == k])
                        ]
                    )
                    for k in (0, 1)
                ]
            )
        ),
        4,
    )


def evaluate(survey, reference):
    with reference.open() as f:
        earth = []
        for row in csv.DictReader(f):
            path = reference.parent / row["file"]
            if row.get("sha256") and hashlib.sha256(path.read_bytes()).hexdigest() != row["sha256"]:
                raise ValueError(f"Reference changed: {path}")
            earth.append((row["group"], path))
    rows = [
        json.loads(line) for line in (survey / "frames.jsonl").read_text().splitlines()
    ]
    worlds = [(str(r["seed"]), survey / r["file"]) for r in rows if r["status"] == "ok"]
    if len(worlds) != json.loads((survey / "run.json").read_text())["requested"]:
        raise ValueError("Incomplete survey")
    rng = np.random.default_rng(68)
    n = min(5, len(set(g for g, _ in earth)), len(set(g for g, _ in worlds)))
    if n < 3:
        raise ValueError(
            "Need at least three independent locations and three game seeds"
        )
    colors, grey, groups, folds, labels = [], [], [], [], []
    seen = set()
    for k, items in enumerate([earth, worlds]):
        names = sorted(set(g for g, _ in items))
        if not all(names):
            raise ValueError("Missing location group")
        fold_of = {g: i % n for i, g in enumerate(rng.permutation(names))}
        for g, p in items:
            rgb, bw, raw = features(p)
            key = hashlib.sha256(raw).digest()
            if key in seen:
                raise ValueError(f"Duplicate input {p}")
            seen.add(key)
            colors.append(rgb)
            grey.append(bw)
            groups.append(f"{k}/{g}")
            labels.append(k)
            folds.append(fold_of[g])
    args = np.array(groups), np.array(labels), np.array(folds)
    return dict(
        earth=len(earth),
        game=len(worlds),
        independent_groups=len(set(groups)),
        rgb=score(np.array(colors), *args),
        blurred_gray=score(np.array(grey), *args),
        warning="Diagnostic, not a realism percentage. Inspect the pictures first.",
    )


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("survey", type=Path)
    p.add_argument("references", type=Path, help="CSV with file and group columns")
    a = p.parse_args()
    print(json.dumps(evaluate(a.survey, a.references), indent=2))
