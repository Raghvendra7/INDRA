# Glossary (keep names consistent in code, docs and prompts)

| Term | Meaning |
|---|---|
| IND-RA | The language. CLI command is `indra`. Source files use `.ind` (placeholder extension). |
| Core 0 | The first buildable subset of the language (see `spec/01-core0.md`). |
| CST | Lossless concrete syntax tree produced by the parser (keeps whitespace and comments). |
| AST / HIR | Abstract syntax tree / typed, desugared high-level IR. |
| MIR | Mid-level IR. Platform independent. Interpreted by `ind-interp` and lowered by backends. |
| Conformance test | `.ind` program plus `.out` expected stdout. The executable spec. |
| Diagnostic | Compiler message with stable code, span, causes and optional fixes. Always available as JSON. |
| Tracer bullet | The thinnest end-to-end slice (source to running program) built first, then widened. |
| ADR | Architecture decision record in `decisions/`. |
| Backend | Code generator from MIR: `c11` first, later cranelift, llvm, wasm. |
