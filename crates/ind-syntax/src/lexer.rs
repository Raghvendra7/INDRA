//! Lexer for IND-RA Core 0.

use crate::span::{Pos, Span, SyntaxError};

#[derive(Debug, Clone, PartialEq)]
pub enum StringPart {
    Text(String),
    Expr { src: String, start: Pos },
}

#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    // Keywords
    Fn,
    Let,
    Mut,
    If,
    Else,
    While,
    For,
    Loop,
    Break,
    Continue,
    Return,
    Defer,
    Import,
    Impl,
    Trait,
    Struct,
    Enum,
    Match,
    True,
    False,
    Of,
    In,

    // Identifiers and literals
    Ident(String),
    Int(i64),
    Float(f64),
    String(Vec<StringPart>),

    // Delimiters
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Comma,
    Colon,
    Semi,
    Dot,
    DotDot,
    FatArrow,
    Pipe,
    PipeGt,
    Hash,
    Question,

    // Operators
    Eq,
    EqEq,
    BangEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Bang,
    AndAnd,
    OrOr,

    Newline,
    Eof,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

pub fn lex(input: &str) -> Result<Vec<Token>, SyntaxError> {
    Lexer::new(input).lex_all()
}

struct Lexer<'a> {
    chars: Vec<char>,
    pos: usize,
    line: usize,
    col: usize,
    _marker: std::marker::PhantomData<&'a str>,
}

impl<'a> Lexer<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            chars: input.chars().collect(),
            pos: 0,
            line: 1,
            col: 1,
            _marker: std::marker::PhantomData,
        }
    }

    fn current_pos(&self) -> Pos {
        Pos::new(self.line, self.col)
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_next(&self) -> Option<char> {
        self.chars.get(self.pos + 1).copied()
    }

    fn advance(&mut self) -> Option<char> {
        let ch = self.chars.get(self.pos).copied()?;
        self.pos += 1;
        if ch == '\n' {
            self.line += 1;
            self.col = 1;
        } else {
            self.col += 1;
        }
        Some(ch)
    }

    fn lex_all(&mut self) -> Result<Vec<Token>, SyntaxError> {
        let mut tokens = Vec::new();
        while let Some(ch) = self.peek() {
            match ch {
                ' ' | '\t' | '\r' => {
                    self.advance();
                }
                '\n' => {
                    let start = self.current_pos();
                    self.advance();
                    let end = self.current_pos();
                    tokens.push(Token {
                        kind: TokenKind::Newline,
                        span: Span::new(start, end),
                    });
                }
                '/' if self.peek_next() == Some('/') => {
                    while let Some(c) = self.peek() {
                        if c == '\n' {
                            break;
                        }
                        self.advance();
                    }
                }
                '/' if self.peek_next() == Some('*') => {
                    let start = self.current_pos();
                    self.advance();
                    self.advance();
                    let mut closed = false;
                    while let Some(c) = self.advance() {
                        if c == '*' && self.peek() == Some('/') {
                            self.advance();
                            closed = true;
                            break;
                        }
                    }
                    if !closed {
                        return Err(SyntaxError::new(
                            "unterminated block comment",
                            Span::new(start, self.current_pos()),
                        ));
                    }
                }
                '"' => {
                    if self.peek_next() == Some('"') && self.chars.get(self.pos + 2) == Some(&'"') {
                        tokens.push(self.lex_multiline_string()?);
                    } else {
                        tokens.push(self.lex_string()?);
                    }
                }
                c if c.is_ascii_digit() => {
                    tokens.push(self.lex_number()?);
                }
                c if is_ident_start(c) => {
                    tokens.push(self.lex_ident_or_keyword());
                }
                _ => {
                    tokens.push(self.lex_punct()?);
                }
            }
        }
        let eof_pos = self.current_pos();
        tokens.push(Token {
            kind: TokenKind::Eof,
            span: Span::new(eof_pos, eof_pos),
        });
        Ok(tokens)
    }

    fn lex_ident_or_keyword(&mut self) -> Token {
        let start = self.current_pos();
        let mut ident = String::new();
        while let Some(c) = self.peek() {
            if is_ident_continue(c) {
                ident.push(c);
                self.advance();
            } else {
                break;
            }
        }
        let end = self.current_pos();
        let kind = match ident.as_str() {
            "fn" => TokenKind::Fn,
            "let" => TokenKind::Let,
            "mut" => TokenKind::Mut,
            "if" => TokenKind::If,
            "else" => TokenKind::Else,
            "while" => TokenKind::While,
            "for" => TokenKind::For,
            "loop" => TokenKind::Loop,
            "break" => TokenKind::Break,
            "continue" => TokenKind::Continue,
            "return" => TokenKind::Return,
            "defer" => TokenKind::Defer,
            "import" => TokenKind::Import,
            "impl" => TokenKind::Impl,
            "trait" => TokenKind::Trait,
            "struct" => TokenKind::Struct,
            "enum" => TokenKind::Enum,
            "match" => TokenKind::Match,
            "true" => TokenKind::True,
            "false" => TokenKind::False,
            "of" => TokenKind::Of,
            "in" => TokenKind::In,
            _ => TokenKind::Ident(ident),
        };
        Token {
            kind,
            span: Span::new(start, end),
        }
    }

    fn lex_number(&mut self) -> Result<Token, SyntaxError> {
        let start = self.current_pos();
        let mut text = String::new();
        while let Some(c) = self.peek() {
            if c.is_ascii_digit() || c == '_' {
                if c != '_' {
                    text.push(c);
                }
                self.advance();
            } else {
                break;
            }
        }
        let mut is_float = false;
        if self.peek() == Some('.') && self.peek_next().is_some_and(|c| c.is_ascii_digit()) {
            is_float = true;
            text.push('.');
            self.advance();
            while let Some(c) = self.peek() {
                if c.is_ascii_digit() || c == '_' {
                    if c != '_' {
                        text.push(c);
                    }
                    self.advance();
                } else {
                    break;
                }
            }
        }
        let end = self.current_pos();
        let span = Span::new(start, end);
        if is_float {
            let val = text
                .parse::<f64>()
                .map_err(|_| SyntaxError::new("invalid float literal", span))?;
            Ok(Token {
                kind: TokenKind::Float(val),
                span,
            })
        } else {
            let val = text
                .parse::<i64>()
                .map_err(|_| SyntaxError::new("integer literal out of range", span))?;
            Ok(Token {
                kind: TokenKind::Int(val),
                span,
            })
        }
    }

    fn lex_multiline_string(&mut self) -> Result<Token, SyntaxError> {
        let start = self.current_pos();
        self.advance();
        self.advance();
        self.advance();
        if self.peek() == Some('\r') {
            self.advance();
        }
        if self.peek() == Some('\n') {
            self.advance();
        }
        let mut parts = Vec::new();
        let mut buf = String::new();
        loop {
            if self.peek() == Some('"')
                && self.peek_next() == Some('"')
                && self.chars.get(self.pos + 2) == Some(&'"')
            {
                self.advance();
                self.advance();
                self.advance();
                if !buf.is_empty() || parts.is_empty() {
                    parts.push(StringPart::Text(buf));
                }
                let end = self.current_pos();
                return Ok(Token {
                    kind: TokenKind::String(parts),
                    span: Span::new(start, end),
                });
            }
            let Some(ch) = self.advance() else {
                return Err(SyntaxError::new(
                    "unterminated multi-line string literal",
                    Span::new(start, self.current_pos()),
                ));
            };
            match ch {
                '{' => {
                    if self.peek() == Some('{') {
                        self.advance();
                        buf.push('{');
                    } else {
                        if !buf.is_empty() {
                            parts.push(StringPart::Text(std::mem::take(&mut buf)));
                        }
                        let expr_start = self.current_pos();
                        let mut depth = 1usize;
                        let mut expr_src = String::new();
                        while depth > 0 {
                            let Some(ec) = self.advance() else {
                                return Err(SyntaxError::new(
                                    "unterminated string interpolation",
                                    Span::new(expr_start, self.current_pos()),
                                ));
                            };
                            if ec == '{' {
                                depth += 1;
                                expr_src.push(ec);
                            } else if ec == '}' {
                                depth -= 1;
                                if depth > 0 {
                                    expr_src.push(ec);
                                }
                            } else {
                                expr_src.push(ec);
                            }
                        }
                        parts.push(StringPart::Expr {
                            src: expr_src,
                            start: expr_start,
                        });
                    }
                }
                '}' => {
                    if self.peek() == Some('}') {
                        self.advance();
                        buf.push('}');
                    } else {
                        return Err(SyntaxError::new(
                            "unmatched `}` in string literal",
                            Span::new(start, self.current_pos()),
                        ));
                    }
                }
                other => buf.push(other),
            }
        }
    }

    fn lex_string(&mut self) -> Result<Token, SyntaxError> {
        let start = self.current_pos();
        self.advance(); // opening '"'
        let mut parts = Vec::new();
        let mut buf = String::new();
        loop {
            let Some(ch) = self.advance() else {
                return Err(SyntaxError::new(
                    "unterminated string literal",
                    Span::new(start, self.current_pos()),
                ));
            };
            match ch {
                '"' => {
                    if !buf.is_empty() || parts.is_empty() {
                        parts.push(StringPart::Text(buf));
                    }
                    let end = self.current_pos();
                    return Ok(Token {
                        kind: TokenKind::String(parts),
                        span: Span::new(start, end),
                    });
                }
                '\\' => {
                    let Some(esc) = self.advance() else {
                        return Err(SyntaxError::new(
                            "unterminated escape sequence",
                            Span::new(start, self.current_pos()),
                        ));
                    };
                    match esc {
                        'n' => buf.push('\n'),
                        't' => buf.push('\t'),
                        'r' => buf.push('\r'),
                        '\\' => buf.push('\\'),
                        '"' => buf.push('"'),
                        other => {
                            return Err(SyntaxError::new(
                                format!("unknown escape sequence `\\{other}`"),
                                Span::new(start, self.current_pos()),
                            ));
                        }
                    }
                }
                '{' => {
                    if self.peek() == Some('{') {
                        self.advance();
                        buf.push('{');
                    } else {
                        if !buf.is_empty() {
                            parts.push(StringPart::Text(std::mem::take(&mut buf)));
                        }
                        let expr_start = self.current_pos();
                        let mut depth = 1usize;
                        let mut expr_src = String::new();
                        while depth > 0 {
                            let Some(ec) = self.advance() else {
                                return Err(SyntaxError::new(
                                    "unterminated string interpolation",
                                    Span::new(expr_start, self.current_pos()),
                                ));
                            };
                            if ec == '{' {
                                depth += 1;
                                expr_src.push(ec);
                            } else if ec == '}' {
                                depth -= 1;
                                if depth > 0 {
                                    expr_src.push(ec);
                                }
                            } else {
                                expr_src.push(ec);
                            }
                        }
                        parts.push(StringPart::Expr {
                            src: expr_src,
                            start: expr_start,
                        });
                    }
                }
                '}' => {
                    if self.peek() == Some('}') {
                        self.advance();
                        buf.push('}');
                    } else {
                        return Err(SyntaxError::new(
                            "unmatched `}` in string literal (use `}}` for literal brace)",
                            Span::new(start, self.current_pos()),
                        ));
                    }
                }
                other => buf.push(other),
            }
        }
    }

    fn lex_punct(&mut self) -> Result<Token, SyntaxError> {
        let start = self.current_pos();
        let ch = self.advance().expect("checked peek");
        let kind = match ch {
            '(' => TokenKind::LParen,
            ')' => TokenKind::RParen,
            '{' => TokenKind::LBrace,
            '}' => TokenKind::RBrace,
            '[' => TokenKind::LBracket,
            ']' => TokenKind::RBracket,
            ',' => TokenKind::Comma,
            ':' => TokenKind::Colon,
            ';' => TokenKind::Semi,
            '#' => TokenKind::Hash,
            '?' => TokenKind::Question,
            '+' => TokenKind::Plus,
            '-' => TokenKind::Minus,
            '*' => TokenKind::Star,
            '/' => TokenKind::Slash,
            '%' => TokenKind::Percent,
            '.' => {
                if self.peek() == Some('.') {
                    self.advance();
                    TokenKind::DotDot
                } else {
                    TokenKind::Dot
                }
            }
            '=' => {
                if self.peek() == Some('=') {
                    self.advance();
                    TokenKind::EqEq
                } else if self.peek() == Some('>') {
                    self.advance();
                    TokenKind::FatArrow
                } else {
                    TokenKind::Eq
                }
            }
            '!' => {
                if self.peek() == Some('=') {
                    self.advance();
                    TokenKind::BangEq
                } else {
                    TokenKind::Bang
                }
            }
            '<' => {
                if self.peek() == Some('=') {
                    self.advance();
                    TokenKind::LtEq
                } else {
                    TokenKind::Lt
                }
            }
            '>' => {
                if self.peek() == Some('=') {
                    self.advance();
                    TokenKind::GtEq
                } else {
                    TokenKind::Gt
                }
            }
            '&' if self.peek() == Some('&') => {
                self.advance();
                TokenKind::AndAnd
            }
            '|' if self.peek() == Some('|') => {
                self.advance();
                TokenKind::OrOr
            }
            '|' if self.peek() == Some('>') => {
                self.advance();
                TokenKind::PipeGt
            }
            '|' => TokenKind::Pipe,
            other => {
                let end = self.current_pos();
                return Err(SyntaxError::new(
                    format!("unexpected character `{other}`"),
                    Span::new(start, end),
                ));
            }
        };
        let end = self.current_pos();
        Ok(Token {
            kind,
            span: Span::new(start, end),
        })
    }
}

fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

fn is_ident_continue(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}
