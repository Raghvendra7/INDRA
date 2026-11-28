# Progress log (agents update this at every checkpoint)

## Summary
Level: 2 complete (10/20 conformance tests passing: 01-09, 16).
Next: Level 3 (structs, enums, match, Option, Result + ?, List, index panic).

## Current level / pass count
- Level: 2
- Conformance: 10/20

## Next step
Level 3 plan:
1. Add `Struct`, `Enum`, `Variant`, `List` values to `ind-interp`.
2. Implement `match` pattern matching, `Option`/`Result` + `?` operator.
3. Implement `List<T>` (`len`, `push`, indexing with panic 101, `for..of` list).
4. Verify all 17 conformance tests pass and checkpoint.

## Log
- 2026-11-28: Reached Level 2 (10/20 passing) with `ind-syntax` lexer/Pratt parser and `ind-interp` tree-walker.
(append newest entries first)
