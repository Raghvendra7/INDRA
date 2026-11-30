//! Canonical formatter for IND-RA Core 0 AST.

use std::fmt::Write;

use crate::ast::*;

pub fn format_program(program: &Program) -> String {
    let mut out = String::new();
    for (i, item) in program.items.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        format_item(&mut out, item);
    }
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

fn format_item(out: &mut String, item: &Item) {
    match item {
        Item::Import(imp) => {
            out.push_str("import \"");
            push_escaped_text(out, &imp.path);
            out.push_str("\"\n");
        }
        Item::Fn(f) => format_fn(out, f),
        Item::Struct(s) => format_struct(out, s),
        Item::Enum(e) => format_enum(out, e),
        Item::Impl(imp) => {
            if let Some(tr) = &imp.trait_name {
                let _ = writeln!(out, "impl {tr} for {} {{", imp.target);
            } else {
                let _ = writeln!(out, "impl {} {{", imp.target);
            }
            for (i, m) in imp.methods.iter().enumerate() {
                if i > 0 {
                    out.push('\n');
                }
                out.push_str("    ");
                let mut buf = String::new();
                format_fn(&mut buf, m);
                for (li, line) in buf.lines().enumerate() {
                    if li > 0 {
                        out.push_str("    ");
                    }
                    out.push_str(line);
                    out.push('\n');
                }
            }
            out.push_str("}\n");
        }
        Item::Trait(tr) => {
            let _ = writeln!(out, "trait {} {{", tr.name);
            for m in &tr.methods {
                let _ = write!(out, "    fn {}(", m.name);
                for (i, p) in m.params.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    if p.name == "self" {
                        out.push_str("self");
                    } else {
                        let _ = write!(out, "{}: ", p.name);
                        format_type(out, &p.ty);
                    }
                }
                out.push(')');
                if let Some(ret) = &m.ret_type {
                    out.push_str(": ");
                    format_type(out, ret);
                }
                out.push('\n');
            }
            out.push_str("}\n");
        }
    }
}

fn format_fn(out: &mut String, f: &FnDef) {
    if f.is_test {
        out.push_str("#[test]\n");
    }
    let _ = write!(out, "fn {}", f.name);
    format_type_params(out, &f.type_params);
    out.push('(');
    for (i, p) in f.params.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        if p.name == "self" {
            out.push_str("self");
        } else {
            let _ = write!(out, "{}: ", p.name);
            format_type(out, &p.ty);
            if let Some(def) = &p.default {
                out.push_str(" = ");
                format_expr(out, def, 0);
            }
        }
    }
    out.push(')');
    if let Some(ret) = &f.ret_type {
        out.push_str(": ");
        format_type(out, ret);
    }
    out.push(' ');
    format_block(out, &f.body, 0);
    out.push('\n');
}

fn format_type_params(out: &mut String, params: &[String]) {
    if params.is_empty() {
        return;
    }
    out.push('<');
    for (i, p) in params.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        out.push_str(p);
    }
    out.push('>');
}

fn format_struct(out: &mut String, s: &StructDef) {
    let _ = write!(out, "struct {}", s.name);
    format_type_params(out, &s.type_params);
    out.push_str(" {\n");
    for f in &s.fields {
        let _ = write!(out, "    {}: ", f.name);
        format_type(out, &f.ty);
        out.push_str(",\n");
    }
    out.push_str("}\n");
}

fn format_enum(out: &mut String, e: &EnumDef) {
    let _ = write!(out, "enum {}", e.name);
    format_type_params(out, &e.type_params);
    out.push_str(" {\n");
    for v in &e.variants {
        let _ = write!(out, "    {}", v.name);
        if !v.payload.is_empty() {
            out.push('(');
            for (i, t) in v.payload.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                format_type(out, t);
            }
            out.push(')');
        }
        out.push_str(",\n");
    }
    out.push_str("}\n");
}

fn format_type(out: &mut String, ty: &TypeExpr) {
    match ty {
        TypeExpr::Unit(_) => out.push_str("()"),
        TypeExpr::Fn { params, ret, .. } => {
            out.push_str("fn(");
            for (i, p) in params.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                format_type(out, p);
            }
            out.push(')');
            if !matches!(ret.as_ref(), TypeExpr::Unit(_)) {
                out.push_str(": ");
                format_type(out, ret);
            }
        }
        TypeExpr::Named { name, args, .. } => {
            out.push_str(name);
            if !args.is_empty() {
                out.push('<');
                for (i, a) in args.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    format_type(out, a);
                }
                out.push('>');
            }
        }
    }
}

fn format_block(out: &mut String, block: &Block, indent: usize) {
    if block.stmts.is_empty() && block.tail.is_none() {
        out.push_str("{}");
        return;
    }
    out.push_str("{\n");
    for stmt in &block.stmts {
        push_indent(out, indent + 1);
        format_stmt(out, stmt, indent + 1);
        out.push('\n');
    }
    if let Some(tail) = &block.tail {
        push_indent(out, indent + 1);
        format_expr(out, tail, indent + 1);
        out.push('\n');
    }
    push_indent(out, indent);
    out.push('}');
}

fn format_stmt(out: &mut String, stmt: &Stmt, indent: usize) {
    match stmt {
        Stmt::Let {
            mutable,
            name,
            ty,
            value,
            ..
        } => {
            out.push_str("let ");
            if *mutable {
                out.push_str("mut ");
            }
            out.push_str(name);
            if let Some(t) = ty {
                out.push_str(": ");
                format_type(out, t);
            }
            out.push_str(" = ");
            format_expr(out, value, indent);
        }
        Stmt::LetStruct {
            struct_name,
            fields,
            value,
            ..
        } => {
            let _ = write!(out, "let {struct_name} {{ {} }} = ", fields.join(", "));
            format_expr(out, value, indent);
        }
        Stmt::Assign { name, value, .. } => {
            let _ = write!(out, "{name} = ");
            format_expr(out, value, indent);
        }
        Stmt::Return { value, .. } => {
            out.push_str("return");
            if let Some(v) = value {
                out.push(' ');
                format_expr(out, v, indent);
            }
        }
        Stmt::Break(_) => out.push_str("break"),
        Stmt::Continue(_) => out.push_str("continue"),
        Stmt::Defer(e) => {
            out.push_str("defer ");
            format_expr(out, e, indent);
        }
        Stmt::While { cond, body, .. } => {
            out.push_str("while ");
            format_expr(out, cond, indent);
            out.push(' ');
            format_block(out, body, indent);
        }
        Stmt::Loop { body, .. } => {
            out.push_str("loop ");
            format_block(out, body, indent);
        }
        Stmt::For {
            var, iter, body, ..
        } => {
            let _ = write!(out, "for {var} of ");
            match iter {
                ForIter::Range { start, end } => {
                    format_expr(out, start, indent);
                    out.push_str("..");
                    format_expr(out, end, indent);
                }
                ForIter::Expr(e) => format_expr(out, e, indent),
            }
            out.push(' ');
            format_block(out, body, indent);
        }
        Stmt::Expr(e) => format_expr(out, e, indent),
    }
}

fn format_expr(out: &mut String, expr: &Expr, indent: usize) {
    match expr {
        Expr::Int(n, _) => {
            let _ = write!(out, "{n}");
        }
        Expr::Float(x, _) => {
            let _ = write!(out, "{x}");
        }
        Expr::Bool(b, _) => {
            let _ = write!(out, "{b}");
        }
        Expr::String(parts, _) => {
            out.push('"');
            for part in parts {
                match part {
                    ExprStringPart::Text(t) => push_escaped_text(out, t),
                    ExprStringPart::Expr(e) => {
                        out.push('{');
                        format_expr(out, e, indent);
                        out.push('}');
                    }
                }
            }
            out.push('"');
        }
        Expr::Ident(name, _) => out.push_str(name),
        Expr::List(items, _) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                format_expr(out, item, indent);
            }
            out.push(']');
        }
        Expr::Unary { op, expr, .. } => {
            match op {
                UnaryOp::Neg => out.push('-'),
                UnaryOp::Not => out.push('!'),
            }
            let needs_parens = matches!(expr.as_ref(), Expr::Binary { .. });
            if needs_parens {
                out.push('(');
            }
            format_expr(out, expr, indent);
            if needs_parens {
                out.push(')');
            }
        }
        Expr::Binary {
            op, left, right, ..
        } => {
            let my_prec = bin_prec(*op);
            let l_parens =
                matches!(left.as_ref(), Expr::Binary { op: lop, .. } if bin_prec(*lop) < my_prec);
            if l_parens {
                out.push('(');
            }
            format_expr(out, left, indent);
            if l_parens {
                out.push(')');
            }
            let _ = write!(out, " {} ", bin_str(*op));
            let r_parens =
                matches!(right.as_ref(), Expr::Binary { op: rop, .. } if bin_prec(*rop) <= my_prec);
            if r_parens {
                out.push('(');
            }
            format_expr(out, right, indent);
            if r_parens {
                out.push(')');
            }
        }
        Expr::Call {
            callee,
            args,
            arg_names,
            ..
        } => {
            format_expr(out, callee, indent);
            out.push('(');
            for (i, arg) in args.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                if let Some(Some(name)) = arg_names.get(i) {
                    let _ = write!(out, "{name}: ");
                }
                format_expr(out, arg, indent);
            }
            out.push(')');
        }
        Expr::Field { base, name, .. } => {
            format_expr(out, base, indent);
            out.push('.');
            out.push_str(name);
        }
        Expr::Index { base, index, .. } => {
            format_expr(out, base, indent);
            out.push('[');
            format_expr(out, index, indent);
            out.push(']');
        }
        Expr::Try { expr, .. } => {
            format_expr(out, expr, indent);
            out.push('?');
        }
        Expr::Block(b) => format_block(out, b, indent),
        Expr::If {
            cond,
            then_branch,
            else_branch,
            ..
        } => {
            out.push_str("if ");
            format_expr(out, cond, indent);
            out.push(' ');
            format_block(out, then_branch, indent);
            if let Some(eb) = else_branch {
                out.push_str(" else ");
                match eb.as_ref() {
                    Expr::If { .. } => format_expr(out, eb, indent),
                    Expr::Block(b) => format_block(out, b, indent),
                    other => format_expr(out, other, indent),
                }
            }
        }
        Expr::StructLit { name, fields, .. } => {
            let _ = write!(out, "{name} {{ ");
            for (i, (fname, fval)) in fields.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                let _ = write!(out, "{fname}: ");
                format_expr(out, fval, indent);
            }
            out.push_str(" }");
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            out.push_str("match ");
            format_expr(out, scrutinee, indent);
            out.push_str(" {\n");
            for arm in arms {
                push_indent(out, indent + 1);
                format_pattern(out, &arm.pattern);
                if let Some(g) = &arm.guard {
                    out.push_str(" if ");
                    format_expr(out, g, indent + 1);
                }
                out.push_str(" => ");
                format_expr(out, &arm.body, indent + 1);
                out.push_str(",\n");
            }
            push_indent(out, indent);
            out.push('}');
        }
        Expr::Lambda { params, body, .. } => {
            out.push('|');
            for (i, p) in params.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                let _ = write!(out, "{}: ", p.name);
                format_type(out, &p.ty);
            }
            out.push_str("| ");
            format_expr(out, body, indent);
        }
    }
}

fn format_pattern(out: &mut String, pat: &Pattern) {
    match pat {
        Pattern::Wildcard(_) => out.push('_'),
        Pattern::Int(n, _) => {
            let _ = write!(out, "{n}");
        }
        Pattern::Bool(b, _) => {
            let _ = write!(out, "{b}");
        }
        Pattern::String(s, _) => {
            out.push('"');
            push_escaped_text(out, s);
            out.push('"');
        }
        Pattern::Ident(name, _) => out.push_str(name),
        Pattern::Variant { name, args, .. } => {
            out.push_str(name);
            out.push('(');
            for (i, a) in args.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                format_pattern(out, a);
            }
            out.push(')');
        }
    }
}

fn push_indent(out: &mut String, level: usize) {
    for _ in 0..level {
        out.push_str("    ");
    }
}

fn push_escaped_text(out: &mut String, s: &str) {
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '{' => out.push_str("{{"),
            '}' => out.push_str("}}"),
            c => out.push(c),
        }
    }
}

fn bin_prec(op: BinaryOp) -> u8 {
    match op {
        BinaryOp::Or => 1,
        BinaryOp::And => 2,
        BinaryOp::Eq | BinaryOp::NotEq => 3,
        BinaryOp::Lt | BinaryOp::LtEq | BinaryOp::Gt | BinaryOp::GtEq => 4,
        BinaryOp::Add | BinaryOp::Sub => 5,
        BinaryOp::Mul | BinaryOp::Div | BinaryOp::Rem => 6,
    }
}

fn bin_str(op: BinaryOp) -> &'static str {
    match op {
        BinaryOp::Or => "||",
        BinaryOp::And => "&&",
        BinaryOp::Eq => "==",
        BinaryOp::NotEq => "!=",
        BinaryOp::Lt => "<",
        BinaryOp::LtEq => "<=",
        BinaryOp::Gt => ">",
        BinaryOp::GtEq => ">=",
        BinaryOp::Add => "+",
        BinaryOp::Sub => "-",
        BinaryOp::Mul => "*",
        BinaryOp::Div => "/",
        BinaryOp::Rem => "%",
    }
}
