#!/usr/bin/env python3
"""Capture the native game view. Historical comparisons require an explicit scene."""
import argparse
import json
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, default=ROOT / 'output/primary-check')
    parser.add_argument('--skip-build', action='store_true')
    parser.add_argument('--dry-run', action='store_true')
    parser.add_argument('--scene', choices=['native', 'hybrid', 'adaptive'], default='native')
    parser.add_argument('--pixel-error', type=float, default=1.0)
    parser.add_argument('--reference', type=Path,
                        help='Reuse a completed exact reference; camera/source parity is checked')
    args = parser.parse_args()
    if args.scene == 'native':
        if args.reference:
            parser.error('The historical offline reference has different terrain. Use a native capture.')
        capture = args.output.resolve() / 'grove.png'
        commands = []
        if not args.skip_build:
            commands.append(['cargo', 'build', '--release', '--locked', '--bin', 'frontier'])
        commands.append([
            str(ROOT / 'target/release/frontier'), '--preset', 'eroded', '--module-flora',
            '--seed', '6401777571733596131', '--eye', '335,31,439', '--target', '318,34,407.3',
            '--width', '1280', '--height', '720', '--capture-far', '6000', '--msaa', '1',
            '--naadf', 'off', '--weather', 'off', '--walk', 'off', '--voxel-filter', 'off',
            '--native-shading-filter', 'off', '--render-scale', '1', '--capture', str(capture)])
        for command in commands:
            print('+', ' '.join(command), flush=True)
            if not args.dry_run:
                capture.parent.mkdir(parents=True, exist_ok=True)
                subprocess.run(command, cwd=ROOT, check=True)
        if args.dry_run:
            return
        metadata = json.loads(capture.with_suffix('.capture.json').read_text())
        expected = dict(width=1280, height=720, far=6000, native_voxel_m=0.0625,
                        render_scale=1, samples=1, terrain_recipe='Eroded',
                        renderer='native-lattice', voxel_filter=False, native_shading_filter=False)
        for key, value in expected.items():
            if metadata.get(key) != value:
                sys.exit(f'Capture mismatch for {key}: {metadata.get(key)!r}, expected {value!r}')
        if not metadata.get('native_lattice', {}).get('publications'):
            sys.exit('No native lattice window was published')
        print(capture)
        return
    baseline = json.loads((ROOT / 'reference/gallery/player-spiky.json').read_text())
    ref, gpu = baseline['reference'], baseline['gpu']
    out = args.output.resolve()
    vector = lambda values: ','.join(map(str, values))
    camera = ['--eye', vector(ref['eye']), '--target', vector(ref['target']),
              '--fov-y', str(ref['fov_y_degrees']), '--width', str(ref['width']),
              '--height', str(ref['height']), '--seed', str(ref['seed'])]
    commands = []
    if not args.skip_build:
        commands.append(['cargo', 'build', '--release', '--locked', '--workspace'])
    reference_dir = args.reference.resolve() if args.reference else out / 'reference256'
    commands.append(
        [str(ROOT / 'target/release/frontier'), '--scene', args.scene,
         '--pixel-error', str(args.pixel_error),
         '--terrain-recipe', 'legacy', '--view-levels', str(gpu['view_levels']),
         '--voxel-filter', 'on', '--msaa', '1', '--capture-linear',
         '--capture-far', str(ref['far']), '--capture', str(out / 'realtime.png')] + camera)
    if not args.reference:
        commands.append(
        [str(ROOT / 'target/release/landscape'), '--terrain-recipe', 'legacy',
         '--center', '0,0', '--extent', '1024', '--near', str(ref['near']),
         '--far', str(ref['far']), '--spp', str(ref['spp']), '--sample-seed', str(ref['sample_seed']),
         '--threads', '8', '--cache', str(out / 'native-columns.bin'),
         '--output', str(reference_dir)] + camera)
    commands.append(
        [sys.executable, str(ROOT / 'tools/landscape_pair.py'), str(reference_dir),
         str(out / 'realtime.png'), '--output', str(out / 'side-by-side.png')])
    if not args.dry_run:
        out.mkdir(parents=True, exist_ok=True)
    for command in commands:
        print('+', ' '.join(command), flush=True)
        if not args.dry_run:
            subprocess.run(command, cwd=ROOT, check=True)


if __name__ == '__main__':
    main()
