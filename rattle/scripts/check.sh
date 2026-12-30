#!/bin/bash
# check.sh: всё, что проверяется без компилятора Rattle, — то же, что задача `rust` в CI.
set -euo pipefail
export PYTHONDONTWRITEBYTECODE=1
cd "$(dirname "$0")/.."
scripts/check-rules.py
scripts/check-deps.py
scripts/test-check-rules.py
python3 scripts/acceptance.py --self-check
scripts/plain-rust.py --check ci_proved
cargo fmt --all -- --check
# Стиль не проверяется, см. Р13 в DECISIONS.md.
cargo clippy --workspace --all-targets --locked -- -D warnings \
  -A clippy::style -A clippy::complexity -A clippy::manual_unwrap_or_default
cargo test --workspace --release --locked
