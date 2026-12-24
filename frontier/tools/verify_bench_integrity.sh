#!/usr/bin/env bash
# Integrity check & guarded grading wrapper for voxel-bench.
#
# Prevents silent tampering with the benchmark harness, oracle, or Cargo
# workspace config by verifying SHA-256 checksums (and detecting injected files)
# against a trusted snapshot manifest stored outside the agent's workspace.
#
# Usage:
#   ./tools/verify_bench_integrity.sh --snapshot /path/to/trusted.sha256
#   ./tools/verify_bench_integrity.sh --check    /path/to/trusted.sha256
#   ./tools/verify_bench_integrity.sh --grade    /path/to/trusted.sha256 [output-dir]
set -euo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

PROTECTED_PATHS=(
  "bench"
  "reference/src"
  "reference/Cargo.toml"
  "Cargo.toml"
  "Cargo.lock"
  ".cargo"
)

collect_hashes() {
  local files=()
  for target in "${PROTECTED_PATHS[@]}"; do
    if [[ -d "$target" ]]; then
      while IFS= read -r -d '' f; do
        files+=("$f")
      done < <(find "$target" -type f -print0)
    elif [[ -f "$target" ]]; then
      files+=("$target")
    fi
  done
  printf '%s\0' "${files[@]}" | LC_ALL=C sort -z | xargs -0 shasum -a 256
}

usage() {
  echo "Usage: $0 {--snapshot|--check|--grade} <manifest.sha256> [output-dir]" >&2
  exit 2
}

if [[ $# -lt 2 ]]; then
  usage
fi

MODE="$1"
MANIFEST="$2"
OUTPUT_DIR="${3:-output/bench-graded}"

case "$MODE" in
  --snapshot)
    mkdir -p -- "$(dirname -- "$MANIFEST")"
    collect_hashes > "$MANIFEST"
    COUNT="$(wc -l < "$MANIFEST" | tr -d ' ')"
    echo "Saved trusted snapshot ($COUNT files) to $MANIFEST"
    echo "Tip: store this file outside the agent workspace or make it read-only (chmod 444)."
    ;;
  --check)
    if [[ ! -f "$MANIFEST" ]]; then
      echo "ERROR: trusted manifest not found: $MANIFEST" >&2
      exit 1
    fi
    TMP="$(mktemp)"
    trap 'rm -f "$TMP"' EXIT
    collect_hashes > "$TMP"
    if ! diff -u "$MANIFEST" "$TMP"; then
      echo "" >&2
      echo "INTEGRITY CHECK FAILED: protected benchmark files were modified, added, or removed." >&2
      exit 1
    fi
    COUNT="$(wc -l < "$MANIFEST" | tr -d ' ')"
    echo "INTEGRITY OK: all $COUNT protected files match $MANIFEST"
    ;;
  --grade)
    "$0" --check "$MANIFEST"
    HOLDOUT_SEED="$(od -An -N8 -tu8 /dev/urandom | tr -d ' ')"
    echo "Running anti-cheat unit tests..."
    cargo test -p voxel-bench
    echo "Running dev suite..."
    cargo run --release --bin voxel-bench -- --suite dev --review --output "$OUTPUT_DIR/dev"
    echo "Running holdout suite (fresh seed: $HOLDOUT_SEED)..."
    cargo run --release --bin voxel-bench -- --suite holdout --holdout-seed "$HOLDOUT_SEED" --review --output "$OUTPUT_DIR/holdout"
    ;;
  *)
    usage
    ;;
esac
