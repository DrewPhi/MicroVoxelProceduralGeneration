"""Render a flight reel through a saved survey. One native capture per movie frame."""
import argparse
import json
import math
import os
from pathlib import Path
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]


def shot(row, frames, speed, fps, side, orbit=0):
    """A forward flight with a gentle horizontal arc around the survey subject."""
    x, y, z = row["eye"]
    az, pitch = row["request"][4:6]
    theta = math.radians(az)
    u, v = math.sin(theta), math.cos(theta)
    for i in range(frames):
        t = i / (frames - 1) - .5
        path = speed * t * (frames - 1) / fps
        if orbit:
            # Keep the centre of interest on the original sightline. A
            # constant camera height keeps the pitch fixed through the arc.
            angle = theta - side * path / orbit
            yield [row["seed"], x + orbit * (u - math.sin(angle)),
                   z + orbit * (v - math.cos(angle)), 500,
                   math.degrees(angle) % 360, pitch, y]
            continue
        along = .78 * path
        across = .62 * path * side
        yaw = (az - side * t * 13) % 360
        yield [row["seed"], x + u * along + v * across, z + v * along - u * across,
               500, yaw, min(55, max(5, pitch + t * 4)), y - along * .08]


def climb(row, frames, rise, side):
    """Keep the original patch in view while backing away from a flower."""
    x, y, z = row["eye"]
    az, pitch = row["request"][4:6]
    for i in range(frames):
        t = i / (frames - 1)
        # Nearly constant relative change in projected size. Round off
        # both ends so the last few seconds hold the widest view.
        ease = t * t * (3 - 2 * t)
        height = math.expm1(math.log1p(rise) * ease)
        tilt = pitch + (52 - pitch) * ease
        yaw = az + side * 65 * ease
        radius = height / math.tan(math.radians(tilt))
        theta = math.radians(yaw)
        yield [row["seed"], x - radius * math.sin(theta), z - radius * math.cos(theta),
               500, yaw % 360, tilt, y + height]


def connected(rows, frames):
    """Fly between surveyed views in the same world, preserving each aim."""
    if len(rows) < 2 or len({r["seed"] for r in rows}) != 1:
        raise ValueError("Connect at least two cameras on one seed")
    keys = []
    for row in rows:
        yaw, pitch = row["request"][4:6]
        if keys:
            yaw = keys[-1][3] + (yaw - keys[-1][3] + 180) % 360 - 180
        keys.append([*row["eye"], yaw, pitch])

    def blend(a, b, c, d, t):
        # Catmull-Rom velocities give continuous speed at each key.
        m, n = (c - a) * .5, (d - b) * .5
        return b + t * (m + t * (3 * (c - b) - 2 * m - n + t * (2 * (b - c) + m + n)))

    for j in range(len(keys) - 1):
        b, c = keys[j:j+2]
        a = keys[j-1] if j else [2*u-v for u, v in zip(b, c)]
        d = keys[j+2] if j+2 < len(keys) else [2*v-u for u, v in zip(b, c)]
        for i in range(frames):
            t = i / frames if j + 2 < len(keys) else i / (frames - 1)
            x, y, z, yaw, pitch = (blend(*v, t) for v in zip(a, b, c, d))
            yield [rows[0]["seed"], x, z, 500, yaw % 360, min(55, max(5, pitch)), y]


def follow_ground(path, render, clearance, fps):
    """Build a smooth majorant of every sampled roof before recording."""
    # Plan in time, so a fast leg starts climbing further in advance.
    # The two passes form the least envelope with bounded vertical
    # speed. A convex average of translated envelopes would smooth
    # away a peak. Average neighbouring cones with their apex raised
    # by the most they could lose instead.
    heights = [render([*point[:-1], 0])["roof"] + clearance for point in path]
    speed = sum(math.hypot(b[1]-a[1], b[2]-a[2]) for a,b in zip(path,path[1:])) / (len(path)-1)
    climb = max(2 / fps, .34 * speed)
    for indices, step in [(range(1,len(path)), 1), (range(len(path)-2,-1,-1), -1)]:
        for i in indices:
            heights[i] = max(heights[i], heights[i-step]-climb)
    radius = max(1, round(.7*fps))
    weights = [(k, 1+math.cos(math.pi*k/(radius+1))) for k in range(-radius,radius+1)]
    for i, point in enumerate(path):
        candidates = [(heights[i+k]+abs(k)*climb, w) for k,w in weights if 0 <= i+k < len(path)]
        point[-1] = sum(h*w for h,w in candidates)/sum(w for h,w in candidates) + .0625


def frame_surface(path, args):
    """Keep both top corners below the lowest sea shell by the far clip."""
    half = math.radians(args.fov / 2)
    aspect = args.width / (args.width * 9 // 16)
    factor = math.hypot(1., aspect*math.sin(half))
    distance = args.far - 4
    def required(point):
        # At an upper corner, the downward unit component equals
        # sin(pitch-half)/factor. Require a point well inside the sea.
        height = point[-1] + 64
        sine = height / distance
        if args.curved:
            rho = 6371000 + point[-1]
            sine = (distance**2 + height*(2*rho-height))/(2*rho*distance)
        if factor*sine >= 1:
            raise ValueError("Surface out of range; increase --far")
        return math.degrees(half + math.asin(factor*sine))
    # A constant correction preserves the camera's angular velocity.
    correction = max(0., max(required(q)-q[5] for q in path))
    if max(q[5] for q in path)+correction > 55:
        raise ValueError("Increase --far or narrow --fov for a full ground frame")
    for q in path:
        q[5] += correction


def capture(folder, slots, args, video, tmp, log):
    settings = json.loads((folder / "run.json").read_text())
    if not settings.get("earth") or settings.get("spawn"):
        raise ValueError("Expected an unsaved non-spawn Earth survey")
    rows = {r["slot"]: r for r in map(json.loads, (folder / "frames.jsonl").read_text().splitlines())
            if r["status"] == "ok"}
    frames = round(args.duration * args.fps)
    frame = tmp / "shot.png"
    cmd = ["tools/play_highlands.sh", "high", "--eye", "0,900,0", "--target", "0,300,1000",
           "--width", str(args.width), "--height", str(args.width * 9 // 16),
           "--fov-y", str(args.fov), "--capture-far", str(args.far), "--capture", str(frame)]
    if settings.get("sun"):
        az, el = settings["sun"]
        cmd.extend(["--sun-azimuth", str(az), "--sun-elevation", str(el)])
    env = {k: v for k, v in os.environ.items() if not k.startswith("FRONTIER_")}
    env.update(FRONTIER_EARTH="1", FRONTIER_FLYOVER_PIPE="1", FRONTIER_HIGHLANDS_SAVE="off")
    if args.binary:
        env["FRONTIER_HIGHLANDS_BIN"] = str(args.binary.resolve())
    if args.curved:
        env["FRONTIER_CURVED_FLIGHT"] = "1"
    if args.far > 6000:
        env["FRONTIER_RANGE_CACHE_MIB"] = str(args.cache_mib)
    if args.clearance < 30:
        env["FRONTIER_FLYOVER_CLOSE"] = "1"
    with subprocess.Popen(cmd, cwd=ROOT, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          stderr=log, text=True) as game:
        try:
            for slot in slots[:1] if args.connect else slots:
                row = rows[abs(slot)]
                if args.climb:
                    path = list(climb(row, frames, args.climb, -1 if slot < 0 else 1))
                elif args.connect:
                    path = list(connected([rows[k] for k in slots], frames))
                else:
                    path = list(shot(row, frames, args.speed, args.fps, -1 if slot < 0 else 1, args.orbit))
                # Check both ends and intervening ground before writing any
                # frames. Use one constant lift for the entire camera path.
                def render(point):
                    print(json.dumps(point), file=game.stdin, flush=True)
                    for line in game.stdout:
                        if line.startswith("FLYOVER "):
                            r = json.loads(line[8:])
                            if r["seed"] != row["seed"] or r["far"] != args.far:
                                raise RuntimeError("Capture protocol mismatch")
                            return r
                        log.write(line)
                    raise RuntimeError("Renderer exited early")
                samples = 8 * (len(path) // frames)
                probes = [path[round(j * (len(path) - 1) / samples)] for j in range(samples + 1)]
                # The complete native rock slab is below 3,674 m. An
                # overhead path outside it doesn't need nine dry runs.
                if args.follow:
                    follow_ground(path, render, args.clearance, args.fps)
                    lift = 0
                elif min(point[-1] for point in path) >= 3674 + args.clearance:
                    lift = 0
                else:
                    lift = max(0, args.clearance - min(render(q)["clearance"] for q in probes))
                print(folder.name, slot, "seed", row["seed"], "lift", round(lift, 1), flush=True)
                for point in path:
                    point[-1] += lift
                if args.frame_surface:
                    frame_surface(path, args)
                for point in path:
                    result = render(point)
                    if not result["captured"]:
                        raise RuntimeError(f"Obstructed flight in slot {slot}")
                    if args.poses:
                        pose = [result[key] for key in ("seed", "eye", "direction", "fov", "far")]
                        args.poses.write(json.dumps(pose)+"\n")
                    video.write(frame.read_bytes())
                    frame.unlink()
        finally:
            game.stdin.close()
            game.wait(timeout=30)
        if game.returncode:
            raise RuntimeError(f"Renderer exited with {game.returncode}")


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("output", type=Path)
    p.add_argument("--binary", type=Path, help="Optional build for matched visual comparisons")
    p.add_argument("--poses", type=argparse.FileType("x"), help="Record actual camera poses as JSON lines")
    p.add_argument("--sequence", nargs=2, action="append", required=True,
                   metavar=("SURVEY", "SLOTS"), help="Comma-separated slot IDs. Negate to reverse arc.")
    p.add_argument("--duration", type=float, default=5, help="Seconds per shot or connected segment")
    p.add_argument("--connect", action="store_true", help="Follow each sequence as one continuous path")
    p.add_argument("--follow", action="store_true", help="Follow surveyed terrain at --clearance above ground")
    p.add_argument("--frame-surface", action="store_true",
                   help="Keep the ground and sea in range even at both upper corners")
    p.add_argument("--fov", type=float, default=60, help="Vertical field of view in degrees")
    p.add_argument("--far", type=int, default=6000, help="Native slant range in metres")
    p.add_argument("--cache-mib", type=int, default=1024, help="Resident flight page budget")
    p.add_argument("--curved", action="store_true", help="Use spherical traversal above 3674 m")
    p.add_argument("--fps", type=int, default=30)
    p.add_argument("--width", type=int, choices=[640,960,1280,1920], default=1280)
    p.add_argument("--crf", type=int, default=17, choices=range(0, 52), metavar="0..51",
                   help="H.264 compression. Higher values reduce file size.")
    p.add_argument("--clearance", type=float, default=65, metavar="METRES",
                   help="Minimum sampled ground clearance for each flight, including close habitat shots.")
    p.add_argument("--speed", type=float, default=72)
    p.add_argument("--climb", type=float, default=0, metavar="METRES",
                   help="Back out from a fixed patch, rising by this many metres.")
    p.add_argument("--orbit", type=float, default=0, metavar="METRES",
                   help="Circle a point this far ahead horizontally. Zero flies forward.")
    args = p.parse_args()
    if not 6000 <= args.far <= 800000 or (args.curved and args.far <= 6000):
        p.error("Use 6000 to 800000 metres, strictly above 6000 for curved flight")
    if not 128 <= args.cache_mib <= 8192:
        p.error("Use a flight page cache between 128 and 8192 MiB")
    if not all(math.isfinite(v) for v in (args.orbit, args.duration, args.speed)) or args.orbit < 0:
        p.error("Expected finite distances and times and a nonnegative orbit radius")
    if args.duration * args.fps < 2 or args.fps <= 0 or args.speed <= 0:
        p.error("Positive speed and at least two frames per shot required")
    if not 1 <= args.clearance <= 1200:
        p.error("Clearance must be between 1 and 1200 m")
    if not 1 <= args.fov < 179:
        p.error("Choose a field of view from 1 to less than 179 degrees")
    if args.follow and (args.curved or args.clearance < 16):
        p.error("Ground following requires a flat flight and 16 m clearance above terrain for crowns")
    if args.climb and (args.connect or args.follow or args.orbit or not 0 < args.climb <= 32000):
        p.error("Use a positive climb up to 32 km without an orbit, ground following or connected path")
    if args.connect and args.orbit:
        p.error("Choose a connected flight or an orbit")
    if args.output.exists():
        p.error("Choose a fresh output file")
    args.output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=args.output.parent) as temp, args.output.with_suffix(".log").open("w") as log:
        tmp = Path(temp)
        movie = tmp / "reel.mp4"
        cmd = ["ffmpeg", "-v", "error", "-f", "image2pipe", "-framerate", str(args.fps),
               "-vcodec", "png", "-i", "pipe:0", "-an", "-pix_fmt", "yuv420p", "-c:v", "libx264",
               "-threads", "3", "-preset", "veryfast", "-crf", str(args.crf), "-movflags", "+faststart", str(movie)]
        with subprocess.Popen(cmd, stdin=subprocess.PIPE) as encoder:
            for source, slots in args.sequence:
                capture(Path(source), list(map(int, slots.split(","))), args, encoder.stdin, tmp, log)
            encoder.stdin.close()
            if encoder.wait():
                raise RuntimeError("Video encoding failed")
        movie.rename(args.output)


if __name__ == "__main__":
    main()
