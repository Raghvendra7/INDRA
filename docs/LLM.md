# IND-RA quick guide for AI agents (Core 0)

Write IND-RA like Rust-lite with TypeScript-style annotations. Braces for blocks, newline ends a statement.

```
struct Point { x: Int, y: Int }
enum Shape { Square(Int), Empty }

fn area(s: Shape): Int {            // params and return type always annotated
    match s {                       // exhaustive, last expression is the value
        Square(n) => n * n,
        Empty => 0,
    }
}

fn parse(n: Int): Result<Int, String> {
    if n > 0 { Ok(n) } else { Err("bad") }
}

fn twice(n: Int): Result<Int, String> {
    let v = parse(n)?               // ? returns early on Err
    Ok(v * 2)
}

fn main() {
    let mut total = 0               // let = immutable, let mut = mutable
    for i of 0..3 { total = total + i }
    print("total = {total}")        // interpolation with {expr}
}
```

Rules to remember
- Types: `Int` (64-bit), `Float`, `Bool`, `String`, `List<T>`, `Option<T>`, `Result<T, E>`, `()`.
- No null, no exceptions, no implicit conversions, no inheritance.
- Enum values: `Shape.Square(3)`. Match patterns use bare variant names: `Square(n)`.
- Ranges `a..b` exclude `b` and appear only in `for x of a..b`.
- `print` adds a newline. Errors for out-of-range indexing and overflow are panics (exit 101).
- If unsure about semantics, read `spec/01-core0.md`. Do not guess. Report ambiguity.
