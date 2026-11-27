# IND-RA project rules (always on)

- Read `AGENTS.md`, `GLOSSARY.md`, `spec/01-core0.md` and `docs/COMMAND_SHEET.md` before writing code.
- The compiler is written in Rust with NO external crates until Level 4 (hand-write the lexer, parser and JSON output).
- The only quality gates are `scripts/check.sh` and `python3 tools/conformance.py`. Never claim success without running them.
- Existing tests and spec files are frozen. Add new ones, never edit old ones.
- Use names from `GLOSSARY.md`. Keep diffs small. Prefer simple code over clever code.
