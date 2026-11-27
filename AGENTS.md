# AGENTS.md: rules for AI agents working on IND-RA

## Project in one paragraph
IND-RA is a compiled, statically typed language (Rust/Java/JS-familiar syntax). Compiler is written in Rust.
First backend transpiles MIR to C11. A MIR interpreter is the reference for correctness. Current target: **Core 0**.

## Commands
- Build:        `cargo build`
- Rust tests:   `cargo test`
- Format/lint:  `cargo fmt --check && cargo clippy -- -D warnings`
- Conformance:  `python3 tools/conformance.py --bin target/debug/indra`  (add `--mode build` for native, `--filter NAME` for one test)
- Gate:         `scripts/check.sh`
- Commit:       `scripts/checkpoint.sh "type(scope): message"` (commits only if gates pass and conformance has not regressed)
- Autonomy:     see `.agents/rules/autonomy.md` and `docs/COMMAND_SHEET.md`
- Run a file:   `target/debug/indra run path/to/file.ind`

## Hard rules
1. **Existing files in `tests/conformance/`, `tests/diagnostics/` and `spec/` are frozen.** Never modify or delete them
   and never weaken a test to make it pass. You MAY add new files: new tests numbered after the highest existing one,
   and new spec files marked `DRAFT` (for example `spec/03-stdlib-v0.md`). Log disagreements in `docs/QUESTIONS.md`.
2. One task = one small change tied to one spec section. Keep diffs under ~400 lines where possible.
3. If the spec is ambiguous or contradicts a test, STOP and report it. Do not invent semantics.
4. No `unsafe` Rust without an explicit task and a `// SAFETY:` comment.
5. No new dependencies without an ADR in `decisions/`.
6. Errors in the compiler are values (`Result`), not panics. Panics only for internal invariant violations.
7. Diagnostics follow the JSON format in `spec/02-diagnostics.md`. Error codes are stable once assigned.
8. Use names from `GLOSSARY.md`.

## Definition of done
- `cargo test`, fmt, clippy and conformance all pass, with no newly skipped tests.
- New behavior has tests (proposed in `tests/proposed/` if conformance is frozen).
- Short summary: what changed, spec section, any ambiguities found.

## Style
Small functions, explicit types at module boundaries, no cleverness. Prefer clarity over micro-optimization until benchmarks say otherwise.
