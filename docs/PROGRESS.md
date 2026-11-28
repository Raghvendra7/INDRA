# Progress log (agents update this at every checkpoint)

## Summary
Level: 6 complete!
- Interpreter mode: 20/20 conformance + diagnostics tests passing.
- Native C11 mode (`--mode build`): 17/17 conformance tests passing.
- Formatter (`indra fmt`): idempotent across all 17 conformance files.
Next: Level 7 (DRAFT `spec/03-stdlib-v0.md`, args/stdin/file I/O, example CLI tool in `examples/`).

## Current level / pass count
- Level: 6
- Conformance: 20/20 (run + diagnostics), 17/17 (native C11 build)

## Next step
Level 7 plan:
1. Draft `spec/03-stdlib-v0.md` (`args`, `read_stdin`, `read_file`, `write_file`).
2. Implement stdlib v0 in `ind-interp`, `ind-types`, and `ind-cg-c`.
3. Build a real CLI tool in `examples/` with tests in `tests/proposed/` and checkpoint.

## Log
- 2026-11-28: Reached Level 6 (`indra fmt` idempotent over all 17 conformance files + `ind-types` unit tests).
- 2026-11-28: Reached Level 5 (17/17 native `--mode build` passing): `ind-cg-c` C11 codegen + `indra build` via `clang -std=c11 -O1`.
- 2026-11-28: Reached Level 4 (20/20 passing): `ind-types` type checker, exhaustiveness check, JSON diagnostics (E0001, E0002, E0004, E0005), and `indra check --format=json`.
- 2026-11-28: Reached Level 3 (17/20 passing): structs, enums, match, Option, Result + ?, List, index panic (exit 101).
- 2026-11-28: Reached Level 2 (10/20 passing) with `ind-syntax` lexer/Pratt parser and `ind-interp` tree-walker.
(append newest entries first)
