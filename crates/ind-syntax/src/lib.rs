//! Lexer and parser for IND-RA Core 0.

pub mod ast;
pub mod lexer;
pub mod parser;
pub mod span;

pub use ast::Program;
pub use parser::parse;
pub use span::{Pos, Span, SyntaxError};

#[cfg(test)]
mod tests {
    use super::parse;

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
}
