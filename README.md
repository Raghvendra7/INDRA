# IND-RA (`indra`)

A portable, statically typed systems and CLI language with a Rust-written compiler, MIR interpreter, and native C11 backend.
Status: **Core 0 (Levels 0–7) + M3/M4 complete** (`21/21` conformance & diagnostics, `17/17` native C11, `14` proposed feature tests passing in both `run` and `build` modes).

## CLI Commands
- `indra init <name>` — scaffold a new project (`indra.toml`, `src/main.ind`, `.gitignore`)
- `indra run <file.ind> [args...]` — lower to MIR and execute in the MIR interpreter
- `indra build <file.ind> -o <exe>` — compile to native binary via C11 (`clang -std=c11 -O1`) with refcounting & checked arithmetic
- `indra check [--format=json] <file.ind>` — type-check and emit JSON diagnostics (`E0001`, `E0002`, `E0004`, `E0005`)
- `indra test <file.ind>` — run `#[test]` functions with `assert(...)`
- `indra fmt [--check] <file.ind>` — canonical source formatter
- `indra doc <file.ind>` — generate Markdown docs from `///` and `//@` comments
- `indra lsp` — JSON-RPC Language Server Protocol server (diagnostics, formatting, go-to-definition)

## Crates
- `crates/ind-syntax` — lexer (with string interpolation & multi-line `"""..."""`), Pratt parser, AST, module loader (`import`), formatter
- `crates/ind-types` — type checker, generics, traits/impls, match exhaustiveness, JSON diagnostics
- `crates/ind-mir` — basic-block MIR lowering, monomorphization, `defer` & refcount insertion
- `crates/ind-interp` — reference MIR interpreter
- `crates/ind-cg-c` — C11 backend with refcounted `IndStr`/`IndList`, checked `i64` ops, and Stdlib v0 runtime
- `crates/indra-cli` — `indra` CLI and LSP server

## Quick Check
```bash
scripts/check.sh
python3 tools/conformance.py --bin target/debug/indra --mode build --suite conformance
```
