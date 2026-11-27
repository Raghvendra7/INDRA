# IND-RA Command Sheet (for the human AND for Antigravity agents)

Agents: read this file at the start of every session. Humans: sections 1 to 3 and 9 are for you.

## 1. Start in 5 minutes (human, macOS)
```
cd ~/dev && unzip indra-starter-kit.zip && cd indra
scripts/setup-mac.sh          # installs Rust via rustup, rustfmt, clippy; git init; creates branch sprint/core0
```
Then open the `indra` folder in Antigravity, open the Agent Manager, and paste the master prompt from section 9.
Antigravity CLI users: start `agy` in this folder (it reads the same rules and workflows).

## 2. Antigravity settings for unattended work (names can differ slightly by version; check Settings)
| Setting | Value | Why |
|---|---|---|
| Terminal command auto execution | Always proceed (with the deny list below) | Agent runs build, tests, git without asking |
| Sandbox / "proceed in sandbox" if offered | On | Limits damage from a bad command |
| Non-workspace file access / workspace isolation | Off access (isolation on) | Agent stays inside this folder |
| Review policy | Agent decides (no review prompts) | Keeps it moving. You review via git afterwards |
| Browser / JavaScript execution | Off | Not needed |
| Rules | `AGENTS.md` and `.agents/rules/*.md` | Loaded automatically from the workspace |
| Workflows | `.agents/workflows/*.md` | Run by slash command: `/sprint`, `/fix-failures`, `/checkpoint`, `/native-backend` |

Deny list (add each as a deny entry): `sudo`, `rm -rf /`, `rm -rf ~`, `rm -rf *`, `git push --force`, `git push -f`, `git reset --hard origin`,
`git clean -fdx`, `curl * | sh`, `wget * | sh`, `chmod -R 777`, `brew uninstall`, `ssh`, `scp`.
Optionally allow `git push` only after you add a private remote and are comfortable with it.

## 3. Daily human check (10-20 minutes)
```
git log --oneline | head -20          # what did it commit
cat docs/PROGRESS.md | head -40       # level, blockers
python3 tools/conformance.py --bin target/debug/indra | tail -5
cat docs/QUESTIONS.md                 # decide anything worth deciding; add answers to docs/DECISIONS-LOG.md
```
When happy: `git checkout main && git merge sprint/core0`. Then `git checkout -b sprint/next`.

## 4. Project commands (agents: use these exactly)
| Purpose | Command |
|---|---|
| Quality gate (fmt, clippy, build, tests, conformance) | `scripts/check.sh` |
| Commit if green and no regression | `scripts/checkpoint.sh "feat(parser): parse let"` |
| Build | `cargo build` |
| Rust unit tests | `cargo test` / `cargo test -p ind-syntax` |
| Format / lint | `cargo fmt` / `cargo clippy --all-targets -- -D warnings` |
| All conformance (interpreter) | `python3 tools/conformance.py --bin target/debug/indra` |
| One test | `python3 tools/conformance.py --bin target/debug/indra --filter 04_if` |
| Native mode (after Level 5) | `python3 tools/conformance.py --bin target/debug/indra --mode build` |
| Run a program | `target/debug/indra run tests/conformance/01_hello.ind` |
| Check + JSON diagnostics | `target/debug/indra check --format=json file.ind` |
| Build native | `target/debug/indra build file.ind -o /tmp/prog && /tmp/prog` |
| Format a file | `target/debug/indra fmt file.ind` (Level 6) |
| New crate | `cargo new --lib crates/ind-types` then add it to `[workspace] members` in `Cargo.toml` |

## 5. Level ladder (climb in order; gates are measured by conformance results)
| Level | Gate | Tests |
|---|---|---|
| 0 | `scripts/check.sh` passes (stubs build) | n/a |
| 1 Tracer bullet | `indra run` works for hello, arithmetic, let mut, while, functions | 01, 02, 03, 05, 07 pass |
| 2 Control flow and strings | if-expression, for-range, recursion, interpolation, loop/break/continue | 04, 06, 08, 09, 16 pass |
| 3 Data and errors | struct, enum, match (with payloads), Option, Result and `?`, List, panics (exit 101) | all 17 conformance pass |
| 4 Diagnostics | JSON diagnostics E0001, E0002, E0004 with exact spans | 3 diagnostics tests pass (20/20 total) |
| 5 Native | C backend, `indra build`, differential: same results as interpreter | all 17 pass with `--mode build` |
| 6 Formatter | `indra fmt` is idempotent and formatted files still pass conformance | unit test over all test files |
| 7 Stretch | DRAFT `spec/03-stdlib-v0.md`, args/stdin/file read, one real CLI tool in `examples/` with new tests | new tests pass |

Realistic expectation: a one-day autonomous run can plausibly reach Level 1 to 3, maybe 4. A week with a short daily review can plausibly reach Level 5 to 6.
These are guesses. The language is not "done"; Core 0 is the first usable subset.

## 6. Architecture cheat sheet for Core 0
- `crates/ind-syntax`: lexer (tokens with line/column spans; emits Newline tokens; string literals split into text and `{expr}` parts), Pratt parser, AST.
- `crates/ind-types`: name resolution, type checking (`Int Float Bool String () List<T> Option<T> Result<T,E>`, structs, enums), exhaustiveness check.
- `crates/ind-interp`: tree-walking evaluator over the checked AST. `Int` is `i64` with checked arithmetic (overflow = panic).
- `crates/ind-cg-c` (Level 5): C11 emitter plus a tiny C runtime.
- `crates/indra-cli`: `run`, `check`, `build`, `fmt` subcommands.
- Diagnostics: one struct (code, severity, message, span, causes, fixes). Print JSON by hand, one object per line (no serde before Level 4 is done).
- Entry: `fn main()`. Output through `print`. Panic: `panic: <msg>` on stderr, exit 101.

## 7. Known gotchas in the tests (read before writing the parser)
- `else` may start a NEW LINE after a `}` (see `04_if_expression.ind`). Newline handling must allow it.
- A block's value is its last expression. `if` is an expression. A function body like `{ a + b }` returns that value.
- Unary minus binds tighter than `/` and `%`: `-7 / 2` is `(-7) / 2 = -3`; `-7 % 3 = -1` (sign of the dividend).
- Struct literals (`Point { x: 1 }`) are NOT allowed directly in `if`/`while`/`match` condition position (avoids ambiguity with the block).
- Enum values are constructed with `Color.Green` and `Shape.Square(3)`; in `match` patterns the variants are bare: `Green`, `Square(n)`.
- `Some`, `None`, `Ok`, `Err` are built in and available unqualified.
- Match arms end with commas, trailing comma allowed. `match` must be exhaustive (`E0004`).
- String interpolation: `"{expr}"`, and `{{` / `}}` produce literal braces.
- Ranges `0..4` exclude 4 and appear only after `for x of`.
- The panic test expects stdout `before` only and exit code 101.
- Spans for diagnostics are 1-based line and column, end exclusive (see `tests/diagnostics/*.json`).

## 8. Git conventions
- Work on branch `sprint/core0`. Never commit to `main`. Never force push or rewrite history.
- Message format: `type(scope): summary` with types `feat fix test refactor docs chore`. Example: `feat(parser): parse match arms`.
- Always commit through `scripts/checkpoint.sh`. It refuses red builds and conformance regressions.

## 9. Prompts to paste into Antigravity
Master prompt (start):
```
Run the /sprint workflow for the IND-RA project in this folder. Work autonomously and follow
AGENTS.md and .agents/rules/autonomy.md. Do not ask me questions: record questions in
docs/QUESTIONS.md and continue with sensible defaults. Commit only through scripts/checkpoint.sh.
Keep docs/PROGRESS.md updated. Stop only under the stop conditions in the autonomy rules.
```
Resume prompt (new session or after quota/limit):
```
Read docs/PROGRESS.md and docs/QUESTIONS.md, run scripts/check.sh, then continue the /sprint workflow from the current level.
```
Level 5 prompt:
```
Run the /native-backend workflow. Goal: all conformance tests pass with --mode build. Commit through scripts/checkpoint.sh.
```
Review prompt (use a second agent or chat):
```
Review the last 10 commits on sprint/core0 against spec/01-core0.md. List: semantic mistakes, tests that pass for the wrong reason,
shortcuts that will block later levels (traits, ownership), and any place where frozen tests or spec files were modified.
```

## 10. Safety and stop conditions
- Frozen: existing files in `tests/conformance/`, `tests/diagnostics/`, `spec/`. A checkpoint that modifies them must be reverted.
- Work only inside this folder. No sudo, no downloads, no new crates before Level 4 without a decision-log entry.
- Stop when: final level reached, 3 cycles with no new passing tests, toolchain missing, or repeated checkpoint refusals you cannot resolve.
- Quota or time limits: the agent can stop at any time. `docs/PROGRESS.md` plus git history make every session resumable.
