# Progress log (agents update this at every checkpoint)

## Summary
Level: 4 complete (20/20 conformance + diagnostic tests passing!).
Next: Level 5 (C11 backend `crates/ind-cg-c`, `indra build`, differential testing with `--mode build`).

## Current level / pass count
- Level: 4
- Conformance: 20/20

## Next step
Level 5 plan:
1. Create `crates/ind-cg-c` to emit C11 + tiny runtime (with refcounting / checked i64 arithmetic / panic 101).
2. Wire `indra build <file> -o <out>` invoking `clang -std=c11`.
3. Verify all 17 conformance tests pass with `--mode build` and checkpoint.

## Log
- 2026-11-28: Reached Level 4 (20/20 passing): `ind-types` type checker, exhaustiveness check, JSON diagnostics (E0001, E0002, E0004, E0005), and `indra check --format=json`.
- 2026-11-28: Reached Level 3 (17/20 passing): structs, enums, match, Option, Result + ?, List, index panic (exit 101).
- 2026-11-28: Reached Level 2 (10/20 passing) with `ind-syntax` lexer/Pratt parser and `ind-interp` tree-walker.
(append newest entries first)
