---
description: Level 5: add the C backend and native differential testing
---
# /native-backend

Prerequisite: Levels 1 to 4 complete (see `docs/COMMAND_SHEET.md`).
1. Add crate `ind-cg-c` that turns the typed program into one C11 file (runtime helpers for panic, print, list, string).
2. Add `indra build <file.ind> -o <exe>`: emit C into a temp dir, run `clang -O1 -o <exe>`, return clang's error as a diagnostic on failure.
3. Run `python3 tools/conformance.py --bin target/debug/indra --mode build`. Goal: same pass count as run mode.
4. Panics must exit with code 101 and print `panic: <msg>` to stderr. Integer overflow must panic (use `__builtin_*_overflow`).
5. Checkpoint after each test group passes.
