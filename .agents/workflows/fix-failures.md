---
description: Diagnose and fix the failing conformance tests one at a time
---
# /fix-failures

1. Run `python3 tools/conformance.py --bin target/debug/indra` and list failures.
2. Take the first failing test. Run it alone with `target/debug/indra run tests/conformance/<name>.ind` and compare with `<name>.out`.
3. Find the root cause (lexer, parser, type check, evaluator, backend). Fix the cause, not the symptom.
4. Add a Rust unit test for the cause in the relevant crate.
5. `scripts/checkpoint.sh "fix(<scope>): <what>"`. Repeat with the next failure.
