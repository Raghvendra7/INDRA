#!/usr/bin/env bash
# One-time macOS setup for IND-RA. Run it yourself (not the agent). Safe to re-run.
set -euo pipefail
cd "$(dirname "$0")/.."
echo "IND-RA Mac setup"

xcode-select -p >/dev/null 2>&1 || { echo "Install Xcode Command Line Tools first: xcode-select --install   (then re-run)"; exit 1; }

if ! command -v cargo >/dev/null 2>&1; then
  echo "Installing Rust with the official rustup installer..."
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
fi
# shellcheck disable=SC1091
[ -f "$HOME/.cargo/env" ] && source "$HOME/.cargo/env"
rustup component add rustfmt clippy

command -v python3 >/dev/null 2>&1 || { echo "python3 not found (install from python.org or brew install python)"; exit 1; }
echo "clang: $(clang --version | head -1)"
command -v zig >/dev/null 2>&1 || echo "Optional later (cross-compiling): brew install zig"

if [ ! -d .git ]; then git init -b main; fi
git config user.name  >/dev/null 2>&1 || echo "WARNING: set git identity: git config --global user.name 'You'; git config --global user.email you@example.com"
git add -A
git commit -m "chore: initial IND-RA starter kit" >/dev/null 2>&1 || true
git checkout -B sprint/core0

scripts/check.sh || true
echo
echo "Setup done. Open this folder in Antigravity, then run the /sprint workflow (see docs/COMMAND_SHEET.md)."
