#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
shopt -s nullglob dotglob
workflows=(.github/workflows/*.yml .github/workflows/*.yaml)
if (( ${#workflows[@]} )); then
  echo "Hosted workflows are forbidden" >&2
  exit 1
fi
if git ls-files | grep -E '(^|/)(\.status|\.prompt\.txt|\.runner\.sh|\.run\.log|\.events\.jsonl|\.last\.md|[^/]*\.DONE|[^/]*\.(log|dta)$|target/|__pycache__/|\.github/workflows/.*\.ya?ml$)'; then
  echo "Unexpected tracked files" >&2
  exit 1
fi
export RUSTFLAGS="-C target-cpu=native"
cargo fmt --check
cargo clippy --release --locked --all-targets -- -D warnings
cargo test --release --locked
cargo build --release --locked
export OPENBLAS_NUM_THREADS=1 VECLIB_MAXIMUM_THREADS=1 MKL_NUM_THREADS=1 OMP_NUM_THREADS=1
unset PYTHONOPTIMIZE
uv run --no-project --python 3.12 --with exactextract==0.3.0 --with numpy==2.6.0 --with scipy==1.18.1 \
  --with rasterio==1.5.2 --with shapely==2.2.0 --with pyarrow==27.0.0 \
  python benchmarks/check.py "$@"
