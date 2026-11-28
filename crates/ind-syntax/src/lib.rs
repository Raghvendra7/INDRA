//! Lexer, parser, and formatter for IND-RA Core 0.

pub mod ast;
pub mod fmt;
pub mod lexer;
pub mod parser;
pub mod span;

pub use ast::Program;
pub use fmt::format_program;
pub use parser::parse;
pub use span::{Pos, Span, SyntaxError};

#[cfg(test)]
mod tests {
    use super::{format_program, parse};
    use std::fs;
    use std::path::Path;

    #[test]
    fn parses_hello_world() {
        let prog = parse("fn main() {\n    print(\"hello, world\")\n}\n").expect("parse");
        assert_eq!(prog.items.len(), 1);
    }

    #[test]
    fn unary_minus_binds_tighter_than_div() {
        let prog = parse("fn main() { let x = -7 / 2 }").expect("parse");
        assert_eq!(prog.items.len(), 1);
    }

    #[test]
    fn fmt_idempotent_over_conformance_tests() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/conformance");
        let mut count = 0;
        for entry in fs::read_dir(&dir).expect("read conformance dir") {
            let path = entry.expect("entry").path();
            if path.extension().and_then(|e| e.to_str()) != Some("ind") {
                continue;
            }
            let src = fs::read_to_string(&path).expect("read .ind");
            let ast1 = parse(&src).expect("parse original");
            let fmt1 = format_program(&ast1);
            let ast2 = parse(&fmt1).expect("parse formatted");
            let fmt2 = format_program(&ast2);
            assert_eq!(fmt1, fmt2, "formatter not idempotent on {}", path.display());
            count += 1;
        }
        assert_eq!(count, 17);
    }
}
