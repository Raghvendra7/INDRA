---
description: Autonomous build loop for IND-RA Core 0 (resume-safe)
---
# /sprint

Goal: climb the level ladder in `docs/COMMAND_SHEET.md` section 5 as far as possible, committing after each green step.

1. Read `AGENTS.md`, `.agents/rules/autonomy.md`, `spec/01-core0.md`, `docs/COMMAND_SHEET.md`, `docs/PROGRESS.md`.
2. Run `cargo --version`. If missing, stop and tell the human to run `scripts/setup-mac.sh`.
3. Run `scripts/check.sh`. If the build is red, fix it first (smallest change), then `scripts/checkpoint.sh "fix: ..."`.
4. Determine the current level from `docs/PROGRESS.md` and the conformance result. Pick the NEXT unmet gate item only.
5. Write a 5-line plan in `docs/PROGRESS.md`. Implement the smallest slice that moves one failing test to passing.
6. Run `python3 tools/conformance.py --bin target/debug/indra --filter <test>`. Iterate (max 8 attempts per test, see autonomy rules).
7. Run `scripts/checkpoint.sh "feat(<scope>): <what>"`. If refused, read the output, fix, retry.
8. Update `docs/PROGRESS.md`. Go back to step 4.
9. Every 5 checkpoints: do one cleanup pass (remove dead code, add unit tests for new functions, keep clippy clean) and checkpoint it.
10. At the end: write the summary at the top of `docs/PROGRESS.md` and stop.
