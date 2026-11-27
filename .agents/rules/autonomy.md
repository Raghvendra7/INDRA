# Autonomy protocol (the agent works unattended)

1. **Decide, do not ask.** If something is ambiguous, pick the simplest option consistent with `spec/01-core0.md`,
   record it in `docs/DECISIONS-LOG.md` (date, question, choice, reason), and continue. Add genuine spec questions to `docs/QUESTIONS.md`.
2. **Commit early and often** with `scripts/checkpoint.sh "type(scope): message"` after every green step. Never use `git commit` directly,
   never `git push --force`, never rewrite history, never commit on `main` (work on branch `sprint/core0`).
3. **Fix loop limits.** For one failing test: try up to 8 focused fixes. If still failing, log it in `docs/QUESTIONS.md`, skip it, and move to the next gate item.
4. **Never touch frozen tests or existing spec files.** If a test seems wrong, log it. Do not "fix" it.
5. **No new dependencies, no network downloads, no `sudo`, no files outside this workspace.**
6. **Update `docs/PROGRESS.md` at every checkpoint** (level, pass count, what is next, blockers) so any new session can resume.
7. **Stop** when the final level is reached, or after 3 consecutive cycles with no new passing tests, or if the toolchain is missing.
   When stopping, write a short summary at the top of `docs/PROGRESS.md`.
