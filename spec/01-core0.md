# Core 0: the first buildable subset (draft)

Status: draft for human approval. Source of truth for the first conformance tests.

## 1. Programs and entry point
- A program is one `.ind` file (modules come later in Core 0 stage 2).
- Execution starts at `fn main()`. Exit code 0 on normal return.
- `panic("msg")` writes `panic: msg` to stderr and exits with code 101.

## 2. Lexical rules
- Identifiers: letters, digits, `_`, not starting with a digit. Case sensitive.
- Comments: `// line`, `/* block */` (not nested in Core 0).
- Statements end at a newline. Semicolons are accepted and optional.
- Keywords (Core 0): `fn let mut if else while for loop break continue return struct enum match true false of in`.

## 3. Types
- `Int` is 64-bit signed. Overflow is a runtime panic in Core 0 (all profiles).
- `Float` is 64-bit IEEE. `Bool`, `String` (immutable UTF-8), `()` unit.
- `List<T>` literal `[1, 2, 3]`. Methods: `len()`, `push(x)` (needs `let mut`), indexing `xs[i]` (out of range = panic).
- `Option<T>` = `Some(x)` | `None`. `Result<T, E>` = `Ok(x)` | `Err(e)`.
- User `struct` and `enum` types. No generics on user types in Core 0 stage 1.

## 4. Bindings and expressions
- `let x = expr` immutable. `let mut x = expr` mutable. Type annotation optional locally: `let x: Int = 1`.
- Function parameters and return types are always annotated: `fn add(a: Int, b: Int): Int { a + b }`.
- A block's value is its final expression (no trailing semicolon-like statement). Functions without a return type return `()`.
- Operators by precedence (high to low): unary `-` `!`; `*` `/` `%`; `+` `-`; `<` `<=` `>` `>=`; `==` `!=`; `&&`; `||`.
- Integer `/` truncates toward zero. `%` has the sign of the dividend.
- `if` is an expression. Both branches must have the same type when used as a value.
- Ranges `a..b` are half open (b excluded) and valid only in `for`.
- `for x of iterable { }`, `while cond { }`, `loop { }` with `break` and `continue`.

## 5. Strings
- Literals `"text"`. Interpolation `"x = {expr}"` where `expr` is any expression of a printable type. Literal braces: `{{` and `}}`.
- `print(x)` writes the printable value followed by `\n`. Printable: `Int`, `Float`, `Bool`, `String`.
- `s.len()` returns the number of bytes in Core 0.

## 6. Structs, enums, match
- `struct P { x: Int, y: Int }`, construct with `P { x: 1, y: 2 }`, access with `p.x`.
- `enum E { A, B(Int) }`, construct with `E.A`, `E.B(3)`.
- `match v { Pattern => expr, ... }` is exhaustive. A missing case is compile error `E0004`.
- Patterns: literals, variable binding, `_`, enum variants (`Some(x)`, `None`, `Ok(v)`, `Err(e)`, `A`, `B(n)`).

## 7. Errors
- `expr?` on `Result<T, E>` yields `T`, or returns `Err(e)` from the enclosing function (whose return type must be `Result<_, E>`).
- Using `?` in a function that does not return a compatible `Result` is compile error `E0005`.

## 8. Out of scope for Core 0
Borrowing and references, traits, generics on user types, closures, modules, async, comptime, effects, unsafe.

## Open questions (agents: report, do not decide)
- Float formatting rules for `print`.
- Whether `let` shadowing in the same scope is allowed (default: allowed).
