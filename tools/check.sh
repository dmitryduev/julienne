#!/bin/sh
# What CI runs, in one go. Stops at the first failure.
set -e
cd "$(dirname "$0")/.."
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --release "$@"
