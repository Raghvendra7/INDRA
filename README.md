<div align="center">

# ⚡ IND-RA (`indra`)

**A statically typed, portable systems and CLI language — built for humans and AI agents.**

*Rust-written compiler · Reference MIR interpreter · Native C11 backend · Built-in LSP, DAP debugger, formatter, test runner & package registry*

[![Conformance](https://img.shields.io/badge/conformance-21%2F21_passing-brightgreen)](#verification)
[![Native C11](https://img.shields.io/badge/native_C11-17%2F17_passing-brightgreen)](#verification)
[![Proposed Suite](https://img.shields.io/badge/proposed_tests-28%2F28_passing-blue)](#verification)
[![Compiler](https://img.shields.io/badge/compiler-Rust-orange)](#architecture)
[![License: MIT](https://img.shields.io/badge/license-MIT-green)](LICENSE)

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
| `indra add <name> [path \| --git \| @ver]` | Add a path, git, or registry (`name@ver`) dependency to `indra.toml` |
| `indra fetch` | Fetch git/registry dependencies and update `indra.lock` |
| `indra update` | Refresh `indra.lock` to latest matching semver releases |
| `indra publish [--registry dir]` | Publish a package release to the local/shared registry index |
| `indra clean` | Remove `.indra/` dependency cache and `a.out` binary |
| `indra run [file.ind] [args...]` | Lower to MIR and run in the reference MIR interpreter |
| `indra build [file.ind] [-o exe]` | Compile to a native binary via C11 (`clang -std=c11 -O1`) |
| `indra check [--format=json] [file]` | Type-check and emit human or JSON diagnostics (`E0001`–`E0005`) |
| `indra test [file.ind]` | Run `#[test]` functions in a file or project (`src/` + `tests/`) |
| `indra fmt [--check] [path]` | Canonical, idempotent source formatter (file, directory, or project) |
| `indra doc [file.ind]` | Generate Markdown docs from `///` and `//@` comments |
| `indra repl` | Start an interactive REPL with persistent definitions & `let` bindings |
| `indra lsp` | JSON-RPC Language Server (diagnostics, formatting, cross-file go-to-definition, typeDefinition, implementation, references, rename, codeAction, symbols, hover, completion, signatureHelp, semanticTokens, inlayHint, foldingRange, documentHighlight, callHierarchy, selectionRange, codeLens, documentLink) |
| `indra dap` | Debug Adapter Protocol stdio server (breakpoints, conditional/hit-count breakpoints, data watchpoints, exception breakpoints, multi-frame stackTrace, stepIn/next/stepOut, setVariable, evaluate, restart, completions) |

---

## 🧩 Language Highlights

- **Types & Safety**: `Int` (64-bit signed, checked overflow), `Float` (IEEE 754), `Bool`, `String` (UTF-8), `List<T>`, `Map<K, V>`, `Set<T>`, `Option<T>`, `Result<T, E>` with `?` & combinators (`map`, `and_then`, `unwrap_or`), `Task<T>`, `Channel<T>`, user `struct`s, algebraic `enum`s, and exhaustive `match` with `if` guards (`E0004`).
- **Generics, Traits & Closures**: Generic `struct Box<T>`, `enum Either<L, R>`, generic `fn id<T>(x: T): T`, `impl` blocks, `trait` + `impl Trait for Type`, and first-class closures with captures (`fn(T): R`, `|x: T| expr`, `|| expr`).
- **Concurrency & Networking**: `spawn(|| ...)` returning `Task<T>` with `.join()`, typed `Channel<T>` (`Channel.new()`, `.send()`, `.recv()`), and `TcpListener` / `TcpStream` (`tcp_listen`, `tcp_connect`, `.accept()`, `.read()`, `.write()`, `.close()`) — see [examples/task_runner.ind](examples/task_runner.ind), [examples/tcp_echo.ind](examples/tcp_echo.ind), [examples/http_server.ind](examples/http_server.ind), and [packages/http](packages/http/src/lib.ind).
- **Packages & Ergonomics**: `indra.toml` path, git, & registry semver (`^`, `~`, `>=`, `=`) dependencies with `indra.lock`, pipe operator `|>`, named arguments & default values, `defer` scope-exit cleanup, struct destructuring `let Point { x, y } = p`, and multi-line `"""..."""` strings with `{expr}` interpolation.
- **Editor & Debugger Integration**: Full `indra lsp` + `indra dap` stdio servers with a VS Code extension in [editors/vscode](editors/vscode/README.md) (TextMate grammar, CodeLens run/test buttons, and `launch` debugging).
- **Collections & Stdlib**: `List.map`/`filter`/`fold`/`any`/`all`/`find`/`join`/`reverse`/`sort`/`slice`, `String.lines`/`contains`/`trim`/`split`/`starts_with`/`ends_with`/`replace`/`to_upper`/`to_lower`/`chars`/`substring`/`index_of`/`repeat`, `args()`, `read_stdin()`, `read_file()`, `write_file()`, `append_file()`, `remove_file()`, `create_dir()`, `file_exists()`, `list_dir()`, `exec()`, `exit()`, `now_ms()`, `sleep_ms()`, `abs()`/`min()`/`max()`, `parse_int()`, `parse_float()`, `env_var()`, and `json_get()` — see [examples/log_filter.ind](examples/log_filter.ind).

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

# Run pure-IND-RA HTTP package unit tests (4/4 passing)
(cd packages/http && ../../target/debug/indra test)
```

---

## 📚 Further Reading

- [spec/01-core0.md](spec/01-core0.md) — Core 0 language specification
- [spec/02-diagnostics.md](spec/02-diagnostics.md) — JSON diagnostic format
- [spec/03-stdlib-v0.md](spec/03-stdlib-v0.md) — Stdlib v0 specification (draft)
- [docs/PROGRESS.md](docs/PROGRESS.md) — Milestone & sprint log
- [editors/vscode/README.md](editors/vscode/README.md) — VS Code extension & debugger setup

---

## 📄 License

Licensed under the [MIT License](LICENSE).
