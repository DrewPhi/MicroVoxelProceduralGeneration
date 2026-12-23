#!/usr/bin/env bash
# Validate the installed runtime from a different working directory. Pass
# --gpu to exercise both authored rendering and live checkpoint adoption.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
archive=$(realpath -e -- "${1:?expected package archive}")
exec 9>output/engine/serial.lock
flock 9
work=$(mktemp -d)
echo "Package verification in $work"
cd "$work"
tar -xzf "$archive"
(cd frontier-6.6 && sha256sum --quiet -c SHA256SUMS)
engine=$work/frontier-6.6
mkdir 'my game'
cp "$engine"/examples/* 'my game/'
cd 'my game'
play=$engine/tools/project.sh
for name in destruction mechanical highlands house; do
    ticks=150
    split=121
    if [[ $name == highlands ]]; then ticks=181; split=180; fi
    # Two releases followed by a fracture retire an ID before the save.
    # Restoring must preserve later IDs as well as poses and rigid state.
    if [[ $name == house ]]; then ticks=400; split=365; fi
    args=()
    if [[ -e $name-queries.json ]]; then args=(--query "$name-queries.json"); fi
    "$play" "$name.json" --headless "$ticks" "${args[@]}" >"$name.final"
    "$play" "$name.json" --headless "$split" --checkpoint "$name.bin" >"$name.split"
    "$play" "$name.json" --headless "$((ticks-split))" --restore "$name.bin" "${args[@]}" >"$name.restored"
    python3 - "$name" <<'PY'
import json, sys
def snapshot(suffix):
    with open(sys.argv[1] + suffix) as f:
        state = json.load(f)
    # Cache invalidation counters are local to a World lineage. A reload
    # may restore many edits in a single revision. All query results,
    # tick numbers, actual poses and the full solver digest must agree.
    for q in state.get('queries', []):
        del q['revision']
    return state
a, b = snapshot('.final'), snapshot('.restored')
if a != b:
    raise SystemExit(f"{sys.argv[1]} replay mismatch in {[k for k in a.keys()|b.keys() if a.get(k)!=b.get(k)]}")
PY
done
"$play" highlands.json --commands highlands-edit.jsonl --checkpoint edit.bin >commands.out
"$play" mechanical.json --commands lift-controls.jsonl --checkpoint wind.bin >controls.out
"$play" mechanical.json --headless 1 --restore wind.bin >wind.out
python3 gate_game.py --engine "$engine" --project highlands.json --checkpoint puzzle.bin
python3 - <<'PY'
import json
from pathlib import Path

def load(name):
    return json.loads(Path(name + '.final').read_text())

d = load('destruction')
assert d['bodies'] > 1
assert [q['result']['material'] for q in d['queries'][1:5]] == ['air','stone','air','air']
m = load('mechanical')['mechanisms']
a,b = m['tanks']
assert not m['stopped'] and b['water_m3'] > 0.20
assert abs(a['water_m3'] + b['water_m3'] - 1.95) < 1e-10
x,y = (s['speed_rad_s'] for s in m['shafts'])
assert x != 0 and abs(y + 1.5*x) < 1e-9
assert load('highlands')['queries'][1]['result']['material'] == 'air'
print('Checkpoint continuation matched in all four projects.')
print('Released bodies', d['bodies'], 'lift water in cubic meters', b['water_m3'])
PY
if [[ ${2:-} == --gpu ]]; then
    for name in destruction mechanical highlands; do
        "$play" "$name.json" --restore "$name.bin" --warmup 6 --frames 48 --uncapped \
            --capture-on-exit "$work/$name.png" --report "$work/$name.json"
    done
    python3 - "$work" <<'REPORT'
import json, pathlib, sys
root = pathlib.Path(sys.argv[1])
for name in ('destruction', 'mechanical', 'highlands'):
    report = json.loads((root / (name + '.json')).read_text())
    assert not report['benchmark_failed'] and not report['benchmark_interrupted']
    assert report['frames']['accepted_frames'] > 0
    assert report['projection']['far_m'] == 6000
    assert report['source']['native_voxel_m'] == 0.0625
    assert not report['voxel_filter'] and not report['native_shading_filter']
    assert report['renderer_backend'] == ('volumetric-highlands' if name == 'highlands' else 'volumetric-authored')
    assert not report['representation']['surface_only']
    assert report['representation']['triangles'] == 0
    assert (root / (name + '.png')).stat().st_size > 0
REPORT
    "$play" highlands.json --restore puzzle.bin --warmup 4 --frames 8 --capture-on-exit "$work/puzzle.png"
fi
echo "Package checks passed"
