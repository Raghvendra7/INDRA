# Small decisions made by agents (append only)

| Date | Question | Choice | Reason |
|---|---|---|---|
| 2026-11-28 | Memory model for Core 0 C11 backend | Reference counting | Simple, correct, predictable for structs, strings, and lists without borrowing |
| 2026-11-28 | Same-scope `let` shadowing | Allowed | Ergonomic like Rust; resolves spec open question |
| 2026-11-28 | M1 development path | Tree-walker first, then MIR + C11 | Fastest path to green conformance tests, then lower to MIR and C11 |
| 2026-11-28 | External crate policy | Minimal crates allowed with ADRs (after Level 4) | Follow COMMAND_SHEET: hand-roll JSON/CLI through Level 4, then ADR if needed |
