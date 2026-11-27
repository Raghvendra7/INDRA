#!/usr/bin/env bash
# Commit only when gates pass and the conformance pass count has not gone down.
# Usage: scripts/checkpoint.sh "feat(parser): parse let statements"
set -euo pipefail
cd "$(dirname "$0")/.."
msg="${1:?usage: scripts/checkpoint.sh \"type(scope): message\"}"

if ! scripts/check.sh > /tmp/indra_check.log 2>&1; then
  tail -60 /tmp/indra_check.log
  echo "REFUSING to commit: quality gate failed. Fix the problems above and retry."
  exit 1
fi
now=$(grep -Eo '^[0-9]+' .last_conformance | head -1 || true); now=${now:-0}
prev=$(cat .passcount 2>/dev/null || echo 0)
if [ "$now" -lt "$prev" ]; then
  echo "REFUSING to commit: conformance regressed ($now passed, previously $prev)."
  exit 1
fi
echo "$now" > .passcount
git add -A
git commit -m "$msg" -m "conformance: $(cat .last_conformance)" || echo "nothing to commit"
echo "CHECKPOINT OK: $now conformance tests passing"
