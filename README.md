<div align="center">

# ⚡ IND-RA (`indra`)

**A statically typed, portable systems and CLI language — built for humans and AI agents.**

*Rust-written compiler · Reference MIR interpreter · Native C11 backend · Built-in LSP, formatter, test runner & doc generator*

[![Conformance](https://img.shields.io/badge/conformance-21%2F21_passing-brightgreen)](#verification)
[![Native C11](https://img.shields.io/badge/native_C11-17%2F17_passing-brightgreen)](#verification)
[![Proposed Suite](https://img.shields.io/badge/proposed_tests-14%2F14_passing-blue)](#verification)
[![Compiler](https://img.shields.io/badge/compiler-Rust-orange)](#architecture)

</div>

---

## ✨ Why IND-RA?

IND-RA pairs **ergonomic, modern syntax** (pipes `|>`, algebraic enums, pattern matching, `Option`/`Result` with `?`, `defer`, lambdas) with a **simple, predictable runtime** (reference-counted `String` and `List<T>`, checked 64-bit integer arithmetic, no GC pauses, no borrow-checker fighting) and **first-class AI-agent tooling** (machine-readable JSON diagnostics, structured `//@ intent:` doc comments, and a built-in LSP server).

```indra
import "helpers.ind"

struct Point {
    x: Int,
    y: Int,
}

trait Describe {
    fn describe(self): String
}

impl Describe for Point {
    fn describe(self): String {
        "({self.x}, {self.y})"
    }
}

fn total_score(nums: List<Int>): Int {
    nums.map(|x: Int| x * 2)
        .filter(|x: Int| x > 4)
        .fold(0, |acc: Int, x: Int| acc + x)
}

#[test]
fn test_pipeline() {
    let p = Point { x: 3, y: 4 }
    assert(p.describe() == "(3, 4)")
    assert([1, 2, 3, 4] |> total_score == 14)
}

fn main() {
    defer print("done!")
    let Point { x, y } = Point { x: 3, y: 4 }
    print("Point x={x}, y={y}")
    [1, 2, 3, 4] |> total_score |> print
}
```

---

## 🚀 Quick Start

```bash
# 1. Build the compiler
cargo build

# 2. Scaffold a new IND-RA project
target/debug/indra init hello-indra
cd hello-indra

# 3. Run tests & execute
../target/debug/indra test
../target/debug/indra run

# 4. Compile to a native binary via C11
../target/debug/indra build src/main.ind -o hello && ./hello
```

---

## 🛠️ CLI Toolchain

Everything you need ships in a single `indra` binary:

| Command | Description |
|---|---|
| `indra init <name>` | Scaffold a new project (`indra.toml`, `src/main.ind`, `.gitignore`) |
| `indra run <file.ind> [args...]` | Lower to MIR and run in the reference MIR interpreter |
| `indra build <file.ind> -o <exe>` | Compile to a native binary via C11 (`clang -std=c11 -O1`) |
| `indra check [--format=json] <file.ind>` | Type-check and emit human or JSON diagnostics (`E0001`–`E0005`) |
| `indra test <file.ind>` | Run all `#[test]` functions with `assert(...)` |
| `indra fmt [--check] <file.ind>` | Canonical, idempotent source formatter |
| `indra doc <file.ind>` | Generate Markdown docs from `///` and `//@` comments |
| `indra lsp` | JSON-RPC Language Server (diagnostics, formatting, go-to-definition) |

---

## 🧩 Language Highlights

- **Types & Safety**: `Int` (64-bit signed, checked overflow), `Float` (IEEE 754), `Bool`, `String` (UTF-8), `List<T>`, `Option<T>`, `Result<T, E>` with `?`, user `struct`s, algebraic `enum`s, and exhaustive `match` (`E0004`).
- **Generics & Traits**: Generic `struct Box<T>`, `enum Either<L, R>`, generic `fn id<T>(x: T): T`, `impl` blocks, and `trait` + `impl Trait for Type` (monomorphized in MIR).
- **Ergonomics**: Pipe operator `|>`, named arguments & default values, `defer` scope-exit cleanup, struct destructuring `let Point { x, y } = p`, multi-line `"""..."""` strings with `{expr}` interpolation, and `import "file.ind"` modules.
- **Functional Collections**: Lambdas `|x: T| expr` with `List.map`, `List.filter`, and `List.fold`.
- **Stdlib v0**: `args()`, `read_stdin()`, `read_file()`, `write_file()`, `String.lines()`, `String.contains()` — see [examples/log_filter.ind](examples/log_filter.ind).

---

## 🏗️ Architecture

```
  Source (.ind)
       │
       ▼
  ind-syntax   ──▶ Lexer, Pratt Parser, AST, Module Loader, Formatter
       │
       ▼
  ind-types    ──▶ Name Resolution, Type Checker, Exhaustiveness, JSON Diagnostics
       │
       ▼
  ind-mir      ──▶ Basic-Block MIR, Monomorphization, `defer` & Refcount Insertion
       │
       ├──▶ ind-interp  (Reference MIR Interpreter)
       └──▶ ind-cg-c    (C11 Backend + Refcounted Runtime + Checked i64 Ops)
```

---

## ✅ Verification

```bash
# Run formatter, clippy (-D warnings), unit tests, and 21/21 conformance + diagnostic tests
scripts/check.sh

# Run native C11 differential conformance (17/17 passing)
python3 tools/conformance.py --bin target/debug/indra --mode build --suite conformance
```

---

## 📚 Further Reading

- [spec/01-core0.md](spec/01-core0.md) — Core 0 language specification
- [spec/02-diagnostics.md](spec/02-diagnostics.md) — JSON diagnostic format
- [spec/03-stdlib-v0.md](spec/03-stdlib-v0.md) — Stdlib v0 specification (draft)
- [docs/PROGRESS.md](docs/PROGRESS.md) — Milestone & sprint log
