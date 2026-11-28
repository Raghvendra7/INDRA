# Progress log (agents update this at every checkpoint)

## Summary
Level: 3 complete (17/20 conformance tests passing: all 17 `.ind` conformance tests).
Next: Level 4 (Type checker + JSON diagnostics `E0001`, `E0002`, `E0004`, `E0005`).

## Current level / pass count
- Level: 3
- Conformance: 17/20

## Next step
Level 4 plan:
1. Create `crates/ind-types` with `Diagnostic` JSON formatting, name resolution (`E0001`), type checking (`E0002`), match exhaustiveness (`E0004`), and `?` checking (`E0005`).
2. Wire `indra check --format=json <file>` in `crates/indra-cli`.
3. Verify all 20/20 tests pass and checkpoint.

## Log
- 2026-11-28: Reached Level 3 (17/20 passing): structs, enums, match, Option, Result + ?, List, index panic (exit 101).
- 2026-11-28: Reached Level 2 (10/20 passing) with `ind-syntax` lexer/Pratt parser and `ind-interp` tree-walker.
(append newest entries first)
