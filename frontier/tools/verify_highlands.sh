#!/usr/bin/env bash
# Serial native Highlands checks. Run verify_65.sh separately for legacy fixtures.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
export FRONTIER_PHYSICS_64=1 RUST_TEST_THREADS=1
unset FRONTIER_WORLD_SAVE FRONTIER_PROJECT FRONTIER_HIGHLANDS FRONTIER_LASER_TRIAL
unset FRONTIER_HIGHLANDS_GROVE FRONTIER_GROVE_TRIAL FRONTIER_HIGHLANDS_BIN
mkdir -p output/engine
[[ /proc/self/fd/9 -ef output/engine/serial.lock ]] || exec 9>output/engine/serial.lock
flock 9
dir=$(mktemp -d output/engine/highlands.XXXXXXXX)
echo "Reports in $dir"
if [[ ${1:-} != --built ]]; then
    cargo test --release --locked -p frontier-world --lib -- highlands only_source_contract --test-threads=1
    cargo test --release --locked -p frontier-habitat --lib -- --test-threads=1
    cargo test --release --locked -p frontier-runtime --lib highlands_project -- --test-threads=1
    cargo test -j 1 --release --locked --config profile.release.package.frontier-renderer.opt-level=0 -p frontier-renderer --lib -- highlands rigid_rotation --test-threads=1
    cargo build --release --locked -p frontier-tools --bin frontier
fi
project() {
    tools/project.sh examples/highlands.json --headless "$1" --query examples/highlands-queries.json "${@:2}"
}
project 180 --checkpoint "$dir/gate.bin" >"$dir/before.json"
project 0 --restore "$dir/gate.bin" >"$dir/resume.json"
cmp "$dir/before.json" "$dir/resume.json"
project 1 --restore "$dir/gate.bin" >"$dir/after.json"
tools/project.sh examples/highlands.json --capture "$dir/gate.png"
trial() {
    local name="$1"; shift
    tools/play_highlands.sh "$@" --uncapped --warmup 16 --frames 105 --capture-on-exit "$dir/$name.png" --report "$dir/$name.json"
}
export FRONTIER_HIGHLANDS_SAVE=off
trial flight random --seed 230714 --route fly --route-clock frame --route-speed 52 --route-step 0.0166666667 --benchmark-input-lock
trial walk meadow --route walk-turn-return --route-speed 3 --route-clock frame --route-step 0.025 --benchmark-input-lock
trial forest forest --route walk-turn-return --route-speed 1 --route-clock frame --route-step 0.025 --benchmark-input-lock
trial high high --route fly --route-clock frame --route-speed 65 --route-step 0.0166666667 --benchmark-input-lock
trial shore shore --weather rain --weather-wind 8,16
trial strip runway scout
export FRONTIER_HIGHLANDS_SAVE="$dir/falls.bin"
trial falls waterfall
trial loaded waterfall
export FRONTIER_HIGHLANDS_SAVE="$dir/shared.bin"
trial launch shared
trial resumed shared
export FRONTIER_HIGHLANDS_SAVE="$dir/cut.bin"
aim=(meadow --walk off --target 3325.25,199.25,-5903.8)
FRONTIER_LASER_TRIAL="$dir/cut.bin" tools/play_highlands.sh "${aim[@]}" --uncapped --warmup 20 --seconds 6 --capture-on-exit "$dir/cut.png" --report "$dir/cut.json" 2>&1 | tee "$dir/cut.log"
grep -Eq '^quarry_fire cells=[1-9]' "$dir/cut.log"
trial restored "${aim[@]}"
python3 - "$dir" <<'PY'
import json, pathlib, sys
root = pathlib.Path(sys.argv[1])
before = json.loads((root/"resume.json").read_text())["queries"]
after = json.loads((root/"after.json").read_text())["queries"]
assert before[1]["result"]["material"] == "wood" and before[4]["result"]["kg"] > 0
assert after[1]["result"]["material"] == "air" and after[4]["result"] is None
for name in "flight walk forest high shore strip falls loaded launch resumed cut restored".split():
    data = json.loads((root / (name + ".json")).read_text())
    assert not data["benchmark_failed"] and not data["benchmark_interrupted"], name
    frames = data["frames"]
    assert frames["accepted_frames"] > 0 and data["projection"]["far_m"] == 6000, name
    if name in ("falls", "loaded"):
        assert data["highlands_spring"]["airborne_cells"] > 0
    observations = data["frame_observations"]["frames"]
    measured = observations[-frames["sample_count"]:]
    worst = max(f["frame_ms"] for f in measured)
    print(name, "median, p95 and max ms after warmup", round(frames["p50_ms"], 2), round(frames["p95_ms"], 2), round(worst, 2))
cut, restored = (root / (name + ".linear_rgb.f32") for name in ("cut", "restored"))
assert cut.stat().st_size > 0 and cut.read_bytes() == restored.read_bytes(), "quarry image changed after reload"
PY
