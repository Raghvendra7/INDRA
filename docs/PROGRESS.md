# Progress log (agents update this at every checkpoint)

## Summary
All Core 0 (Levels 0-7) + M3 + M4 + M5 stdlib/DX milestones complete and merged into `main`!
- Conformance + diagnostics: 21/21 passing (`indra run` via MIR interpreter + `indra check --format=json` covering E0001, E0002, E0004, E0005).
- Native C11 backend (`--mode build`): 17/17 conformance + all 19 proposed tests (`18`–`36`) passing with refcounted `IndStr`/`IndList`/`IndMap`/`IndClosure` and checked `i64` arithmetic.
- Stdlib v0 (`spec/03-stdlib-v0.md` DRAFT) & M5 builtins: `args`, `read_stdin`, `read_file`, `write_file`, `env_var`, `json_get`, `parse_int`, `Map<K, V>` (`map_new`/`Map.new`, `set`, `get`, `contains`, `len`, `keys`), `List.fold`, `String.lines`, `String.contains`, `String.trim`, `String.split`, `String.starts_with`, `String.ends_with`, `String.replace` + `examples/log_filter.ind`.
- Tooling & DX: `indra fmt`, `indra test` (`#[test]` + `assert`), `indra init`, `indra add` (`indra.toml` `[dependencies]` path resolution), `indra doc` (`///` + `//@`), `indra lsp` (diagnostics, formatting, go-to-definition).
- Language features: `|>` pipe operator, `defer`, multi-file & package `import`, `Float` ops, generic `struct`/`enum`/`fn`, `impl` methods, named/default args, multi-line `"""..."""` strings, `trait` + `impl Trait for Type`, struct destructuring `let`, first-class closures with captures (`fn(T): R`, `|x: T| expr`, `|| expr`), and `List.map`/`List.filter`/`List.fold`.

## Current level / pass count
- Level: 7 + M3 + M4 + M5 + M6 (`indra.toml` dependencies + First-class closures)
- Conformance: 21/21 (run + diagnostics), 17/17 (native C11 build), 19/19 proposed tests (`18`–`36` in both run and build modes)

## Next step
M6+ next options: Cranelift/LLVM backend, remote/git registry dependencies in `indra.toml`, or async/concurrency primitives.

## Log
- 2026-11-30: Added first-class closures with captures (`fn(T): R` type syntax, `||` zero-arg lambdas, closure lifting, MIR `MakeClosure`/`CallClosure`, interpreter + refcounted `IndClosure` in C11, and closure-valued `List.map`/`filter`/`fold`; test 36).
- 2026-11-30: Added `indra.toml` `[dependencies]` path resolution (`import "pkg"`, `import "pkg/sub"`) and `indra add <name> <path>` CLI command.
- 2026-11-30: Added `Map<K, V>` (`map_new`/`Map.new`, `set`, `get`, `contains`, `len`, `keys`) across typechecker, MIR, interpreter, and refcounted C11 runtime (test 35).
- 2026-11-30: Added `parse_int`, `String.ends_with`, `String.replace` (test 34), `String.trim`/`split`/`starts_with` (test 33), `json_get`/`env_var` (test 32), and `List.fold` (test 31).
- 2026-11-29: Added `E0005` diagnostic test (21/21 conformance + diagnostics).
- 2026-11-29: Completed `indra lsp` (diagnostics, formatting, definition), automated proposed test suite, struct destructuring `let`, lambdas, and `List.map`/`List.filter` (tests 29–30).
- 2026-11-29: Completed named/default args, multi-line strings, `indra doc`, and `trait` + `impl Trait for Type` (tests 26–28).
- 2026-11-29: Completed M3 generics (`struct`/`enum`/`fn`) and `impl` methods (tests 23–25).
- 2026-11-29: Completed `ind-mir` + refcounted MIR-to-C11, `|>`, `assert()`, `indra test`, `defer`, `import`, `indra init`, `Float` ops.
- 2026-11-28: Reached Level 6 (`indra fmt` idempotent over all 17 conformance files + `ind-types` unit tests).
- 2026-11-28: Reached Level 5 (17/17 native `--mode build` passing): `ind-cg-c` C11 codegen + `indra build` via `clang -std=c11 -O1`.
- 2026-11-28: Reached Level 4 (20/20 passing): `ind-types` type checker, exhaustiveness check, JSON diagnostics (E0001, E0002, E0004, E0005), and `indra check --format=json`.
- 2026-11-28: Reached Level 3 (17/20 passing): structs, enums, match, Option, Result + ?, List, index panic (exit 101).
- 2026-11-28: Reached Level 2 (10/20 passing) with `ind-syntax` lexer/Pratt parser and `ind-interp` tree-walker.
(append newest entries first)
