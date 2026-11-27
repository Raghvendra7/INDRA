# First tasks (M0 to M2) with a part-time schedule

Assumption: about 8-10 hours/week, one human, agentic CLI plus IDE assistant. Dates are guesses. Re-estimate after M1.

## M0 Foundations (week 1)
- [ ] Create the Git repository, push this kit, set CODEOWNERS to your username, enable CI.
- [ ] Read `spec/01-core0.md` and mark every point you disagree with. Resolve the two open questions.
- [ ] Approve or change ADR-001 to ADR-004.
- [ ] Install Rust (rustup), `clang` or `zig`, and Python 3.

## M1 Tracer bullet (weeks 2-5)
Goal: `indra run tests/conformance/01_hello.ind` prints `hello, world`.
1. Lexer for Core 0 tokens in `crates/ind-syntax` (tokens, spans, comments, string interpolation parts).
2. Lossless parser for `fn`, `let`, calls, literals, binary operators, blocks (conformance 01-03, 05, 07).
3. Tree-walking evaluator (temporary) wired to `indra run` so tests 01-03 pass quickly.
4. Diagnostics: JSON output with `E0001` for unknown names (tests/diagnostics/E0001).
5. Lower to MIR and build the MIR interpreter. Replace the temporary evaluator.
6. Add C backend (`indra build`) and a differential test: interpreter vs native output for every passing conformance test.
Exit criteria: conformance 01-08 pass in both interpreter and native modes.

## M2 Core 0 language (weeks 6-18)
7. `if`, `while`, `for`, `loop`, `break`, `continue` (tests 04-06, 16).
8. Structs, enums, `match`, exhaustiveness checking `E0004` (tests 10-12).
9. `Option`, `Result`, `?`, errors `E0005` (tests 13-14).
10. `List<T>`, `String` methods, index panics with exit code 101 (tests 15, 17).
11. Type checker with `E0002` mismatch and annotation rules.
12. Formatter (`indra fmt`) and idempotence test.
13. Stdlib v0 in IND-RA or in the compiler: args, stdin, read file, write file, simple JSON parse.
14. First real program: a small CLI tool (for example a log filter or a JSON pretty-printer) written in IND-RA.

## Checkpoints
- End of M1: re-estimate everything based on real speed.
- End of M2: decide whether to continue with traits and generics (M3) or to harden what exists.
