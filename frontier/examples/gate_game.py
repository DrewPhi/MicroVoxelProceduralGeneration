"""A tiny demolition puzzle driven by the native engine over JSON lines."""
import argparse
import json
from pathlib import Path
import subprocess
import sys


class Game:
    """A single project process. Commit on clean EOF and abort on errors."""

    def __init__(self, engine, project, checkpoint):
        args = [engine / "tools/project.sh", project, "--commands", "-"]
        if checkpoint:
            args.extend(["--checkpoint", checkpoint])
        self.process = subprocess.Popen(
            args, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            text=True, encoding="utf-8", bufsize=1,
        )
        self.version = 0

    def __enter__(self):
        return self

    def command(self, op, **fields):
        if op in ("transaction", "blast"):
            fields.setdefault("if_version", self.version)
        message = json.dumps({"op": op, **fields}, allow_nan=False)
        self.process.stdin.write(message + "\n")
        self.process.stdin.flush()
        line = self.process.stdout.readline()
        if not line:
            raise RuntimeError("Engine closed the stream before responding")
        response = json.loads(line)
        if not response["ok"]:
            raise RuntimeError(f"Command {response['line']} failed. {response['error']}")
        self.version = response["version"]
        return response["result"]

    def __exit__(self, exc_type, exc, traceback):
        if exc_type is not None and self.process.poll() is None:
            self.process.terminate()
        try:
            self.process.stdin.close()
        except BrokenPipeError:
            pass
        self.process.stdout.close()
        status = self.process.wait()
        if status and exc_type is None:
            raise RuntimeError(f"Engine exited with status {status}")


def play(game):
    # Find the gate rather than assuming the projectile hit it.
    hit = game.command("query", query={
        "op": "ray", "origin_m": [0, 0.5, -0.75],
        "direction": [0, 0, 1], "max_distance_m": 1.5,
    })
    if not hit or hit["part_id"] != "gate":
        raise RuntimeError("Aim did not intersect the gate in this project")
    x, y, z = hit["at"]
    # Find the smallest charge that clears a 3 by 3 aperture through both
    # layers. Undo the entire failed shot, including ejected rigid bodies.
    aperture = {
        "op": "bounds", "min": [x-1, y-1, z], "max": [x+2, y+2, z+2],
    }
    for radius in range(1, 5):
        shot = game.command("blast", at=hit["at"], radius=radius, impulse_ns=8)
        region = game.command("query", query=aperture)
        if region["materials"].get("air", 0) == region["cells"]:
            break
        game.command("undo")
    else:
        raise RuntimeError("No charge cleared the aperture")

    game.command("step", ticks=8)
    gate = game.command("query", query={"op": "part", "id": "gate"})
    return {
        "radius_cells": radius,
        "fragments_released": shot["released_count"],
        "remaining_gate_cells": gate["matching_cells"],
        "score": round(100 * gate["matching_cells"] / gate["authored_cells"], 2),
        "bodies_after_eight_ticks": game.command("describe")["bodies"],
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--engine", type=Path, default=Path(__file__).resolve().parents[1])
    parser.add_argument("--project", type=Path)
    parser.add_argument("--checkpoint", type=Path)
    args = parser.parse_args()
    project = args.project or args.engine / "examples/highlands.json"
    try:
        with Game(args.engine, project, args.checkpoint) as game:
            score = play(game)
    except (OSError, RuntimeError, ValueError, KeyError) as error:
        print(f"Gate game failed. {error}", file=sys.stderr)
        return 1
    print(json.dumps(score, sort_keys=True))
    return 0


if __name__ == "__main__":
    sys.exit(main())
