# Progress log (agents update this at every checkpoint)

## Summary
Level: 5 complete!
- Interpreter mode: 20/20 conformance + diagnostics tests passing.
- Native C11 mode (`--mode build`): 17/17 conformance tests passing.
Next: Level 6 (`indra fmt` idempotent formatter).

## Current level / pass count
- Level: 5
- Conformance: 20/20 (run + diagnostics), 17/17 (native C11 build)

## Next step
Level 6 plan:
1. Implement `indra fmt` in `ind-syntax` + `indra-cli`.
2. Add idempotence unit test over `tests/conformance/*.ind`.
3. Checkpoint Level 6.

## Log
- 2026-11-28: Reached Level 5 (17/17 native `--mode build` passing): `ind-cg-c` C11 codegen + `indra build` via `clang -std=c11 -O1`.
- 2026-11-28: Reached Level 4 (20/20 passing): `ind-types` type checker, exhaustiveness check, JSON diagnostics (E0001, E0002, E0004, E0005), and `indra check --format=json`.
- 2026-11-28: Reached Level 3 (17/20 passing): structs, enums, match, Option, Result + ?, List, index panic (exit 101).
- 2026-11-28: Reached Level 2 (10/20 passing) with `ind-syntax` lexer/Pratt parser and `ind-interp` tree-walker.
(append newest entries first)
