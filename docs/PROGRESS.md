# Progress log (agents update this at every checkpoint)

## Summary
Level: 7 complete (all levels 0-7 reached!).
- Interpreter + JSON diagnostics: 20/20 passing.
- Native C11 mode (`--mode build`): 17/17 passing.
- Formatter (`indra fmt`): idempotent across all 17 conformance files.
- Stdlib v0 (`spec/03-stdlib-v0.md` DRAFT): `args`, `read_stdin`, `read_file`, `write_file`, `String.lines`, `String.contains` + `examples/log_filter.ind` + `tests/proposed/18_stdlib_io.ind`.

## Current level / pass count
- Level: 7 (Final)
- Conformance: 20/20 (run + diagnostics), 17/17 (native C11 build)

## Next step
Human review of:
- `spec/03-stdlib-v0.md` (DRAFT) and `tests/proposed/18_stdlib_io.ind`
- `docs/DECISIONS-LOG.md` and `decisions/` ADRs
- Merge `sprint/core0` into `main` when ready.

## Log
- 2026-11-28: Reached Level 7: drafted `spec/03-stdlib-v0.md`, implemented stdlib v0 in `ind-types`/`ind-interp`, added `examples/log_filter.ind` and `tests/proposed/18_stdlib_io.ind`.
- 2026-11-28: Reached Level 6 (`indra fmt` idempotent over all 17 conformance files + `ind-types` unit tests).
- 2026-11-28: Reached Level 5 (17/17 native `--mode build` passing): `ind-cg-c` C11 codegen + `indra build` via `clang -std=c11 -O1`.
- 2026-11-28: Reached Level 4 (20/20 passing): `ind-types` type checker, exhaustiveness check, JSON diagnostics (E0001, E0002, E0004, E0005), and `indra check --format=json`.
- 2026-11-28: Reached Level 3 (17/20 passing): structs, enums, match, Option, Result + ?, List, index panic (exit 101).
- 2026-11-28: Reached Level 2 (10/20 passing) with `ind-syntax` lexer/Pratt parser and `ind-interp` tree-walker.
(append newest entries first)
