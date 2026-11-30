//! Recursive-descent and Pratt parser for IND-RA Core 0.

use crate::ast::*;
use crate::lexer::{lex, StringPart, Token, TokenKind};
use crate::span::{Span, SyntaxError};

pub fn parse(input: &str) -> Result<Program, SyntaxError> {
    let tokens = lex(input)?;
    let mut parser = Parser::new(tokens);
    parser.parse_program()
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    fn new(tokens: Vec<Token>) -> Self {
        Self { tokens, pos: 0 }
    }

    fn peek(&self) -> &Token {
        self.tokens
            .get(self.pos)
            .unwrap_or_else(|| self.tokens.last().expect("eof token"))
    }

    fn peek_kind(&self) -> &TokenKind {
        &self.peek().kind
    }

    fn peek_non_newline_kind(&self) -> &TokenKind {
        let mut idx = self.pos;
        while let Some(tok) = self.tokens.get(idx) {
            if tok.kind != TokenKind::Newline {
                return &tok.kind;
            }
            idx += 1;
        }
        &TokenKind::Eof
    }

    fn advance(&mut self) -> Token {
        let tok = self.peek().clone();
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
        tok
    }

    fn skip_newlines(&mut self) {
        while matches!(self.peek_kind(), TokenKind::Newline) {
            self.advance();
        }
    }

    fn skip_sep(&mut self) {
        while matches!(self.peek_kind(), TokenKind::Newline | TokenKind::Semi) {
            self.advance();
        }
    }

    fn expect(&mut self, expected: TokenKind, label: &str) -> Result<Token, SyntaxError> {
        if *self.peek_kind() == expected {
            Ok(self.advance())
        } else {
            Err(SyntaxError::new(
                format!("expected {label}, found `{:?}`", self.peek_kind()),
                self.peek().span,
            ))
        }
    }

    fn expect_ident(&mut self, label: &str) -> Result<(String, Span), SyntaxError> {
        match self.peek_kind().clone() {
            TokenKind::Ident(name) => {
                let tok = self.advance();
                Ok((name, tok.span))
            }
            _ => Err(SyntaxError::new(
                format!("expected {label}, found `{:?}`", self.peek_kind()),
                self.peek().span,
            )),
        }
    }

    fn parse_program(&mut self) -> Result<Program, SyntaxError> {
        let mut items = Vec::new();
        loop {
            self.skip_sep();
            let mut is_test = false;
            if *self.peek_kind() == TokenKind::Hash {
                self.advance();
                self.expect(TokenKind::LBracket, "`[`")?;
                let (attr, attr_span) = self.expect_ident("attribute name")?;
                if attr != "test" {
                    return Err(SyntaxError::new(
                        format!("unknown attribute `#{attr}`"),
                        attr_span,
                    ));
                }
                self.expect(TokenKind::RBracket, "`]`")?;
                self.skip_newlines();
                is_test = true;
            }
            match self.peek_kind() {
                TokenKind::Eof => {
                    if is_test {
                        return Err(SyntaxError::new(
                            "expected `fn` after `#[test]`",
                            self.peek().span,
                        ));
                    }
                    break;
                }
                TokenKind::Fn => items.push(Item::Fn(self.parse_fn(is_test)?)),
                TokenKind::Import if !is_test => items.push(Item::Import(self.parse_import()?)),
                TokenKind::Struct if !is_test => items.push(Item::Struct(self.parse_struct()?)),
                TokenKind::Enum if !is_test => items.push(Item::Enum(self.parse_enum()?)),
                TokenKind::Impl if !is_test => items.push(Item::Impl(self.parse_impl()?)),
                TokenKind::Trait if !is_test => items.push(Item::Trait(self.parse_trait()?)),
                _ => {
                    return Err(SyntaxError::new(
                        "expected top-level item (`fn`, `struct`, or `enum`)",
                        self.peek().span,
                    ));
                }
            }
        }
        Ok(Program { items })
    }

    fn parse_import(&mut self) -> Result<ImportDecl, SyntaxError> {
        let start = self.expect(TokenKind::Import, "`import`")?.span;
        let tok = self.advance();
        match tok.kind {
            TokenKind::String(parts) if parts.len() == 1 => {
                if let StringPart::Text(path) = &parts[0] {
                    return Ok(ImportDecl {
                        path: path.clone(),
                        span: start.merge(tok.span),
                    });
                }
                Err(SyntaxError::new(
                    "import path cannot contain interpolation",
                    tok.span,
                ))
            }
            _ => Err(SyntaxError::new(
                "expected string literal path after `import`",
                tok.span,
            )),
        }
    }

    fn parse_fn(&mut self, is_test: bool) -> Result<FnDef, SyntaxError> {
        let start = self.expect(TokenKind::Fn, "`fn`")?.span;
        let (name, name_span) = self.expect_ident("function name")?;
        let type_params = self.parse_type_params()?;
        self.expect(TokenKind::LParen, "`(`")?;
        let mut params = Vec::new();
        self.skip_newlines();
        while *self.peek_kind() != TokenKind::RParen {
            let (pname, pspan) = self.expect_ident("parameter name")?;
            let ty = if pname == "self" && *self.peek_kind() != TokenKind::Colon {
                TypeExpr::Named {
                    name: "Self".to_string(),
                    args: Vec::new(),
                    span: pspan,
                }
            } else {
                self.expect(TokenKind::Colon, "`:`")?;
                self.parse_type()?
            };
            let default = if *self.peek_kind() == TokenKind::Eq {
                self.advance();
                Some(self.parse_expr(true)?)
            } else {
                None
            };
            params.push(Param {
                name: pname,
                ty,
                default,
                span: pspan,
            });
            self.skip_newlines();
            if *self.peek_kind() == TokenKind::Comma {
                self.advance();
                self.skip_newlines();
            } else {
                break;
            }
        }
        self.expect(TokenKind::RParen, "`)`")?;
        let ret_type = if *self.peek_kind() == TokenKind::Colon {
            self.advance();
            Some(self.parse_type()?)
        } else {
            None
        };
        self.skip_newlines();
        let body = self.parse_block()?;
        let span = start.merge(body.span);
        Ok(FnDef {
            is_test,
            name,
            type_params,
            name_span,
            params,
            ret_type,
            body,
            span,
        })
    }

    fn parse_impl(&mut self) -> Result<ImplBlock, SyntaxError> {
        let start = self.expect(TokenKind::Impl, "`impl`")?.span;
        let (first, _) = self.expect_ident("type or trait name")?;
        let (trait_name, target) = if *self.peek_kind() == TokenKind::For {
            self.advance();
            let (t, _) = self.expect_ident("target type name")?;
            (Some(first), t)
        } else {
            (None, first)
        };
        self.skip_newlines();
        self.expect(TokenKind::LBrace, "`{`")?;
        let mut methods = Vec::new();
        loop {
            self.skip_sep();
            if matches!(self.peek_kind(), TokenKind::RBrace | TokenKind::Eof) {
                break;
            }
            methods.push(self.parse_fn(false)?);
        }
        let end = self.expect(TokenKind::RBrace, "`}`")?.span;
        Ok(ImplBlock {
            trait_name,
            target,
            methods,
            span: start.merge(end),
        })
    }

    fn parse_trait(&mut self) -> Result<TraitDef, SyntaxError> {
        let start = self.expect(TokenKind::Trait, "`trait`")?.span;
        let (name, _) = self.expect_ident("trait name")?;
        self.skip_newlines();
        self.expect(TokenKind::LBrace, "`{`")?;
        let mut methods = Vec::new();
        loop {
            self.skip_sep();
            if matches!(self.peek_kind(), TokenKind::RBrace | TokenKind::Eof) {
                break;
            }
            let mstart = self.expect(TokenKind::Fn, "`fn`")?.span;
            let (mname, _) = self.expect_ident("method name")?;
            self.expect(TokenKind::LParen, "`(`")?;
            let mut params = Vec::new();
            self.skip_newlines();
            while *self.peek_kind() != TokenKind::RParen {
                let (pname, pspan) = self.expect_ident("parameter name")?;
                let ty = if pname == "self" && *self.peek_kind() != TokenKind::Colon {
                    TypeExpr::Named {
                        name: "Self".to_string(),
                        args: Vec::new(),
                        span: pspan,
                    }
                } else {
                    self.expect(TokenKind::Colon, "`:`")?;
                    self.parse_type()?
                };
                params.push(Param {
                    name: pname,
                    ty,
                    default: None,
                    span: pspan,
                });
                self.skip_newlines();
                if *self.peek_kind() == TokenKind::Comma {
                    self.advance();
                    self.skip_newlines();
                } else {
                    break;
                }
            }
            let end_paren = self.expect(TokenKind::RParen, "`)`")?.span;
            let ret_type = if *self.peek_kind() == TokenKind::Colon {
                self.advance();
                Some(self.parse_type()?)
            } else {
                None
            };
            methods.push(TraitMethodSig {
                name: mname,
                params,
                ret_type,
                span: mstart.merge(end_paren),
            });
        }
        let end = self.expect(TokenKind::RBrace, "`}`")?.span;
        Ok(TraitDef {
            name,
            methods,
            span: start.merge(end),
        })
    }

    fn parse_type_params(&mut self) -> Result<Vec<String>, SyntaxError> {
        let mut params = Vec::new();
        if *self.peek_kind() == TokenKind::Lt {
            self.advance();
            self.skip_newlines();
            while *self.peek_kind() != TokenKind::Gt {
                let (tp, _) = self.expect_ident("type parameter")?;
                params.push(tp);
                self.skip_newlines();
                if *self.peek_kind() == TokenKind::Comma {
                    self.advance();
                    self.skip_newlines();
                } else {
                    break;
                }
            }
            self.expect(TokenKind::Gt, "`>`")?;
        }
        Ok(params)
    }

    fn parse_struct(&mut self) -> Result<StructDef, SyntaxError> {
        let start = self.expect(TokenKind::Struct, "`struct`")?.span;
        let (name, _) = self.expect_ident("struct name")?;
        let type_params = self.parse_type_params()?;
        self.skip_newlines();
        self.expect(TokenKind::LBrace, "`{`")?;
        let mut fields = Vec::new();
        self.skip_newlines();
        while *self.peek_kind() != TokenKind::RBrace {
            let (fname, fspan) = self.expect_ident("field name")?;
            self.expect(TokenKind::Colon, "`:`")?;
            let ty = self.parse_type()?;
            fields.push(FieldDef {
                name: fname,
                ty,
                span: fspan,
            });
            self.skip_newlines();
            if *self.peek_kind() == TokenKind::Comma {
                self.advance();
                self.skip_newlines();
            } else {
                break;
            }
        }
        let end = self.expect(TokenKind::RBrace, "`}`")?.span;
        Ok(StructDef {
            name,
            type_params,
            fields,
            span: start.merge(end),
        })
    }

    fn parse_enum(&mut self) -> Result<EnumDef, SyntaxError> {
        let start = self.expect(TokenKind::Enum, "`enum`")?.span;
        let (name, _) = self.expect_ident("enum name")?;
        let type_params = self.parse_type_params()?;
        self.skip_newlines();
        self.expect(TokenKind::LBrace, "`{`")?;
        let mut variants = Vec::new();
        self.skip_newlines();
        while *self.peek_kind() != TokenKind::RBrace {
            let (vname, vspan) = self.expect_ident("variant name")?;
            let mut payload = Vec::new();
            let mut end_span = vspan;
            if *self.peek_kind() == TokenKind::LParen {
                self.advance();
                self.skip_newlines();
                while *self.peek_kind() != TokenKind::RParen {
                    payload.push(self.parse_type()?);
                    self.skip_newlines();
                    if *self.peek_kind() == TokenKind::Comma {
                        self.advance();
                        self.skip_newlines();
                    } else {
                        break;
                    }
                }
                end_span = self.expect(TokenKind::RParen, "`)`")?.span;
            }
            variants.push(VariantDef {
                name: vname,
                payload,
                span: vspan.merge(end_span),
            });
            self.skip_newlines();
            if *self.peek_kind() == TokenKind::Comma {
                self.advance();
                self.skip_newlines();
            } else {
                break;
            }
        }
        let end = self.expect(TokenKind::RBrace, "`}`")?.span;
        Ok(EnumDef {
            name,
            type_params,
            variants,
            span: start.merge(end),
        })
    }

    fn parse_type(&mut self) -> Result<TypeExpr, SyntaxError> {
        if *self.peek_kind() == TokenKind::Fn {
            let start = self.advance().span;
            self.expect(TokenKind::LParen, "`(`")?;
            let mut params = Vec::new();
            while *self.peek_kind() != TokenKind::RParen {
                params.push(self.parse_type()?);
                if *self.peek_kind() == TokenKind::Comma {
                    self.advance();
                } else {
                    break;
                }
            }
            let mut end = self.expect(TokenKind::RParen, "`)`")?.span;
            let ret = if *self.peek_kind() == TokenKind::Colon {
                self.advance();
                let r = self.parse_type()?;
                end = r.span();
                r
            } else {
                TypeExpr::Unit(end)
            };
            return Ok(TypeExpr::Fn {
                params,
                ret: Box::new(ret),
                span: start.merge(end),
            });
        }
        if *self.peek_kind() == TokenKind::LParen {
            let start = self.advance().span;
            let end = self.expect(TokenKind::RParen, "`)`")?.span;
            return Ok(TypeExpr::Unit(start.merge(end)));
        }
        let (name, start) = self.expect_ident("type name")?;
        let mut end = start;
        let mut args = Vec::new();
        if *self.peek_kind() == TokenKind::Lt {
            self.advance();
            loop {
                args.push(self.parse_type()?);
                if *self.peek_kind() == TokenKind::Comma {
                    self.advance();
                } else {
                    break;
                }
            }
            end = self.expect(TokenKind::Gt, "`>`")?.span;
        }
        Ok(TypeExpr::Named {
            name,
            args,
            span: start.merge(end),
        })
    }

    fn parse_block(&mut self) -> Result<Block, SyntaxError> {
        let start = self.expect(TokenKind::LBrace, "`{`")?.span;
        let mut stmts = Vec::new();
        let mut tail = None;
        loop {
            self.skip_sep();
            if matches!(self.peek_kind(), TokenKind::RBrace | TokenKind::Eof) {
                break;
            }
            match self.peek_kind() {
                TokenKind::Let => stmts.push(self.parse_let()?),
                TokenKind::Return => stmts.push(self.parse_return()?),
                TokenKind::Defer => {
                    self.advance();
                    let expr = self.parse_expr(true)?;
                    stmts.push(Stmt::Defer(expr));
                }
                TokenKind::Break => {
                    let s = self.advance().span;
                    stmts.push(Stmt::Break(s));
                }
                TokenKind::Continue => {
                    let s = self.advance().span;
                    stmts.push(Stmt::Continue(s));
                }
                TokenKind::While => stmts.push(self.parse_while()?),
                TokenKind::Loop => stmts.push(self.parse_loop()?),
                TokenKind::For => stmts.push(self.parse_for()?),
                _ => {
                    if self.is_assign_stmt() {
                        stmts.push(self.parse_assign()?);
                    } else {
                        let expr = self.parse_expr(true)?;
                        if *self.peek_kind() == TokenKind::Semi {
                            self.advance();
                            stmts.push(Stmt::Expr(expr));
                        } else {
                            self.skip_newlines();
                            if *self.peek_kind() == TokenKind::RBrace {
                                tail = Some(Box::new(expr));
                                break;
                            }
                            stmts.push(Stmt::Expr(expr));
                        }
                    }
                }
            }
        }
        let end = self.expect(TokenKind::RBrace, "`}`")?.span;
        Ok(Block {
            stmts,
            tail,
            span: start.merge(end),
        })
    }

    fn is_assign_stmt(&self) -> bool {
        matches!(self.peek_kind(), TokenKind::Ident(_))
            && matches!(
                self.tokens.get(self.pos + 1).map(|t| &t.kind),
                Some(TokenKind::Eq)
            )
    }

    fn parse_let(&mut self) -> Result<Stmt, SyntaxError> {
        let start = self.expect(TokenKind::Let, "`let`")?.span;
        let mutable = if *self.peek_kind() == TokenKind::Mut {
            self.advance();
            true
        } else {
            false
        };
        let (name, name_span) = self.expect_ident("variable or struct name")?;
        if !mutable && *self.peek_kind() == TokenKind::LBrace {
            self.advance();
            let mut fields = Vec::new();
            self.skip_newlines();
            while *self.peek_kind() != TokenKind::RBrace {
                let (fname, _) = self.expect_ident("field name")?;
                fields.push(fname);
                self.skip_newlines();
                if *self.peek_kind() == TokenKind::Comma {
                    self.advance();
                    self.skip_newlines();
                } else {
                    break;
                }
            }
            self.expect(TokenKind::RBrace, "`}`")?;
            self.expect(TokenKind::Eq, "`=`")?;
            let value = self.parse_expr(true)?;
            let span = start.merge(value.span());
            return Ok(Stmt::LetStruct {
                struct_name: name,
                fields,
                value,
                span,
            });
        }
        let ty = if *self.peek_kind() == TokenKind::Colon {
            self.advance();
            Some(self.parse_type()?)
        } else {
            None
        };
        self.expect(TokenKind::Eq, "`=`")?;
        let value = self.parse_expr(true)?;
        let span = start.merge(value.span());
        Ok(Stmt::Let {
            mutable,
            name,
            name_span,
            ty,
            value,
            span,
        })
    }

    fn parse_assign(&mut self) -> Result<Stmt, SyntaxError> {
        let (name, name_span) = self.expect_ident("variable name")?;
        self.expect(TokenKind::Eq, "`=`")?;
        let value = self.parse_expr(true)?;
        let span = name_span.merge(value.span());
        Ok(Stmt::Assign {
            name,
            name_span,
            value,
            span,
        })
    }

    fn parse_return(&mut self) -> Result<Stmt, SyntaxError> {
        let start = self.expect(TokenKind::Return, "`return`")?.span;
        if matches!(
            self.peek_kind(),
            TokenKind::Newline | TokenKind::Semi | TokenKind::RBrace | TokenKind::Eof
        ) {
            Ok(Stmt::Return {
                value: None,
                span: start,
            })
        } else {
            let value = self.parse_expr(true)?;
            let span = start.merge(value.span());
            Ok(Stmt::Return {
                value: Some(value),
                span,
            })
        }
    }

    fn parse_while(&mut self) -> Result<Stmt, SyntaxError> {
        let start = self.expect(TokenKind::While, "`while`")?.span;
        let cond = self.parse_expr(false)?;
        self.skip_newlines();
        let body = self.parse_block()?;
        let span = start.merge(body.span);
        Ok(Stmt::While { cond, body, span })
    }

    fn parse_loop(&mut self) -> Result<Stmt, SyntaxError> {
        let start = self.expect(TokenKind::Loop, "`loop`")?.span;
        self.skip_newlines();
        let body = self.parse_block()?;
        let span = start.merge(body.span);
        Ok(Stmt::Loop { body, span })
    }

    fn parse_for(&mut self) -> Result<Stmt, SyntaxError> {
        let start = self.expect(TokenKind::For, "`for`")?.span;
        let (var, _) = self.expect_ident("loop variable")?;
        self.expect(TokenKind::Of, "`of`")?;
        let first = self.parse_expr(false)?;
        let iter = if *self.peek_kind() == TokenKind::DotDot {
            self.advance();
            let end = self.parse_expr(false)?;
            ForIter::Range { start: first, end }
        } else {
            ForIter::Expr(first)
        };
        self.skip_newlines();
        let body = self.parse_block()?;
        let span = start.merge(body.span);
        Ok(Stmt::For {
            var,
            iter,
            body,
            span,
        })
    }

    fn parse_expr(&mut self, allow_struct: bool) -> Result<Expr, SyntaxError> {
        self.parse_expr_bp(1, allow_struct)
    }

    fn parse_expr_bp(&mut self, min_bp: u8, allow_struct: bool) -> Result<Expr, SyntaxError> {
        let mut lhs = self.parse_prefix(allow_struct)?;

        loop {
            // Postfix operators
            match self.peek_kind() {
                TokenKind::LParen if 15 >= min_bp => {
                    self.advance();
                    let mut args = Vec::new();
                    let mut arg_names = Vec::new();
                    self.skip_newlines();
                    while *self.peek_kind() != TokenKind::RParen {
                        let arg_name = if let TokenKind::Ident(n) = self.peek_kind().clone() {
                            if matches!(
                                self.tokens.get(self.pos + 1).map(|t| &t.kind),
                                Some(TokenKind::Colon)
                            ) {
                                self.advance();
                                self.advance();
                                Some(n)
                            } else {
                                None
                            }
                        } else {
                            None
                        };
                        arg_names.push(arg_name);
                        args.push(self.parse_expr(true)?);
                        self.skip_newlines();
                        if *self.peek_kind() == TokenKind::Comma {
                            self.advance();
                            self.skip_newlines();
                        } else {
                            break;
                        }
                    }
                    let end = self.expect(TokenKind::RParen, "`)`")?.span;
                    let span = lhs.span().merge(end);
                    lhs = Expr::Call {
                        callee: Box::new(lhs),
                        args,
                        arg_names,
                        span,
                    };
                    continue;
                }
                TokenKind::Dot if 15 >= min_bp => {
                    self.advance();
                    let (name, end) = self.expect_ident("field or method name")?;
                    let span = lhs.span().merge(end);
                    lhs = Expr::Field {
                        base: Box::new(lhs),
                        name,
                        span,
                    };
                    continue;
                }
                TokenKind::LBracket if 15 >= min_bp => {
                    self.advance();
                    let index = self.parse_expr(true)?;
                    let end = self.expect(TokenKind::RBracket, "`]`")?.span;
                    let span = lhs.span().merge(end);
                    lhs = Expr::Index {
                        base: Box::new(lhs),
                        index: Box::new(index),
                        span,
                    };
                    continue;
                }
                TokenKind::Question if 15 >= min_bp => {
                    let end = self.advance().span;
                    let span = lhs.span().merge(end);
                    lhs = Expr::Try {
                        expr: Box::new(lhs),
                        span,
                    };
                    continue;
                }
                _ => {}
            }

            if *self.peek_kind() == TokenKind::PipeGt && 9 >= min_bp {
                self.advance();
                self.skip_newlines();
                let rhs = self.parse_expr_bp(10, allow_struct)?;
                let span = lhs.span().merge(rhs.span());
                lhs = match rhs {
                    Expr::Call {
                        callee,
                        mut args,
                        mut arg_names,
                        span: _,
                    } => {
                        args.insert(0, lhs);
                        arg_names.insert(0, None);
                        Expr::Call {
                            callee,
                            args,
                            arg_names,
                            span,
                        }
                    }
                    other => Expr::Call {
                        callee: Box::new(other),
                        args: vec![lhs],
                        arg_names: vec![None],
                        span,
                    },
                };
                continue;
            }

            let Some((op, l_bp, r_bp)) = infix_bp(self.peek_kind()) else {
                break;
            };
            if l_bp < min_bp {
                break;
            }
            self.advance();
            self.skip_newlines();
            let rhs = self.parse_expr_bp(r_bp, allow_struct)?;
            let span = lhs.span().merge(rhs.span());
            lhs = Expr::Binary {
                op,
                left: Box::new(lhs),
                right: Box::new(rhs),
                span,
            };
        }

        Ok(lhs)
    }

    fn parse_prefix(&mut self, allow_struct: bool) -> Result<Expr, SyntaxError> {
        match self.peek_kind().clone() {
            TokenKind::Minus => {
                let start = self.advance().span;
                let expr = self.parse_expr_bp(13, allow_struct)?;
                let span = start.merge(expr.span());
                Ok(Expr::Unary {
                    op: UnaryOp::Neg,
                    expr: Box::new(expr),
                    span,
                })
            }
            TokenKind::Bang => {
                let start = self.advance().span;
                let expr = self.parse_expr_bp(13, allow_struct)?;
                let span = start.merge(expr.span());
                Ok(Expr::Unary {
                    op: UnaryOp::Not,
                    expr: Box::new(expr),
                    span,
                })
            }
            TokenKind::LParen => {
                self.advance();
                self.skip_newlines();
                let expr = self.parse_expr(true)?;
                self.skip_newlines();
                self.expect(TokenKind::RParen, "`)`")?;
                Ok(expr)
            }
            TokenKind::LBrace => Ok(Expr::Block(self.parse_block()?)),
            TokenKind::LBracket => {
                let start = self.advance().span;
                let mut items = Vec::new();
                self.skip_newlines();
                while *self.peek_kind() != TokenKind::RBracket {
                    items.push(self.parse_expr(true)?);
                    self.skip_newlines();
                    if *self.peek_kind() == TokenKind::Comma {
                        self.advance();
                        self.skip_newlines();
                    } else {
                        break;
                    }
                }
                let end = self.expect(TokenKind::RBracket, "`]`")?.span;
                Ok(Expr::List(items, start.merge(end)))
            }
            TokenKind::If => self.parse_if(),
            TokenKind::Match => self.parse_match(),
            TokenKind::Pipe => self.parse_lambda(),
            TokenKind::OrOr => {
                let start = self.advance().span;
                let body = self.parse_expr(true)?;
                let span = start.merge(body.span());
                Ok(Expr::Lambda {
                    params: Vec::new(),
                    body: Box::new(body),
                    span,
                })
            }
            TokenKind::Int(v) => {
                let s = self.advance().span;
                Ok(Expr::Int(v, s))
            }
            TokenKind::Float(v) => {
                let s = self.advance().span;
                Ok(Expr::Float(v, s))
            }
            TokenKind::True => {
                let s = self.advance().span;
                Ok(Expr::Bool(true, s))
            }
            TokenKind::False => {
                let s = self.advance().span;
                Ok(Expr::Bool(false, s))
            }
            TokenKind::String(parts) => {
                let span = self.advance().span;
                let mut parsed_parts = Vec::with_capacity(parts.len());
                for part in parts {
                    match part {
                        StringPart::Text(t) => parsed_parts.push(ExprStringPart::Text(t)),
                        StringPart::Expr { src, start: _ } => {
                            let tokens = lex(&src)?;
                            let mut sub = Parser::new(tokens);
                            let expr = sub.parse_expr(true)?;
                            sub.skip_newlines();
                            if *sub.peek_kind() != TokenKind::Eof {
                                return Err(SyntaxError::new(
                                    "unexpected tokens in string interpolation",
                                    span,
                                ));
                            }
                            parsed_parts.push(ExprStringPart::Expr(Box::new(expr)));
                        }
                    }
                }
                Ok(Expr::String(parsed_parts, span))
            }
            TokenKind::Ident(name) => {
                let start = self.advance().span;
                if allow_struct && *self.peek_kind() == TokenKind::LBrace {
                    self.advance();
                    let mut fields = Vec::new();
                    self.skip_newlines();
                    while *self.peek_kind() != TokenKind::RBrace {
                        let (fname, _) = self.expect_ident("field name")?;
                        self.expect(TokenKind::Colon, "`:`")?;
                        let fval = self.parse_expr(true)?;
                        fields.push((fname, fval));
                        self.skip_newlines();
                        if *self.peek_kind() == TokenKind::Comma {
                            self.advance();
                            self.skip_newlines();
                        } else {
                            break;
                        }
                    }
                    let end = self.expect(TokenKind::RBrace, "`}`")?.span;
                    Ok(Expr::StructLit {
                        name,
                        fields,
                        span: start.merge(end),
                    })
                } else {
                    Ok(Expr::Ident(name, start))
                }
            }
            _ => Err(SyntaxError::new(
                format!("unexpected token `{:?}` in expression", self.peek_kind()),
                self.peek().span,
            )),
        }
    }

    fn parse_lambda(&mut self) -> Result<Expr, SyntaxError> {
        let start = self.expect(TokenKind::Pipe, "`|`")?.span;
        let mut params = Vec::new();
        self.skip_newlines();
        while *self.peek_kind() != TokenKind::Pipe {
            let (pname, pspan) = self.expect_ident("parameter name")?;
            self.expect(TokenKind::Colon, "`:`")?;
            let ty = self.parse_type()?;
            params.push(Param {
                name: pname,
                ty,
                default: None,
                span: pspan,
            });
            self.skip_newlines();
            if *self.peek_kind() == TokenKind::Comma {
                self.advance();
                self.skip_newlines();
            } else {
                break;
            }
        }
        self.expect(TokenKind::Pipe, "`|`")?;
        let body = self.parse_expr(true)?;
        let span = start.merge(body.span());
        Ok(Expr::Lambda {
            params,
            body: Box::new(body),
            span,
        })
    }

    fn parse_if(&mut self) -> Result<Expr, SyntaxError> {
        let start = self.expect(TokenKind::If, "`if`")?.span;
        let cond = self.parse_expr(false)?;
        self.skip_newlines();
        let then_branch = self.parse_block()?;
        let mut end = then_branch.span;
        let else_branch = if *self.peek_non_newline_kind() == TokenKind::Else {
            self.skip_newlines();
            self.advance(); // consume `else`
            self.skip_newlines();
            let branch = if *self.peek_kind() == TokenKind::If {
                self.parse_if()?
            } else {
                Expr::Block(self.parse_block()?)
            };
            end = branch.span();
            Some(Box::new(branch))
        } else {
            None
        };
        Ok(Expr::If {
            cond: Box::new(cond),
            then_branch,
            else_branch,
            span: start.merge(end),
        })
    }

    fn parse_match(&mut self) -> Result<Expr, SyntaxError> {
        let start = self.expect(TokenKind::Match, "`match`")?.span;
        let scrutinee = self.parse_expr(false)?;
        self.skip_newlines();
        self.expect(TokenKind::LBrace, "`{`")?;
        let mut arms = Vec::new();
        self.skip_newlines();
        while *self.peek_kind() != TokenKind::RBrace {
            let pattern = self.parse_pattern()?;
            let guard = if *self.peek_kind() == TokenKind::If {
                self.advance();
                Some(self.parse_expr(true)?)
            } else {
                None
            };
            self.expect(TokenKind::FatArrow, "`=>`")?;
            self.skip_newlines();
            let body = self.parse_expr(true)?;
            let arm_span = pattern_span(&pattern).merge(body.span());
            let is_block = matches!(body, Expr::Block(_));
            arms.push(MatchArm {
                pattern,
                guard,
                body,
                span: arm_span,
            });
            self.skip_newlines();
            if *self.peek_kind() == TokenKind::Comma {
                self.advance();
                self.skip_newlines();
            } else if !is_block {
                break;
            }
        }
        let end = self.expect(TokenKind::RBrace, "`}`")?.span;
        Ok(Expr::Match {
            scrutinee: Box::new(scrutinee),
            arms,
            span: start.merge(end),
        })
    }

    fn parse_pattern(&mut self) -> Result<Pattern, SyntaxError> {
        match self.peek_kind().clone() {
            TokenKind::Int(v) => {
                let s = self.advance().span;
                Ok(Pattern::Int(v, s))
            }
            TokenKind::True => {
                let s = self.advance().span;
                Ok(Pattern::Bool(true, s))
            }
            TokenKind::False => {
                let s = self.advance().span;
                Ok(Pattern::Bool(false, s))
            }
            TokenKind::String(parts) => {
                let s = self.advance().span;
                if parts.len() == 1 {
                    if let StringPart::Text(t) = &parts[0] {
                        return Ok(Pattern::String(t.clone(), s));
                    }
                }
                Err(SyntaxError::new(
                    "interpolated strings are not allowed in patterns",
                    s,
                ))
            }
            TokenKind::Ident(name) if name == "_" => {
                let s = self.advance().span;
                Ok(Pattern::Wildcard(s))
            }
            TokenKind::Ident(name) => {
                let start = self.advance().span;
                if *self.peek_kind() == TokenKind::LParen {
                    self.advance();
                    let mut args = Vec::new();
                    self.skip_newlines();
                    while *self.peek_kind() != TokenKind::RParen {
                        args.push(self.parse_pattern()?);
                        self.skip_newlines();
                        if *self.peek_kind() == TokenKind::Comma {
                            self.advance();
                            self.skip_newlines();
                        } else {
                            break;
                        }
                    }
                    let end = self.expect(TokenKind::RParen, "`)`")?.span;
                    Ok(Pattern::Variant {
                        name,
                        args,
                        span: start.merge(end),
                    })
                } else {
                    Ok(Pattern::Ident(name, start))
                }
            }
            _ => Err(SyntaxError::new(
                format!("unexpected token `{:?}` in pattern", self.peek_kind()),
                self.peek().span,
            )),
        }
    }
}

fn pattern_span(p: &Pattern) -> Span {
    match p {
        Pattern::Wildcard(s)
        | Pattern::Int(_, s)
        | Pattern::Bool(_, s)
        | Pattern::String(_, s)
        | Pattern::Ident(_, s)
        | Pattern::Variant { span: s, .. } => *s,
    }
}

fn infix_bp(kind: &TokenKind) -> Option<(BinaryOp, u8, u8)> {
    let op = match kind {
        TokenKind::OrOr => (BinaryOp::Or, 1, 2),
        TokenKind::AndAnd => (BinaryOp::And, 3, 4),
        TokenKind::EqEq => (BinaryOp::Eq, 5, 6),
        TokenKind::BangEq => (BinaryOp::NotEq, 5, 6),
        TokenKind::Lt => (BinaryOp::Lt, 7, 8),
        TokenKind::LtEq => (BinaryOp::LtEq, 7, 8),
        TokenKind::Gt => (BinaryOp::Gt, 7, 8),
        TokenKind::GtEq => (BinaryOp::GtEq, 7, 8),
        TokenKind::Plus => (BinaryOp::Add, 11, 12),
        TokenKind::Minus => (BinaryOp::Sub, 11, 12),
        TokenKind::Star => (BinaryOp::Mul, 13, 14),
        TokenKind::Slash => (BinaryOp::Div, 13, 14),
        TokenKind::Percent => (BinaryOp::Rem, 13, 14),
        _ => return None,
    };
    Some(op)
}
