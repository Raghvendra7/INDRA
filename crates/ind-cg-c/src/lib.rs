//! C11 code generator for IND-RA Core 0.

pub mod mir;
pub use mir::emit_c_mir;

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;

use ind_syntax::ast::*;
use ind_types::Type;

pub fn emit_c(program: &Program) -> Result<String, String> {
    let mut cg = Codegen::new();
    cg.collect_items(program);
    cg.generate(program)
}

struct Codegen {
    structs: HashMap<String, Vec<(String, Type)>>,
    enums: HashMap<String, Vec<(String, Vec<Type>)>>,
    functions: HashMap<String, (Vec<Type>, Type)>,
    option_types: BTreeMap<String, Type>,
    result_types: BTreeMap<String, (Type, Type)>,
    scopes: Vec<HashMap<String, Type>>,
    current_ret: Type,
    tmp_counter: usize,
}

impl Codegen {
    fn new() -> Self {
        Self {
            structs: HashMap::new(),
            enums: HashMap::new(),
            functions: HashMap::new(),
            option_types: BTreeMap::new(),
            result_types: BTreeMap::new(),
            scopes: vec![HashMap::new()],
            current_ret: Type::Unit,
            tmp_counter: 0,
        }
    }

    fn fresh(&mut self, prefix: &str) -> String {
        self.tmp_counter += 1;
        format!("_ind_{prefix}_{}", self.tmp_counter)
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn define(&mut self, name: String, ty: Type) {
        if let Some(top) = self.scopes.last_mut() {
            top.insert(name, ty);
        }
    }

    fn lookup(&self, name: &str) -> Option<&Type> {
        for s in self.scopes.iter().rev() {
            if let Some(t) = s.get(name) {
                return Some(t);
            }
        }
        None
    }

    fn resolve_type(&mut self, te: &TypeExpr) -> Type {
        match te {
            TypeExpr::Unit(_) | TypeExpr::Fn { .. } => Type::Unit,
            TypeExpr::Named { name, args, .. } => match name.as_str() {
                "Int" => Type::Int,
                "Float" => Type::Float,
                "Bool" => Type::Bool,
                "String" => Type::String,
                "List" if args.len() == 1 => Type::List(Box::new(self.resolve_type(&args[0]))),
                "Option" if args.len() == 1 => {
                    let inner = self.resolve_type(&args[0]);
                    let ty = Type::Option(Box::new(inner.clone()));
                    self.option_types.insert(mangle_type(&ty), inner);
                    ty
                }
                "Result" if args.len() == 2 => {
                    let ok = self.resolve_type(&args[0]);
                    let err = self.resolve_type(&args[1]);
                    let ty = Type::Result(Box::new(ok.clone()), Box::new(err.clone()));
                    self.result_types.insert(mangle_type(&ty), (ok, err));
                    ty
                }
                _ if self.structs.contains_key(name) => Type::Struct(name.clone()),
                _ if self.enums.contains_key(name) => Type::Enum(name.clone()),
                _ => Type::Unknown,
            },
        }
    }

    fn collect_items(&mut self, program: &Program) {
        for item in &program.items {
            match item {
                Item::Struct(s) => {
                    self.structs.insert(s.name.clone(), Vec::new());
                }
                Item::Enum(e) => {
                    self.enums.insert(e.name.clone(), Vec::new());
                }
                Item::Fn(_) | Item::Import(_) | Item::Impl(_) | Item::Trait(_) => {}
            }
        }
        for item in &program.items {
            match item {
                Item::Struct(s) => {
                    let fields = s
                        .fields
                        .iter()
                        .map(|f| (f.name.clone(), self.resolve_type(&f.ty)))
                        .collect();
                    self.structs.insert(s.name.clone(), fields);
                }
                Item::Enum(e) => {
                    let variants = e
                        .variants
                        .iter()
                        .map(|v| {
                            let ps = v.payload.iter().map(|t| self.resolve_type(t)).collect();
                            (v.name.clone(), ps)
                        })
                        .collect();
                    self.enums.insert(e.name.clone(), variants);
                }
                Item::Fn(f) => {
                    let params = f.params.iter().map(|p| self.resolve_type(&p.ty)).collect();
                    let ret = f
                        .ret_type
                        .as_ref()
                        .map(|t| self.resolve_type(t))
                        .unwrap_or(Type::Unit);
                    self.functions.insert(f.name.clone(), (params, ret));
                }
                Item::Import(_) | Item::Impl(_) | Item::Trait(_) => {}
            }
        }
    }

    fn c_field_type(&self, ty: &Type) -> String {
        match ty {
            Type::Unit => "int".to_string(),
            _ => self.c_type(ty),
        }
    }

    fn c_type(&self, ty: &Type) -> String {
        match ty {
            Type::Int => "int64_t".to_string(),
            Type::Float => "double".to_string(),
            Type::Bool => "bool".to_string(),
            Type::String => "IndStr".to_string(),
            Type::Unit => "void".to_string(),
            Type::List(_) => "IndList".to_string(),
            Type::Map(_, _) => "IndMap".to_string(),
            Type::Option(_) | Type::Result(_, _) => mangle_type(ty),
            Type::Struct(n) => format!("IndStruct_{n}"),
            Type::Enum(n) => format!("IndEnum_{n}"),
            Type::Unknown
            | Type::GenericStruct(_, _)
            | Type::GenericEnum(_, _)
            | Type::Param(_)
            | Type::Task(_)
            | Type::Channel(_)
            | Type::Set(_)
            | Type::TcpListener
            | Type::TcpStream
            | Type::Fn(_, _) => "int64_t".to_string(),
        }
    }

    fn generate(&mut self, program: &Program) -> Result<String, String> {
        let mut out = String::new();
        out.push_str(C_RUNTIME);

        // Emit structs
        for item in &program.items {
            if let Item::Struct(s) = item {
                let fields = self.structs.get(&s.name).cloned().unwrap_or_default();
                let _ = writeln!(out, "typedef struct {{");
                for (fname, fty) in &fields {
                    let _ = writeln!(out, "    {} {fname};", self.c_type(fty));
                }
                let _ = writeln!(out, "}} IndStruct_{};", s.name);
            }
        }

        // Emit user enums
        for item in &program.items {
            if let Item::Enum(e) = item {
                let variants = self.enums.get(&e.name).cloned().unwrap_or_default();
                let _ = writeln!(out, "typedef struct {{");
                let _ = writeln!(out, "    int tag;");
                let has_payload = variants.iter().any(|(_, ps)| !ps.is_empty());
                if has_payload {
                    let _ = writeln!(out, "    union {{");
                    for (vname, ps) in &variants {
                        if !ps.is_empty() {
                            let _ = writeln!(out, "        struct {{");
                            for (i, pty) in ps.iter().enumerate() {
                                let _ = writeln!(out, "            {} f{i};", self.c_type(pty));
                            }
                            let _ = writeln!(out, "        }} {vname};");
                        }
                    }
                    let _ = writeln!(out, "    }} data;");
                }
                let _ = writeln!(out, "}} IndEnum_{};", e.name);
            }
        }

        // Generate function definitions first so all Option/Result monomorphizations are collected
        let mut fn_out = String::new();
        for item in &program.items {
            if let Item::Fn(f) = item {
                self.emit_fn(&mut fn_out, f)?;
            }
        }

        // Emit monomorphized Option<T> and Result<T, E>
        let opts: Vec<(String, Type)> = self
            .option_types
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (mangled, inner) in opts {
            let _ = writeln!(
                out,
                "typedef struct {{ int tag; {} val; }} {mangled};",
                self.c_field_type(&inner)
            );
        }
        let ress: Vec<(String, (Type, Type))> = self
            .result_types
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (mangled, (ok, err)) in ress {
            let _ = writeln!(
                out,
                "typedef struct {{ int tag; {} ok; {} err; }} {mangled};",
                self.c_field_type(&ok),
                self.c_field_type(&err)
            );
        }

        // Forward declarations
        for item in &program.items {
            if let Item::Fn(f) = item {
                let (params, ret) = self
                    .functions
                    .get(&f.name)
                    .cloned()
                    .unwrap_or_else(|| (Vec::new(), Type::Unit));
                let cname = c_fn_name(&f.name);
                let ret_str = self.c_type(&ret);
                let params_str = if params.is_empty() {
                    "void".to_string()
                } else {
                    f.params
                        .iter()
                        .zip(params.iter())
                        .map(|(p, t)| format!("{} {}", self.c_type(t), c_ident(&p.name)))
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                let _ = writeln!(out, "static {ret_str} {cname}({params_str});");
            }
        }
        out.push('\n');
        out.push_str(&fn_out);

        out.push_str(
            "int main(int argc, char** argv) {\n    g_argc = argc;\n    g_argv = argv;\n    ind_fn_main();\n    return 0;\n}\n",
        );
        Ok(out)
    }

    fn emit_fn(&mut self, out: &mut String, f: &FnDef) -> Result<(), String> {
        let (params, ret) = self
            .functions
            .get(&f.name)
            .cloned()
            .unwrap_or_else(|| (Vec::new(), Type::Unit));
        self.current_ret = ret.clone();
        let cname = c_fn_name(&f.name);
        let ret_str = self.c_type(&ret);
        let params_str = if params.is_empty() {
            "void".to_string()
        } else {
            f.params
                .iter()
                .zip(params.iter())
                .map(|(p, t)| format!("{} {}", self.c_type(t), c_ident(&p.name)))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let _ = writeln!(out, "static {ret_str} {cname}({params_str}) {{");

        self.push_scope();
        for (p, t) in f.params.iter().zip(params.iter()) {
            self.define(p.name.clone(), t.clone());
        }
        let expected = if ret == Type::Unit { None } else { Some(&ret) };
        let (val_expr, _) = self.emit_block(out, &f.body, expected, "    ")?;
        if ret != Type::Unit {
            if let Some(expr) = val_expr {
                let _ = writeln!(out, "    return {expr};");
            }
        }
        self.pop_scope();
        let _ = writeln!(out, "}}\n");
        Ok(())
    }

    fn emit_block(
        &mut self,
        out: &mut String,
        block: &Block,
        expected: Option<&Type>,
        indent: &str,
    ) -> Result<(Option<String>, Type), String> {
        self.push_scope();
        for stmt in &block.stmts {
            self.emit_stmt(out, stmt, indent)?;
        }
        let res = if let Some(tail) = &block.tail {
            let (expr, ty) = self.emit_expr(out, tail, expected, indent)?;
            (Some(expr), ty)
        } else {
            (None, Type::Unit)
        };
        self.pop_scope();
        Ok(res)
    }

    fn emit_stmt(&mut self, out: &mut String, stmt: &Stmt, indent: &str) -> Result<(), String> {
        match stmt {
            Stmt::Let {
                name, ty, value, ..
            } => {
                let ann_ty = ty.as_ref().map(|t| self.resolve_type(t));
                let (expr_str, val_ty) = self.emit_expr(out, value, ann_ty.as_ref(), indent)?;
                let final_ty = ann_ty.unwrap_or(val_ty);
                let cty = self.c_type(&final_ty);
                let cname = c_ident(name);
                let _ = writeln!(out, "{indent}{cty} {cname} = {expr_str};");
                self.define(name.clone(), final_ty);
            }
            Stmt::Assign { name, value, .. } => {
                let expected = self.lookup(name).cloned();
                let (expr_str, _) = self.emit_expr(out, value, expected.as_ref(), indent)?;
                let cname = c_ident(name);
                let _ = writeln!(out, "{indent}{cname} = {expr_str};");
            }
            Stmt::Return { value, .. } => {
                if let Some(v) = value {
                    let expected = self.current_ret.clone();
                    let (expr_str, _) = self.emit_expr(out, v, Some(&expected), indent)?;
                    let _ = writeln!(out, "{indent}return {expr_str};");
                } else {
                    let _ = writeln!(out, "{indent}return;");
                }
            }
            Stmt::Break(_) => {
                let _ = writeln!(out, "{indent}break;");
            }
            Stmt::Continue(_) => {
                let _ = writeln!(out, "{indent}continue;");
            }
            Stmt::Defer(_) | Stmt::LetStruct { .. } => {}
            Stmt::While { cond, body, .. } => {
                let _ = writeln!(out, "{indent}while (1) {{");
                let inner_indent = format!("{indent}    ");
                let (c_str, _) = self.emit_expr(out, cond, Some(&Type::Bool), &inner_indent)?;
                let _ = writeln!(out, "{inner_indent}if (!({c_str})) break;");
                let _ = self.emit_block(out, body, None, &inner_indent)?;
                let _ = writeln!(out, "{indent}}}");
            }
            Stmt::Loop { body, .. } => {
                let _ = writeln!(out, "{indent}while (1) {{");
                let inner_indent = format!("{indent}    ");
                let _ = self.emit_block(out, body, None, &inner_indent)?;
                let _ = writeln!(out, "{indent}}}");
            }
            Stmt::For {
                var, iter, body, ..
            } => {
                let inner_indent = format!("{indent}    ");
                match iter {
                    ForIter::Range { start, end } => {
                        let (s_str, _) = self.emit_expr(out, start, Some(&Type::Int), indent)?;
                        let (e_str, _) = self.emit_expr(out, end, Some(&Type::Int), indent)?;
                        let end_var = self.fresh("end");
                        let cname = c_ident(var);
                        let _ = writeln!(out, "{indent}int64_t {end_var} = {e_str};");
                        let _ = writeln!(
                            out,
                            "{indent}for (int64_t {cname} = {s_str}; {cname} < {end_var}; {cname}++) {{"
                        );
                        self.push_scope();
                        self.define(var.clone(), Type::Int);
                        let _ = self.emit_block(out, body, None, &inner_indent)?;
                        self.pop_scope();
                        let _ = writeln!(out, "{indent}}}");
                    }
                    ForIter::Expr(expr) => {
                        let (l_str, l_ty) = self.emit_expr(out, expr, None, indent)?;
                        let elem_ty = match l_ty {
                            Type::List(inner) => *inner,
                            _ => Type::Int,
                        };
                        let list_var = self.fresh("list");
                        let idx_var = self.fresh("idx");
                        let cname = c_ident(var);
                        let ecty = self.c_type(&elem_ty);
                        let _ = writeln!(out, "{indent}IndList {list_var} = {l_str};");
                        let _ = writeln!(
                            out,
                            "{indent}for (size_t {idx_var} = 0; {idx_var} < {list_var}->len; {idx_var}++) {{"
                        );
                        let _ = writeln!(
                            out,
                            "{inner_indent}{ecty} {cname} = *({ecty}*)({list_var}->data + {idx_var} * sizeof({ecty}));"
                        );
                        self.push_scope();
                        self.define(var.clone(), elem_ty);
                        let _ = self.emit_block(out, body, None, &inner_indent)?;
                        self.pop_scope();
                        let _ = writeln!(out, "{indent}}}");
                    }
                }
            }
            Stmt::Expr(e) => {
                let (expr_str, ty) = self.emit_expr(out, e, None, indent)?;
                if ty != Type::Unit && !expr_str.is_empty() {
                    let _ = writeln!(out, "{indent}(void)({expr_str});");
                }
            }
        }
        Ok(())
    }

    fn emit_expr(
        &mut self,
        out: &mut String,
        expr: &Expr,
        expected: Option<&Type>,
        indent: &str,
    ) -> Result<(String, Type), String> {
        match expr {
            Expr::Int(n, _) => Ok((format!("((int64_t){n}LL)"), Type::Int)),
            Expr::Float(x, _) => Ok((format!("{x:?}"), Type::Float)),
            Expr::Bool(b, _) => Ok((if *b { "true" } else { "false" }.to_string(), Type::Bool)),
            Expr::Ident(name, _) => {
                if let Some(ty) = self.lookup(name) {
                    return Ok((c_ident(name), ty.clone()));
                }
                if name == "None" {
                    let opt_ty = expected
                        .cloned()
                        .unwrap_or(Type::Option(Box::new(Type::Int)));
                    let cty = self.c_type(&opt_ty);
                    return Ok((format!("(({cty}){{ .tag = 0 }})"), opt_ty));
                }
                Err(format!("unknown identifier `{name}` in C codegen"))
            }
            Expr::String(parts, _) => {
                if parts.is_empty() {
                    return Ok(("ind_str_lit(\"\")".to_string(), Type::String));
                }
                let mut acc: Option<String> = None;
                for part in parts {
                    let piece = match part {
                        ExprStringPart::Text(t) => format!("ind_str_lit(\"{}\")", escape_c_str(t)),
                        ExprStringPart::Expr(e) => {
                            let (e_str, e_ty) = self.emit_expr(out, e, None, indent)?;
                            match e_ty {
                                Type::Int => format!("ind_fmt_int({e_str})"),
                                Type::Float => format!("ind_fmt_float({e_str})"),
                                Type::Bool => format!("ind_fmt_bool({e_str})"),
                                Type::String => e_str,
                                _ => return Err(format!("cannot interpolate type `{e_ty}`")),
                            }
                        }
                    };
                    acc = Some(match acc {
                        None => piece,
                        Some(prev) => format!("ind_str_cat({prev}, {piece})"),
                    });
                }
                Ok((
                    acc.unwrap_or_else(|| "ind_str_lit(\"\")".to_string()),
                    Type::String,
                ))
            }
            Expr::List(items, _) => {
                let mut elem_ty = match expected {
                    Some(Type::List(inner)) => (**inner).clone(),
                    _ => Type::Unknown,
                };
                let mut rendered = Vec::with_capacity(items.len());
                for item in items {
                    let hint = if elem_ty == Type::Unknown {
                        None
                    } else {
                        Some(&elem_ty)
                    };
                    let (s, t) = self.emit_expr(out, item, hint, indent)?;
                    if elem_ty == Type::Unknown {
                        elem_ty = t;
                    }
                    rendered.push(s);
                }
                if elem_ty == Type::Unknown {
                    elem_ty = Type::Int;
                }
                let ecty = self.c_type(&elem_ty);
                let lvar = self.fresh("list");
                let _ = writeln!(
                    out,
                    "{indent}IndList {lvar} = ind_list_new(sizeof({ecty}));"
                );
                for r in rendered {
                    let evar = self.fresh("elem");
                    let _ = writeln!(out, "{indent}{ecty} {evar} = {r};");
                    let _ = writeln!(out, "{indent}ind_list_push({lvar}, &{evar});");
                }
                Ok((lvar, Type::List(Box::new(elem_ty))))
            }
            Expr::StructLit { name, fields, .. } => {
                let sfields = self.structs.get(name).cloned().unwrap_or_default();
                let mut parts = Vec::new();
                for (fname, fexpr) in fields {
                    let fty = sfields
                        .iter()
                        .find(|(n, _)| n == fname)
                        .map(|(_, t)| t.clone());
                    let (val_str, _) = self.emit_expr(out, fexpr, fty.as_ref(), indent)?;
                    parts.push(format!(".{fname} = {val_str}"));
                }
                let ty = Type::Struct(name.clone());
                let cty = self.c_type(&ty);
                Ok((format!("(({cty}){{ {} }})", parts.join(", ")), ty))
            }
            Expr::Field { base, name, .. } => {
                if let Expr::Ident(enum_name, _) = base.as_ref() {
                    if let Some(variants) = self.enums.get(enum_name).cloned() {
                        let tag = variants.iter().position(|(vn, _)| vn == name).unwrap_or(0);
                        let ty = Type::Enum(enum_name.clone());
                        let cty = self.c_type(&ty);
                        return Ok((format!("(({cty}){{ .tag = {tag} }})"), ty));
                    }
                }
                let (b_str, b_ty) = self.emit_expr(out, base, None, indent)?;
                if let Type::Struct(sname) = b_ty {
                    let fty = self
                        .structs
                        .get(&sname)
                        .and_then(|fs| fs.iter().find(|(n, _)| n == name))
                        .map(|(_, t)| t.clone())
                        .unwrap_or(Type::Unknown);
                    return Ok((format!("({b_str}).{name}"), fty));
                }
                Err("field access on non-struct in C codegen".to_string())
            }
            Expr::Index { base, index, .. } => {
                let (b_str, b_ty) = self.emit_expr(out, base, None, indent)?;
                let (i_str, _) = self.emit_expr(out, index, Some(&Type::Int), indent)?;
                let elem_ty = match b_ty {
                    Type::List(inner) => *inner,
                    _ => Type::Int,
                };
                let ecty = self.c_type(&elem_ty);
                Ok((
                    format!("(*({ecty}*)ind_list_get_ptr({b_str}, {i_str}))"),
                    elem_ty,
                ))
            }
            Expr::Try { expr, .. } => {
                let res_ty = self.current_ret.clone();
                let (val_str, val_ty) = self.emit_expr(out, expr, Some(&res_ty), indent)?;
                let ok_ty = match &val_ty {
                    Type::Result(ok, _) => (**ok).clone(),
                    _ => Type::Unknown,
                };
                let rvar = self.fresh("try");
                let rcty = self.c_type(&val_ty);
                let _ = writeln!(out, "{indent}{rcty} {rvar} = {val_str};");
                let ret_cty = self.c_type(&self.current_ret);
                let _ = writeln!(
                    out,
                    "{indent}if ({rvar}.tag != 0) return (({ret_cty}){{ .tag = 1, .err = {rvar}.err }});"
                );
                Ok((format!("{rvar}.ok"), ok_ty))
            }
            Expr::Unary { op, expr, .. } => {
                let (e_str, ty) = self.emit_expr(out, expr, expected, indent)?;
                match op {
                    UnaryOp::Neg => {
                        if ty == Type::Float {
                            Ok((format!("(-({e_str}))"), Type::Float))
                        } else {
                            Ok((format!("ind_neg({e_str})"), Type::Int))
                        }
                    }
                    UnaryOp::Not => Ok((format!("(!({e_str}))"), Type::Bool)),
                }
            }
            Expr::Binary {
                op, left, right, ..
            } => {
                if *op == BinaryOp::And || *op == BinaryOp::Or {
                    let res = self.fresh("bool");
                    let (l_str, _) = self.emit_expr(out, left, Some(&Type::Bool), indent)?;
                    let _ = writeln!(out, "{indent}bool {res} = {l_str};");
                    if *op == BinaryOp::And {
                        let _ = writeln!(out, "{indent}if ({res}) {{");
                    } else {
                        let _ = writeln!(out, "{indent}if (!{res}) {{");
                    }
                    let inner_indent = format!("{indent}    ");
                    let (r_str, _) =
                        self.emit_expr(out, right, Some(&Type::Bool), &inner_indent)?;
                    let _ = writeln!(out, "{inner_indent}{res} = {r_str};");
                    let _ = writeln!(out, "{indent}}}");
                    return Ok((res, Type::Bool));
                }

                let (l_str, l_ty) = self.emit_expr(out, left, None, indent)?;
                let (r_str, _) = self.emit_expr(out, right, Some(&l_ty), indent)?;
                let (expr_str, res_ty) = match (op, &l_ty) {
                    (BinaryOp::Add, Type::Int) => (format!("ind_add({l_str}, {r_str})"), Type::Int),
                    (BinaryOp::Sub, Type::Int) => (format!("ind_sub({l_str}, {r_str})"), Type::Int),
                    (BinaryOp::Mul, Type::Int) => (format!("ind_mul({l_str}, {r_str})"), Type::Int),
                    (BinaryOp::Div, Type::Int) => (format!("ind_div({l_str}, {r_str})"), Type::Int),
                    (BinaryOp::Rem, Type::Int) => (format!("ind_rem({l_str}, {r_str})"), Type::Int),
                    (BinaryOp::Add, Type::String) => {
                        (format!("ind_str_cat({l_str}, {r_str})"), Type::String)
                    }
                    (BinaryOp::Eq, Type::String) => {
                        (format!("ind_str_eq({l_str}, {r_str})"), Type::Bool)
                    }
                    (BinaryOp::NotEq, Type::String) => {
                        (format!("(!ind_str_eq({l_str}, {r_str}))"), Type::Bool)
                    }
                    (BinaryOp::Lt, _) => (format!("(({l_str}) < ({r_str}))"), Type::Bool),
                    (BinaryOp::LtEq, _) => (format!("(({l_str}) <= ({r_str}))"), Type::Bool),
                    (BinaryOp::Gt, _) => (format!("(({l_str}) > ({r_str}))"), Type::Bool),
                    (BinaryOp::GtEq, _) => (format!("(({l_str}) >= ({r_str}))"), Type::Bool),
                    (BinaryOp::Eq, _) => (format!("(({l_str}) == ({r_str}))"), Type::Bool),
                    (BinaryOp::NotEq, _) => (format!("(({l_str}) != ({r_str}))"), Type::Bool),
                    _ => (format!("(({l_str}) + ({r_str}))"), l_ty),
                };
                Ok((expr_str, res_ty))
            }
            Expr::Call { callee, args, .. } => self.emit_call(out, callee, args, expected, indent),
            Expr::Block(b) => {
                let (val, ty) = self.emit_block(out, b, expected, indent)?;
                Ok((val.unwrap_or_default(), ty))
            }
            Expr::If {
                cond,
                then_branch,
                else_branch,
                ..
            } => {
                let (c_str, _) = self.emit_expr(out, cond, Some(&Type::Bool), indent)?;
                if let Some(eb) = else_branch {
                    let inner_indent = format!("{indent}    ");
                    let mut then_buf = String::new();
                    let (t_expr, t_ty) =
                        self.emit_block(&mut then_buf, then_branch, expected, &inner_indent)?;
                    let res_ty = expected.cloned().unwrap_or(t_ty);
                    if res_ty == Type::Unit {
                        let _ = writeln!(out, "{indent}if ({c_str}) {{");
                        out.push_str(&then_buf);
                        let _ = writeln!(out, "{indent}}} else {{");
                        let _ = self.emit_expr(out, eb, None, &inner_indent)?;
                        let _ = writeln!(out, "{indent}}}");
                        Ok((String::new(), Type::Unit))
                    } else {
                        let tmp = self.fresh("if");
                        let cty = self.c_type(&res_ty);
                        let _ = writeln!(out, "{indent}{cty} {tmp};");
                        let _ = writeln!(out, "{indent}if ({c_str}) {{");
                        out.push_str(&then_buf);
                        if let Some(te) = t_expr {
                            let _ = writeln!(out, "{inner_indent}{tmp} = {te};");
                        }
                        let _ = writeln!(out, "{indent}}} else {{");
                        let (e_expr, _) = self.emit_expr(out, eb, Some(&res_ty), &inner_indent)?;
                        if !e_expr.is_empty() {
                            let _ = writeln!(out, "{inner_indent}{tmp} = {e_expr};");
                        }
                        let _ = writeln!(out, "{indent}}}");
                        Ok((tmp, res_ty))
                    }
                } else {
                    let _ = writeln!(out, "{indent}if ({c_str}) {{");
                    let inner_indent = format!("{indent}    ");
                    let _ = self.emit_block(out, then_branch, None, &inner_indent)?;
                    let _ = writeln!(out, "{indent}}}");
                    Ok((String::new(), Type::Unit))
                }
            }
            Expr::Match {
                scrutinee, arms, ..
            } => self.emit_match(out, scrutinee, arms, expected, indent),
            Expr::Lambda { .. } => Err("lambdas require MIR backend".to_string()),
        }
    }

    fn emit_call(
        &mut self,
        out: &mut String,
        callee: &Expr,
        args: &[Expr],
        expected: Option<&Type>,
        indent: &str,
    ) -> Result<(String, Type), String> {
        match callee {
            Expr::Ident(name, _) => match name.as_str() {
                "print" => {
                    let (a_str, a_ty) = self.emit_expr(out, &args[0], None, indent)?;
                    match a_ty {
                        Type::Int => {
                            let _ =
                                writeln!(out, "{indent}printf(\"%lld\\n\", (long long){a_str});");
                        }
                        Type::Float => {
                            let _ = writeln!(out, "{indent}printf(\"%g\\n\", {a_str});");
                        }
                        Type::Bool => {
                            let _ = writeln!(
                                out,
                                "{indent}printf(\"%s\\n\", ({a_str}) ? \"true\" : \"false\");"
                            );
                        }
                        Type::String => {
                            let _ = writeln!(out, "{indent}printf(\"%s\\n\", ({a_str})->data);");
                        }
                        _ => return Err(format!("cannot print type `{a_ty}`")),
                    }
                    Ok((String::new(), Type::Unit))
                }
                "panic" => {
                    let (a_str, _) = self.emit_expr(out, &args[0], Some(&Type::String), indent)?;
                    let _ = writeln!(out, "{indent}ind_panic(({a_str})->data);");
                    Ok((String::new(), Type::Unit))
                }
                "args" => Ok(("ind_args()".to_string(), Type::List(Box::new(Type::String)))),
                "read_stdin" => {
                    let res_ty = Type::Result(Box::new(Type::String), Box::new(Type::String));
                    self.result_types
                        .insert(mangle_type(&res_ty), (Type::String, Type::String));
                    let rvar = self.fresh("stdin");
                    let cty = self.c_type(&res_ty);
                    let _ = writeln!(out, "{indent}{cty} {rvar};");
                    let _ = writeln!(out, "{indent}IndStr {rvar}_err = NULL;");
                    let _ = writeln!(
                        out,
                        "{indent}IndStr {rvar}_ok = ind_read_all_fp(stdin, &{rvar}_err);"
                    );
                    let _ = writeln!(
                        out,
                        "{indent}if ({rvar}_ok) {{ {rvar}.tag = 0; {rvar}.ok = {rvar}_ok; }} else {{ {rvar}.tag = 1; {rvar}.err = {rvar}_err; }}"
                    );
                    Ok((rvar, res_ty))
                }
                "read_file" => {
                    let (p_str, _) = self.emit_expr(out, &args[0], Some(&Type::String), indent)?;
                    let res_ty = Type::Result(Box::new(Type::String), Box::new(Type::String));
                    self.result_types
                        .insert(mangle_type(&res_ty), (Type::String, Type::String));
                    let rvar = self.fresh("rf");
                    let cty = self.c_type(&res_ty);
                    let _ = writeln!(out, "{indent}{cty} {rvar};");
                    let _ = writeln!(out, "{indent}IndStr {rvar}_err = NULL;");
                    let _ = writeln!(
                        out,
                        "{indent}IndStr {rvar}_ok = ind_read_file({p_str}, &{rvar}_err);"
                    );
                    let _ = writeln!(
                        out,
                        "{indent}if ({rvar}_ok) {{ {rvar}.tag = 0; {rvar}.ok = {rvar}_ok; }} else {{ {rvar}.tag = 1; {rvar}.err = {rvar}_err; }}"
                    );
                    Ok((rvar, res_ty))
                }
                "write_file" => {
                    let (p_str, _) = self.emit_expr(out, &args[0], Some(&Type::String), indent)?;
                    let (c_str, _) = self.emit_expr(out, &args[1], Some(&Type::String), indent)?;
                    let res_ty = Type::Result(Box::new(Type::Unit), Box::new(Type::String));
                    self.result_types
                        .insert(mangle_type(&res_ty), (Type::Unit, Type::String));
                    let rvar = self.fresh("wf");
                    let cty = self.c_type(&res_ty);
                    let _ = writeln!(out, "{indent}{cty} {rvar};");
                    let _ = writeln!(out, "{indent}IndStr {rvar}_err = NULL;");
                    let _ = writeln!(
                        out,
                        "{indent}if (ind_write_file({p_str}, {c_str}, &{rvar}_err)) {{ {rvar}.tag = 0; {rvar}.ok = 0; }} else {{ {rvar}.tag = 1; {rvar}.err = {rvar}_err; }}"
                    );
                    Ok((rvar, res_ty))
                }
                "Some" => {
                    let inner_hint = match expected {
                        Some(Type::Option(inner)) => Some((**inner).clone()),
                        _ => None,
                    };
                    let (a_str, a_ty) =
                        self.emit_expr(out, &args[0], inner_hint.as_ref(), indent)?;
                    let opt_ty = Type::Option(Box::new(a_ty.clone()));
                    self.option_types.insert(mangle_type(&opt_ty), a_ty);
                    let cty = self.c_type(&opt_ty);
                    Ok((format!("(({cty}){{ .tag = 1, .val = {a_str} }})"), opt_ty))
                }
                "Ok" => {
                    let (ok_hint, err_hint) = match expected {
                        Some(Type::Result(ok, err)) => (Some((**ok).clone()), (**err).clone()),
                        _ => (None, Type::String),
                    };
                    let (a_str, ok_ty) = self.emit_expr(out, &args[0], ok_hint.as_ref(), indent)?;
                    let res_ty = Type::Result(Box::new(ok_ty.clone()), Box::new(err_hint.clone()));
                    self.result_types
                        .insert(mangle_type(&res_ty), (ok_ty, err_hint));
                    let cty = self.c_type(&res_ty);
                    Ok((format!("(({cty}){{ .tag = 0, .ok = {a_str} }})"), res_ty))
                }
                "Err" => {
                    let (ok_hint, err_hint) = match expected {
                        Some(Type::Result(ok, err)) => ((**ok).clone(), Some((**err).clone())),
                        _ => (Type::Int, None),
                    };
                    let (a_str, err_ty) =
                        self.emit_expr(out, &args[0], err_hint.as_ref(), indent)?;
                    let res_ty = Type::Result(Box::new(ok_hint.clone()), Box::new(err_ty.clone()));
                    self.result_types
                        .insert(mangle_type(&res_ty), (ok_hint, err_ty));
                    let cty = self.c_type(&res_ty);
                    Ok((format!("(({cty}){{ .tag = 1, .err = {a_str} }})"), res_ty))
                }
                _ => {
                    let (param_tys, ret_ty) = self
                        .functions
                        .get(name)
                        .cloned()
                        .ok_or_else(|| format!("unknown function `{name}`"))?;
                    let mut rendered_args = Vec::with_capacity(args.len());
                    for (i, arg) in args.iter().enumerate() {
                        let (s, _) = self.emit_expr(out, arg, param_tys.get(i), indent)?;
                        rendered_args.push(s);
                    }
                    let call = format!("{}({})", c_fn_name(name), rendered_args.join(", "));
                    if ret_ty == Type::Unit {
                        let _ = writeln!(out, "{indent}{call};");
                        Ok((String::new(), Type::Unit))
                    } else {
                        Ok((call, ret_ty))
                    }
                }
            },
            Expr::Field { base, name, .. } => {
                if let Expr::Ident(enum_name, _) = base.as_ref() {
                    if let Some(variants) = self.enums.get(enum_name).cloned() {
                        let (tag, (_, ps)) = variants
                            .iter()
                            .enumerate()
                            .find(|(_, (vn, _))| vn == name)
                            .ok_or_else(|| format!("unknown variant `{enum_name}.{name}`"))?;
                        let mut rendered = Vec::with_capacity(args.len());
                        for (i, arg) in args.iter().enumerate() {
                            let (s, _) = self.emit_expr(out, arg, ps.get(i), indent)?;
                            rendered.push(format!(".f{i} = {s}"));
                        }
                        let ty = Type::Enum(enum_name.clone());
                        let cty = self.c_type(&ty);
                        return Ok((
                            format!(
                                "(({cty}){{ .tag = {tag}, .data.{name} = {{ {} }} }})",
                                rendered.join(", ")
                            ),
                            ty,
                        ));
                    }
                }
                let (b_str, b_ty) = self.emit_expr(out, base, None, indent)?;
                match (b_ty, name.as_str()) {
                    (Type::List(_), "len") => Ok((format!("((int64_t)({b_str})->len)"), Type::Int)),
                    (Type::String, "len") => Ok((format!("((int64_t)({b_str})->len)"), Type::Int)),
                    (Type::String, "lines") => Ok((
                        format!("ind_str_lines({b_str})"),
                        Type::List(Box::new(Type::String)),
                    )),
                    (Type::String, "contains") => {
                        let (sub_str, _) =
                            self.emit_expr(out, &args[0], Some(&Type::String), indent)?;
                        Ok((format!("ind_str_contains({b_str}, {sub_str})"), Type::Bool))
                    }
                    (Type::List(inner), "push") => {
                        let (a_str, _) = self.emit_expr(out, &args[0], Some(&inner), indent)?;
                        let ecty = self.c_type(&inner);
                        let evar = self.fresh("push");
                        let _ = writeln!(out, "{indent}{ecty} {evar} = {a_str};");
                        let _ = writeln!(out, "{indent}ind_list_push({b_str}, &{evar});");
                        Ok((String::new(), Type::Unit))
                    }
                    _ => Err(format!("unknown method `{name}` in C codegen")),
                }
            }
            _ => Err("unsupported call target in C codegen".to_string()),
        }
    }

    fn emit_match(
        &mut self,
        out: &mut String,
        scrutinee: &Expr,
        arms: &[MatchArm],
        expected: Option<&Type>,
        indent: &str,
    ) -> Result<(String, Type), String> {
        let (s_str, s_ty) = self.emit_expr(out, scrutinee, None, indent)?;
        let svar = self.fresh("match");
        let scty = self.c_type(&s_ty);
        let _ = writeln!(out, "{indent}{scty} {svar} = {s_str};");

        let res_ty = expected.cloned().unwrap_or(Type::Unit);
        let rvar = if res_ty == Type::Unit {
            None
        } else {
            let v = self.fresh("mres");
            let rcty = self.c_type(&res_ty);
            let _ = writeln!(out, "{indent}{rcty} {v};");
            Some(v)
        };

        for (i, arm) in arms.iter().enumerate() {
            let cond = self.pattern_cond(&svar, &s_ty, &arm.pattern);
            let kw = if i == 0 { "if" } else { "} else if" };
            let _ = writeln!(out, "{indent}{kw} ({cond}) {{");
            let inner_indent = format!("{indent}    ");
            self.push_scope();
            self.emit_pattern_bindings(out, &svar, &s_ty, &arm.pattern, &inner_indent);
            let (body_str, _) = self.emit_expr(out, &arm.body, expected, &inner_indent)?;
            if let Some(rv) = &rvar {
                if !body_str.is_empty() {
                    let _ = writeln!(out, "{inner_indent}{rv} = {body_str};");
                }
            }
            self.pop_scope();
        }
        let _ = writeln!(out, "{indent}}}");
        Ok((rvar.unwrap_or_default(), res_ty))
    }

    fn pattern_cond(&self, svar: &str, sty: &Type, pat: &Pattern) -> String {
        match pat {
            Pattern::Wildcard(_) => "1".to_string(),
            Pattern::Int(n, _) => format!("{svar} == ((int64_t){n}LL)"),
            Pattern::Bool(b, _) => {
                format!("{svar} == {}", if *b { "true" } else { "false" })
            }
            Pattern::String(s, _) => {
                format!("ind_str_eq({svar}, ind_str_lit(\"{}\"))", escape_c_str(s))
            }
            Pattern::Ident(name, _) => {
                match sty {
                    Type::Option(_) if name == "None" => format!("{svar}.tag == 0"),
                    Type::Enum(ename) => {
                        if let Some(pos) = self.enums.get(ename).and_then(|vs| {
                            vs.iter().position(|(vn, ps)| vn == name && ps.is_empty())
                        }) {
                            format!("{svar}.tag == {pos}")
                        } else {
                            "1".to_string()
                        }
                    }
                    _ => "1".to_string(),
                }
            }
            Pattern::Variant { name, .. } => match sty {
                Type::Option(_) if name == "Some" => format!("{svar}.tag == 1"),
                Type::Result(_, _) if name == "Ok" => format!("{svar}.tag == 0"),
                Type::Result(_, _) if name == "Err" => format!("{svar}.tag == 1"),
                Type::Enum(ename) => {
                    let pos = self
                        .enums
                        .get(ename)
                        .and_then(|vs| vs.iter().position(|(vn, _)| vn == name))
                        .unwrap_or(0);
                    format!("{svar}.tag == {pos}")
                }
                _ => "0".to_string(),
            },
        }
    }

    fn emit_pattern_bindings(
        &mut self,
        out: &mut String,
        svar: &str,
        sty: &Type,
        pat: &Pattern,
        indent: &str,
    ) {
        match pat {
            Pattern::Ident(name, _) => {
                let is_unit = match sty {
                    Type::Option(_) => name == "None",
                    Type::Enum(ename) => self
                        .enums
                        .get(ename)
                        .is_some_and(|vs| vs.iter().any(|(vn, ps)| vn == name && ps.is_empty())),
                    _ => false,
                };
                if !is_unit {
                    let cty = self.c_type(sty);
                    let cname = c_ident(name);
                    let _ = writeln!(out, "{indent}{cty} {cname} = {svar};");
                    self.define(name.clone(), sty.clone());
                }
            }
            Pattern::Variant { name, args, .. } => match sty {
                Type::Option(inner) if name == "Some" => {
                    if let Some(Pattern::Ident(bname, _)) = args.first() {
                        let cty = self.c_type(inner);
                        let cname = c_ident(bname);
                        let _ = writeln!(out, "{indent}{cty} {cname} = {svar}.val;");
                        self.define(bname.clone(), (**inner).clone());
                    }
                }
                Type::Result(ok, _) if name == "Ok" => {
                    if let Some(Pattern::Ident(bname, _)) = args.first() {
                        let cty = self.c_type(ok);
                        let cname = c_ident(bname);
                        let _ = writeln!(out, "{indent}{cty} {cname} = {svar}.ok;");
                        self.define(bname.clone(), (**ok).clone());
                    }
                }
                Type::Result(_, err) if name == "Err" => {
                    if let Some(Pattern::Ident(bname, _)) = args.first() {
                        let cty = self.c_type(err);
                        let cname = c_ident(bname);
                        let _ = writeln!(out, "{indent}{cty} {cname} = {svar}.err;");
                        self.define(bname.clone(), (**err).clone());
                    }
                }
                Type::Enum(ename) => {
                    if let Some(ps) = self
                        .enums
                        .get(ename)
                        .and_then(|vs| vs.iter().find(|(vn, _)| vn == name))
                        .map(|(_, ps)| ps.clone())
                    {
                        for (i, (sub_pat, pty)) in args.iter().zip(ps.iter()).enumerate() {
                            if let Pattern::Ident(bname, _) = sub_pat {
                                let cty = self.c_type(pty);
                                let cname = c_ident(bname);
                                let _ = writeln!(
                                    out,
                                    "{indent}{cty} {cname} = {svar}.data.{name}.f{i};"
                                );
                                self.define(bname.clone(), pty.clone());
                            }
                        }
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }
}

fn c_fn_name(name: &str) -> String {
    format!("ind_fn_{name}")
}

fn c_ident(name: &str) -> String {
    format!("v_{name}")
}

fn mangle_type(ty: &Type) -> String {
    match ty {
        Type::Int => "Int".to_string(),
        Type::Float => "Float".to_string(),
        Type::Bool => "Bool".to_string(),
        Type::String => "String".to_string(),
        Type::Unit => "Unit".to_string(),
        Type::List(t) => format!("List_{}", mangle_type(t)),
        Type::Map(k, v) => format!("Map_{}_{}", mangle_type(k), mangle_type(v)),
        Type::Set(t) => format!("Set_{}", mangle_type(t)),
        Type::Task(t) => format!("Task_{}", mangle_type(t)),
        Type::Channel(t) => format!("Channel_{}", mangle_type(t)),
        Type::TcpListener => "TcpListener".to_string(),
        Type::TcpStream => "TcpStream".to_string(),
        Type::Option(t) => format!("IndOpt_{}", mangle_type(t)),
        Type::Result(ok, err) => format!("IndRes_{}_{}", mangle_type(ok), mangle_type(err)),
        Type::Struct(n) | Type::Enum(n) => n.clone(),
        Type::Unknown
        | Type::GenericStruct(_, _)
        | Type::GenericEnum(_, _)
        | Type::Param(_)
        | Type::Fn(_, _) => "Unknown".to_string(),
    }
}

fn escape_c_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

const C_RUNTIME: &str = r#"#include <stdint.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <limits.h>

static void ind_panic(const char* msg) {
    fprintf(stderr, "panic: %s\n", msg);
    exit(101);
}

static int64_t ind_neg(int64_t a) {
    if (a == INT64_MIN) ind_panic("integer overflow");
    return -a;
}

static int64_t ind_add(int64_t a, int64_t b) {
    int64_t res;
    if (__builtin_add_overflow(a, b, &res)) ind_panic("integer overflow");
    return res;
}

static int64_t ind_sub(int64_t a, int64_t b) {
    int64_t res;
    if (__builtin_sub_overflow(a, b, &res)) ind_panic("integer overflow");
    return res;
}

static int64_t ind_mul(int64_t a, int64_t b) {
    int64_t res;
    if (__builtin_mul_overflow(a, b, &res)) ind_panic("integer overflow");
    return res;
}

static int64_t ind_div(int64_t a, int64_t b) {
    if (b == 0) ind_panic("division by zero");
    if (a == INT64_MIN && b == -1) ind_panic("integer overflow");
    return a / b;
}

static int64_t ind_rem(int64_t a, int64_t b) {
    if (b == 0) ind_panic("division by zero");
    if (a == INT64_MIN && b == -1) ind_panic("integer overflow");
    return a % b;
}

typedef struct {
    int64_t rc;
    size_t len;
    char data[];
} IndStrObj;

typedef IndStrObj* IndStr;

static IndStr ind_str_lit(const char* s) {
    size_t len = strlen(s);
    IndStr obj = (IndStr)malloc(sizeof(IndStrObj) + len + 1);
    if (!obj) ind_panic("out of memory");
    obj->rc = 1;
    obj->len = len;
    memcpy(obj->data, s, len + 1);
    return obj;
}

static IndStr ind_str_cat(IndStr a, IndStr b) {
    size_t len = a->len + b->len;
    IndStr obj = (IndStr)malloc(sizeof(IndStrObj) + len + 1);
    if (!obj) ind_panic("out of memory");
    obj->rc = 1;
    obj->len = len;
    memcpy(obj->data, a->data, a->len);
    memcpy(obj->data + a->len, b->data, b->len);
    obj->data[len] = '\0';
    return obj;
}

static bool ind_str_eq(IndStr a, IndStr b) {
    if (a->len != b->len) return false;
    return memcmp(a->data, b->data, a->len) == 0;
}

static IndStr ind_fmt_int(int64_t v) {
    char buf[32];
    snprintf(buf, sizeof(buf), "%lld", (long long)v);
    return ind_str_lit(buf);
}

static IndStr ind_fmt_float(double v) {
    char buf[64];
    snprintf(buf, sizeof(buf), "%g", v);
    return ind_str_lit(buf);
}

static IndStr ind_fmt_bool(bool v) {
    return ind_str_lit(v ? "true" : "false");
}

typedef struct {
    int64_t rc;
    size_t len;
    size_t cap;
    size_t elem_size;
    char* data;
} IndListObj;

typedef IndListObj* IndList;

static IndList ind_list_new(size_t elem_size) {
    IndList l = (IndList)malloc(sizeof(IndListObj));
    if (!l) ind_panic("out of memory");
    l->rc = 1;
    l->len = 0;
    l->cap = 4;
    l->elem_size = elem_size;
    l->data = (char*)malloc(l->cap * elem_size);
    if (!l->data) ind_panic("out of memory");
    return l;
}

static void ind_list_push(IndList l, const void* elem) {
    if (l->len == l->cap) {
        l->cap *= 2;
        l->data = (char*)realloc(l->data, l->cap * l->elem_size);
        if (!l->data) ind_panic("out of memory");
    }
    memcpy(l->data + l->len * l->elem_size, elem, l->elem_size);
    l->len++;
}

static void* ind_list_get_ptr(IndList l, int64_t idx) {
    if (idx < 0 || (size_t)idx >= l->len) {
        ind_panic("index out of bounds");
    }
    return l->data + (size_t)idx * l->elem_size;
}

static int g_argc = 0;
static char** g_argv = NULL;

static IndList ind_args(void) {
    IndList l = ind_list_new(sizeof(IndStr));
    for (int i = 1; i < g_argc; i++) {
        IndStr s = ind_str_lit(g_argv[i]);
        ind_list_push(l, &s);
    }
    return l;
}

static IndStr ind_str_slice(const char* p, size_t len) {
    IndStr obj = (IndStr)malloc(sizeof(IndStrObj) + len + 1);
    if (!obj) ind_panic("out of memory");
    obj->rc = 1;
    obj->len = len;
    memcpy(obj->data, p, len);
    obj->data[len] = '\0';
    return obj;
}

static IndList ind_str_lines(IndStr s) {
    IndList l = ind_list_new(sizeof(IndStr));
    size_t i = 0;
    while (i < s->len) {
        size_t start = i;
        while (i < s->len && s->data[i] != '\n') i++;
        size_t end = i;
        if (end > start && s->data[end - 1] == '\r') end--;
        IndStr line = ind_str_slice(s->data + start, end - start);
        ind_list_push(l, &line);
        if (i < s->len && s->data[i] == '\n') i++;
    }
    return l;
}

static bool ind_str_contains(IndStr s, IndStr sub) {
    if (sub->len == 0) return true;
    if (sub->len > s->len) return false;
    for (size_t i = 0; i <= s->len - sub->len; i++) {
        if (memcmp(s->data + i, sub->data, sub->len) == 0) return true;
    }
    return false;
}

static IndStr ind_read_all_fp(FILE* fp, IndStr* out_err) {
    size_t cap = 4096;
    size_t len = 0;
    char* buf = (char*)malloc(cap);
    if (!buf) ind_panic("out of memory");
    for (;;) {
        if (len + 1024 > cap) {
            cap *= 2;
            buf = (char*)realloc(buf, cap);
            if (!buf) ind_panic("out of memory");
        }
        size_t n = fread(buf + len, 1, cap - len - 1, fp);
        len += n;
        if (n == 0) {
            if (ferror(fp)) {
                free(buf);
                *out_err = ind_str_lit("i/o read error");
                return NULL;
            }
            break;
        }
    }
    IndStr res = ind_str_slice(buf, len);
    free(buf);
    return res;
}

static IndStr ind_read_file(IndStr path, IndStr* out_err) {
    FILE* fp = fopen(path->data, "rb");
    if (!fp) {
        *out_err = ind_str_lit("failed to open file");
        return NULL;
    }
    IndStr res = ind_read_all_fp(fp, out_err);
    fclose(fp);
    return res;
}

static bool ind_write_file(IndStr path, IndStr content, IndStr* out_err) {
    FILE* fp = fopen(path->data, "wb");
    if (!fp) {
        *out_err = ind_str_lit("failed to open file for writing");
        return false;
    }
    size_t n = fwrite(content->data, 1, content->len, fp);
    fclose(fp);
    if (n != content->len) {
        *out_err = ind_str_lit("short write");
        return false;
    }
    return true;
}

"#;
