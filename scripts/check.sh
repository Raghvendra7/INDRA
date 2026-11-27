#!/usr/bin/env bash
# The quality gate. Exit 0 only if format, lint, build and Rust tests pass.
# Conformance results are recorded (not gated here) so progress can be incremental; checkpoint.sh blocks regressions.
set -u
cd "$(dirname "$0")/.."
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
fail=0
echo "==> fmt";      cargo fmt --check                       || fail=1
echo "==> clippy";   cargo clippy --all-targets -- -D warnings || fail=1
echo "==> build";    cargo build                              || fail=1
echo "==> test";     cargo test                               || fail=1
echo "==> conformance (run mode)"
out=$(python3 tools/conformance.py --bin target/debug/indra 2>&1)
echo "$out"
echo "$out" | tail -1 > .last_conformance
if [ $fail -ne 0 ]; then echo "CHECK FAILED"; exit 1; fi
echo "CHECK OK"
