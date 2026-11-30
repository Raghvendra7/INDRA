//! Name resolution, type checking, and exhaustiveness checking for IND-RA Core 0.

pub mod diag;

use std::collections::{HashMap, HashSet};
use std::fmt;

use ind_syntax::ast::*;
use ind_syntax::Span;

pub use diag::Diagnostic;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Type {
    Int,
    Float,
    Bool,
    String,
    Unit,
    List(Box<Type>),
    Map(Box<Type>, Box<Type>),
    Set(Box<Type>),
    Task(Box<Type>),
    Channel(Box<Type>),
    TcpListener,
    TcpStream,
    Option(Box<Type>),
    Result(Box<Type>, Box<Type>),
    Struct(String),
    Enum(String),
    GenericStruct(String, Vec<Type>),
    GenericEnum(String, Vec<Type>),
    Param(String),
    Fn(Vec<Type>, Box<Type>),
    Unknown,
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Type::Int => write!(f, "Int"),
            Type::Float => write!(f, "Float"),
            Type::Bool => write!(f, "Bool"),
            Type::String => write!(f, "String"),
            Type::Unit => write!(f, "()"),
            Type::List(t) => write!(f, "List<{t}>"),
            Type::Map(k, v) => write!(f, "Map<{k}, {v}>"),
            Type::Set(t) => write!(f, "Set<{t}>"),
            Type::Task(t) => write!(f, "Task<{t}>"),
            Type::Channel(t) => write!(f, "Channel<{t}>"),
            Type::TcpListener => write!(f, "TcpListener"),
            Type::TcpStream => write!(f, "TcpStream"),
            Type::Option(t) => write!(f, "Option<{t}>"),
            Type::Result(ok, err) => write!(f, "Result<{ok}, {err}>"),
            Type::Struct(n) | Type::Enum(n) | Type::Param(n) => write!(f, "{n}"),
            Type::GenericStruct(n, args) | Type::GenericEnum(n, args) => {
                let s: Vec<String> = args.iter().map(|a| a.to_string()).collect();
                write!(f, "{n}<{}>", s.join(", "))
            }
            Type::Fn(ps, ret) => {
                let s: Vec<String> = ps.iter().map(|p| p.to_string()).collect();
                write!(f, "fn({}): {ret}", s.join(", "))
            }
            Type::Unknown => write!(f, "_"),
        }
    }
}

#[derive(Debug, Clone)]
struct FnSig {
    type_params: Vec<String>,
    param_names: Vec<String>,
    params: Vec<Type>,
    ret: Type,
}

pub fn check(program: &Program) -> Vec<Diagnostic> {
    let mut checker = Checker::new();
    checker.collect_items(program);
    checker.check_program(program);
    checker.diags
}

struct Checker {
    functions: HashMap<String, FnSig>,
    methods: HashMap<(String, String), FnSig>,
    traits: HashMap<String, Vec<(String, FnSig)>>,
    current_self: Option<Type>,
    structs: HashMap<String, HashMap<String, Type>>,
    struct_params: HashMap<String, Vec<String>>,
    enums: HashMap<String, Vec<(String, Vec<Type>)>>,
    enum_params: HashMap<String, Vec<String>>,
    type_param_scope: HashSet<String>,
    scopes: Vec<HashMap<String, (Type, bool)>>,
    current_ret: Type,
    diags: Vec<Diagnostic>,
}

impl Checker {
    fn new() -> Self {
        Self {
            functions: HashMap::new(),
            methods: HashMap::new(),
            traits: HashMap::new(),
            current_self: None,
            structs: HashMap::new(),
            struct_params: HashMap::new(),
            enums: HashMap::new(),
            enum_params: HashMap::new(),
            type_param_scope: HashSet::new(),
            scopes: vec![HashMap::new()],
            current_ret: Type::Unit,
            diags: Vec::new(),
        }
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn define(&mut self, name: String, ty: Type, mutable: bool) {
        if let Some(top) = self.scopes.last_mut() {
            top.insert(name, (ty, mutable));
        }
    }

    fn lookup(&self, name: &str) -> Option<(Type, bool)> {
        for scope in self.scopes.iter().rev() {
            if let Some(entry) = scope.get(name) {
                return Some(entry.clone());
            }
        }
        None
    }

    fn resolve_type(&mut self, te: &TypeExpr) -> Type {
        match te {
            TypeExpr::Unit(_) => Type::Unit,
            TypeExpr::Fn { params, ret, .. } => Type::Fn(
                params.iter().map(|p| self.resolve_type(p)).collect(),
                Box::new(self.resolve_type(ret)),
            ),
            TypeExpr::Named { name, args, span } => match name.as_str() {
                "Int" => Type::Int,
                "Float" => Type::Float,
                "Bool" => Type::Bool,
                "String" => Type::String,
                "List" if args.len() == 1 => Type::List(Box::new(self.resolve_type(&args[0]))),
                "Map" if args.len() == 2 => Type::Map(
                    Box::new(self.resolve_type(&args[0])),
                    Box::new(self.resolve_type(&args[1])),
                ),
                "Set" if args.len() == 1 => Type::Set(Box::new(self.resolve_type(&args[0]))),
                "Task" if args.len() == 1 => Type::Task(Box::new(self.resolve_type(&args[0]))),
                "Channel" if args.len() == 1 => {
                    Type::Channel(Box::new(self.resolve_type(&args[0])))
                }
                "TcpListener" => Type::TcpListener,
                "TcpStream" => Type::TcpStream,
                "Option" if args.len() == 1 => Type::Option(Box::new(self.resolve_type(&args[0]))),
                "Result" if args.len() == 2 => Type::Result(
                    Box::new(self.resolve_type(&args[0])),
                    Box::new(self.resolve_type(&args[1])),
                ),
                "Self" => self.current_self.clone().unwrap_or(Type::Unknown),
                _ if self.type_param_scope.contains(name) => Type::Param(name.clone()),
                _ if self.structs.contains_key(name) => {
                    if args.is_empty() {
                        Type::Struct(name.clone())
                    } else {
                        let resolved_args: Vec<Type> =
                            args.iter().map(|a| self.resolve_type(a)).collect();
                        Type::GenericStruct(name.clone(), resolved_args)
                    }
                }
                _ if self.enums.contains_key(name) => {
                    if args.is_empty() {
                        Type::Enum(name.clone())
                    } else {
                        let resolved_args: Vec<Type> =
                            args.iter().map(|a| self.resolve_type(a)).collect();
                        Type::GenericEnum(name.clone(), resolved_args)
                    }
                }
                _ => {
                    self.diags.push(Diagnostic::error(
                        "E0001",
                        format!("cannot find type `{name}` in this scope"),
                        *span,
                    ));
                    Type::Unknown
                }
            },
        }
    }

    fn collect_items(&mut self, program: &Program) {
        for item in &program.items {
            match item {
                Item::Struct(s) => {
                    self.structs.insert(s.name.clone(), HashMap::new());
                    self.struct_params
                        .insert(s.name.clone(), s.type_params.clone());
                }
                Item::Enum(e) => {
                    self.enums.insert(e.name.clone(), Vec::new());
                    self.enum_params
                        .insert(e.name.clone(), e.type_params.clone());
                }
                Item::Fn(_) | Item::Import(_) | Item::Impl(_) | Item::Trait(_) => {}
            }
        }
        for item in &program.items {
            match item {
                Item::Struct(s) => {
                    self.type_param_scope = s.type_params.iter().cloned().collect();
                    let mut fields = HashMap::new();
                    for f in &s.fields {
                        fields.insert(f.name.clone(), self.resolve_type(&f.ty));
                    }
                    self.type_param_scope.clear();
                    self.structs.insert(s.name.clone(), fields);
                }
                Item::Enum(e) => {
                    self.type_param_scope = e.type_params.iter().cloned().collect();
                    let mut variants = Vec::new();
                    for v in &e.variants {
                        let payload = v.payload.iter().map(|t| self.resolve_type(t)).collect();
                        variants.push((v.name.clone(), payload));
                    }
                    self.type_param_scope.clear();
                    self.enums.insert(e.name.clone(), variants);
                }
                Item::Fn(f) => {
                    self.type_param_scope = f.type_params.iter().cloned().collect();
                    let params = f.params.iter().map(|p| self.resolve_type(&p.ty)).collect();
                    let ret = f
                        .ret_type
                        .as_ref()
                        .map(|t| self.resolve_type(t))
                        .unwrap_or(Type::Unit);
                    self.type_param_scope.clear();
                    self.functions.insert(
                        f.name.clone(),
                        FnSig {
                            type_params: f.type_params.clone(),
                            param_names: f.params.iter().map(|p| p.name.clone()).collect(),
                            params,
                            ret,
                        },
                    );
                }
                Item::Import(_) => {}
                Item::Trait(tr) => {
                    let mut sigs = Vec::new();
                    for m in &tr.methods {
                        let params = m.params.iter().map(|p| self.resolve_type(&p.ty)).collect();
                        let ret = m
                            .ret_type
                            .as_ref()
                            .map(|t| self.resolve_type(t))
                            .unwrap_or(Type::Unit);
                        sigs.push((
                            m.name.clone(),
                            FnSig {
                                type_params: Vec::new(),
                                param_names: m.params.iter().map(|p| p.name.clone()).collect(),
                                params,
                                ret,
                            },
                        ));
                    }
                    self.traits.insert(tr.name.clone(), sigs);
                }
                Item::Impl(imp) => {
                    let self_ty = if self.structs.contains_key(&imp.target) {
                        Type::Struct(imp.target.clone())
                    } else if self.enums.contains_key(&imp.target) {
                        Type::Enum(imp.target.clone())
                    } else {
                        Type::Unknown
                    };
                    self.current_self = Some(self_ty);
                    for m in &imp.methods {
                        let params = m.params.iter().map(|p| self.resolve_type(&p.ty)).collect();
                        let ret = m
                            .ret_type
                            .as_ref()
                            .map(|t| self.resolve_type(t))
                            .unwrap_or(Type::Unit);
                        self.methods.insert(
                            (imp.target.clone(), m.name.clone()),
                            FnSig {
                                type_params: m.type_params.clone(),
                                param_names: m.params.iter().map(|p| p.name.clone()).collect(),
                                params,
                                ret,
                            },
                        );
                    }
                    self.current_self = None;
                    if let Some(tr_name) = &imp.trait_name {
                        if let Some(req_methods) = self.traits.get(tr_name).cloned() {
                            for (mname, req_sig) in req_methods {
                                match self.methods.get(&(imp.target.clone(), mname.clone())) {
                                    None => {
                                        self.diags.push(Diagnostic::error(
                                            "E0001",
                                            format!(
                                                "missing trait method `{mname}` in `impl {tr_name} for {}`",
                                                imp.target
                                            ),
                                            imp.span,
                                        ));
                                    }
                                    Some(actual_sig) => {
                                        if !types_compatible(&req_sig.ret, &actual_sig.ret) {
                                            self.diags.push(Diagnostic::error(
                                                "E0002",
                                                format!(
                                                    "type mismatch: expected `{}`, found `{}`",
                                                    req_sig.ret, actual_sig.ret
                                                ),
                                                imp.span,
                                            ));
                                        }
                                    }
                                }
                            }
                        } else {
                            self.diags.push(Diagnostic::error(
                                "E0001",
                                format!("cannot find trait `{tr_name}` in this scope"),
                                imp.span,
                            ));
                        }
                    }
                }
            }
        }
    }

    fn check_program(&mut self, program: &Program) {
        for item in &program.items {
            match item {
                Item::Fn(f) => self.check_fn(f, None),
                Item::Trait(tr) => {
                    let mut sigs = Vec::new();
                    for m in &tr.methods {
                        let params = m.params.iter().map(|p| self.resolve_type(&p.ty)).collect();
                        let ret = m
                            .ret_type
                            .as_ref()
                            .map(|t| self.resolve_type(t))
                            .unwrap_or(Type::Unit);
                        sigs.push((
                            m.name.clone(),
                            FnSig {
                                type_params: Vec::new(),
                                param_names: m.params.iter().map(|p| p.name.clone()).collect(),
                                params,
                                ret,
                            },
                        ));
                    }
                    self.traits.insert(tr.name.clone(), sigs);
                }
                Item::Impl(imp) => {
                    for m in &imp.methods {
                        self.check_fn(m, Some(&imp.target));
                    }
                }
                _ => {}
            }
        }
    }

    fn check_fn(&mut self, f: &FnDef, owner: Option<&str>) {
        let sig = match owner {
            Some(t) => self.methods.get(&(t.to_string(), f.name.clone())).cloned(),
            None => self.functions.get(&f.name).cloned(),
        }
        .unwrap_or(FnSig {
            type_params: Vec::new(),
            param_names: Vec::new(),
            params: Vec::new(),
            ret: Type::Unit,
        });
        self.type_param_scope = f.type_params.iter().cloned().collect();
        self.current_ret = sig.ret.clone();
        self.push_scope();
        for (p, ty) in f.params.iter().zip(sig.params.iter()) {
            self.define(p.name.clone(), ty.clone(), false);
        }
        let body_ty = self.check_block(&f.body);
        if sig.ret != Type::Unit && !types_compatible(&sig.ret, &body_ty) {
            self.diags.push(Diagnostic::error(
                "E0002",
                format!("type mismatch: expected `{}`, found `{body_ty}`", sig.ret),
                f.body.span,
            ));
        }
        self.pop_scope();
        self.type_param_scope.clear();
    }

    fn check_block(&mut self, block: &Block) -> Type {
        self.push_scope();
        for stmt in &block.stmts {
            self.check_stmt(stmt);
        }
        let ty = if let Some(tail) = &block.tail {
            self.check_expr(tail)
        } else {
            Type::Unit
        };
        self.pop_scope();
        ty
    }

    fn check_stmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::Let {
                mutable,
                name,
                ty,
                value,
                ..
            } => {
                let val_ty = self.check_expr(value);
                let final_ty = if let Some(ann) = ty {
                    let ann_ty = self.resolve_type(ann);
                    if !types_compatible(&ann_ty, &val_ty) {
                        self.diags.push(Diagnostic::error(
                            "E0002",
                            format!("type mismatch: expected `{ann_ty}`, found `{val_ty}`"),
                            value.span(),
                        ));
                    }
                    ann_ty
                } else {
                    val_ty
                };
                self.define(name.clone(), final_ty, *mutable);
            }
            Stmt::LetStruct {
                struct_name,
                fields,
                value,
                span,
            } => {
                let val_ty = self.check_expr(value);
                let expected = Type::Struct(struct_name.clone());
                if !types_compatible(&expected, &val_ty) {
                    self.diags.push(Diagnostic::error(
                        "E0002",
                        format!("type mismatch: expected `{expected}`, found `{val_ty}`"),
                        value.span(),
                    ));
                }
                let def_fields = self.structs.get(struct_name).cloned().unwrap_or_default();
                for fname in fields {
                    let fty = def_fields.get(fname).cloned().unwrap_or_else(|| {
                        self.diags.push(Diagnostic::error(
                            "E0001",
                            format!("unknown field `{fname}` on struct `{struct_name}`"),
                            *span,
                        ));
                        Type::Unknown
                    });
                    self.define(fname.clone(), fty, false);
                }
            }
            Stmt::Assign {
                name,
                name_span,
                value,
                ..
            } => {
                let val_ty = self.check_expr(value);
                match self.lookup(name) {
                    Some((var_ty, mutable)) => {
                        if !mutable {
                            self.diags.push(Diagnostic::error(
                                "E0002",
                                format!("cannot assign to immutable variable `{name}`"),
                                *name_span,
                            ));
                        } else if !types_compatible(&var_ty, &val_ty) {
                            self.diags.push(Diagnostic::error(
                                "E0002",
                                format!("type mismatch: expected `{var_ty}`, found `{val_ty}`"),
                                value.span(),
                            ));
                        }
                    }
                    None => {
                        self.diags.push(Diagnostic::error(
                            "E0001",
                            format!("cannot find name `{name}` in this scope"),
                            *name_span,
                        ));
                    }
                }
            }
            Stmt::Return { value, span } => {
                let ret_ty = value
                    .as_ref()
                    .map(|e| self.check_expr(e))
                    .unwrap_or(Type::Unit);
                if !types_compatible(&self.current_ret, &ret_ty) {
                    let err_span = value.as_ref().map(|e| e.span()).unwrap_or(*span);
                    self.diags.push(Diagnostic::error(
                        "E0002",
                        format!(
                            "type mismatch: expected `{}`, found `{ret_ty}`",
                            self.current_ret
                        ),
                        err_span,
                    ));
                }
            }
            Stmt::Break(_) | Stmt::Continue(_) => {}
            Stmt::Defer(e) => {
                self.check_expr(e);
            }
            Stmt::While { cond, body, .. } => {
                let cty = self.check_expr(cond);
                if !types_compatible(&Type::Bool, &cty) {
                    self.diags.push(Diagnostic::error(
                        "E0002",
                        format!("type mismatch: expected `Bool`, found `{cty}`"),
                        cond.span(),
                    ));
                }
                self.check_block(body);
            }
            Stmt::Loop { body, .. } => {
                self.check_block(body);
            }
            Stmt::For {
                var, iter, body, ..
            } => {
                let elem_ty = match iter {
                    ForIter::Range { start, end } => {
                        let st = self.check_expr(start);
                        let et = self.check_expr(end);
                        if !types_compatible(&Type::Int, &st) {
                            self.diags.push(Diagnostic::error(
                                "E0002",
                                format!("type mismatch: expected `Int`, found `{st}`"),
                                start.span(),
                            ));
                        }
                        if !types_compatible(&Type::Int, &et) {
                            self.diags.push(Diagnostic::error(
                                "E0002",
                                format!("type mismatch: expected `Int`, found `{et}`"),
                                end.span(),
                            ));
                        }
                        Type::Int
                    }
                    ForIter::Expr(expr) => {
                        let it = self.check_expr(expr);
                        match it {
                            Type::List(inner) => *inner,
                            Type::Unknown => Type::Unknown,
                            other => {
                                self.diags.push(Diagnostic::error(
                                    "E0002",
                                    format!("type mismatch: expected `List<_>`, found `{other}`"),
                                    expr.span(),
                                ));
                                Type::Unknown
                            }
                        }
                    }
                };
                self.push_scope();
                self.define(var.clone(), elem_ty, false);
                self.check_block(body);
                self.pop_scope();
            }
            Stmt::Expr(e) => {
                self.check_expr(e);
            }
        }
    }

    fn check_expr(&mut self, expr: &Expr) -> Type {
        match expr {
            Expr::Int(_, _) => Type::Int,
            Expr::Float(_, _) => Type::Float,
            Expr::Bool(_, _) => Type::Bool,
            Expr::String(parts, _) => {
                for p in parts {
                    if let ExprStringPart::Expr(e) = p {
                        let ty = self.check_expr(e);
                        if !matches!(
                            ty,
                            Type::Int | Type::Float | Type::Bool | Type::String | Type::Unknown
                        ) {
                            self.diags.push(Diagnostic::error(
                                "E0002",
                                format!("type `{ty}` is not printable"),
                                e.span(),
                            ));
                        }
                    }
                }
                Type::String
            }
            Expr::Ident(name, span) => {
                if let Some((ty, _)) = self.lookup(name) {
                    return ty;
                }
                if name == "None" {
                    return Type::Option(Box::new(Type::Unknown));
                }
                if let Some(sig) = self.functions.get(name) {
                    return Type::Fn(sig.params.clone(), Box::new(sig.ret.clone()));
                }
                self.diags.push(Diagnostic::error(
                    "E0001",
                    format!("cannot find name `{name}` in this scope"),
                    *span,
                ));
                Type::Unknown
            }
            Expr::List(items, _) => {
                let mut elem_ty = Type::Unknown;
                for item in items {
                    let t = self.check_expr(item);
                    if elem_ty == Type::Unknown {
                        elem_ty = t;
                    } else if !types_compatible(&elem_ty, &t) {
                        self.diags.push(Diagnostic::error(
                            "E0002",
                            format!("type mismatch: expected `{elem_ty}`, found `{t}`"),
                            item.span(),
                        ));
                    }
                }
                Type::List(Box::new(elem_ty))
            }
            Expr::StructLit { name, fields, span } => {
                let Some(def_fields) = self.structs.get(name).cloned() else {
                    self.diags.push(Diagnostic::error(
                        "E0001",
                        format!("cannot find struct `{name}` in this scope"),
                        *span,
                    ));
                    return Type::Unknown;
                };
                let tparams = self.struct_params.get(name).cloned().unwrap_or_default();
                let mut subst = HashMap::new();
                for (fname, fexpr) in fields {
                    let fty = self.check_expr(fexpr);
                    if let Some(expected) = def_fields.get(fname) {
                        if !tparams.is_empty() {
                            infer_subst(expected, &fty, &mut subst);
                        }
                        let concrete = substitute_type(expected, &subst);
                        if !types_compatible(&concrete, &fty) {
                            self.diags.push(Diagnostic::error(
                                "E0002",
                                format!("type mismatch: expected `{concrete}`, found `{fty}`"),
                                fexpr.span(),
                            ));
                        }
                    } else {
                        self.diags.push(Diagnostic::error(
                            "E0001",
                            format!("unknown field `{fname}` on struct `{name}`"),
                            fexpr.span(),
                        ));
                    }
                }
                if tparams.is_empty() {
                    Type::Struct(name.clone())
                } else {
                    let args = tparams
                        .iter()
                        .map(|tp| subst.get(tp).cloned().unwrap_or(Type::Unknown))
                        .collect();
                    Type::GenericStruct(name.clone(), args)
                }
            }
            Expr::Field { base, name, span } => {
                if let Expr::Ident(enum_name, _) = base.as_ref() {
                    if let Some(variants) = self.enums.get(enum_name) {
                        if variants.iter().any(|(vn, _)| vn == name) {
                            let tparams =
                                self.enum_params.get(enum_name).cloned().unwrap_or_default();
                            if tparams.is_empty() {
                                return Type::Enum(enum_name.clone());
                            } else {
                                return Type::GenericEnum(
                                    enum_name.clone(),
                                    vec![Type::Unknown; tparams.len()],
                                );
                            }
                        }
                    }
                }
                let bty = self.check_expr(base);
                match bty {
                    Type::Struct(sname) => self
                        .structs
                        .get(&sname)
                        .and_then(|fs| fs.get(name))
                        .cloned()
                        .unwrap_or_else(|| {
                            self.diags.push(Diagnostic::error(
                                "E0001",
                                format!("unknown field `{name}` on `{sname}`"),
                                *span,
                            ));
                            Type::Unknown
                        }),
                    Type::GenericStruct(sname, args) => {
                        let tparams = self.struct_params.get(&sname).cloned().unwrap_or_default();
                        let subst: HashMap<String, Type> = tparams.into_iter().zip(args).collect();
                        self.structs
                            .get(&sname)
                            .and_then(|fs| fs.get(name))
                            .map(|t| substitute_type(t, &subst))
                            .unwrap_or_else(|| {
                                self.diags.push(Diagnostic::error(
                                    "E0001",
                                    format!("unknown field `{name}` on `{sname}`"),
                                    *span,
                                ));
                                Type::Unknown
                            })
                    }
                    Type::Unknown => Type::Unknown,
                    other => {
                        self.diags.push(Diagnostic::error(
                            "E0001",
                            format!("no field `{name}` on type `{other}`"),
                            *span,
                        ));
                        Type::Unknown
                    }
                }
            }
            Expr::Index { base, index, span } => {
                let bty = self.check_expr(base);
                let ity = self.check_expr(index);
                if !types_compatible(&Type::Int, &ity) {
                    self.diags.push(Diagnostic::error(
                        "E0002",
                        format!("type mismatch: expected `Int`, found `{ity}`"),
                        index.span(),
                    ));
                }
                match bty {
                    Type::List(inner) => *inner,
                    Type::Unknown => Type::Unknown,
                    other => {
                        self.diags.push(Diagnostic::error(
                            "E0002",
                            format!("cannot index into type `{other}`"),
                            *span,
                        ));
                        Type::Unknown
                    }
                }
            }
            Expr::Try { expr, span } => {
                let inner_ty = self.check_expr(expr);
                let (ok_ty, err_ty) = match inner_ty {
                    Type::Result(ok, err) => (*ok, *err),
                    Type::Unknown => (Type::Unknown, Type::Unknown),
                    other => {
                        self.diags.push(Diagnostic::error(
                            "E0005",
                            format!("cannot apply `?` to `{other}` (expected `Result`)"),
                            *span,
                        ));
                        return Type::Unknown;
                    }
                };
                match &self.current_ret {
                    Type::Result(_, fn_err) => {
                        if !types_compatible(fn_err, &err_ty) {
                            self.diags.push(Diagnostic::error(
                                "E0005",
                                format!(
                                    "`?` error type `{err_ty}` does not match return error type `{fn_err}`"
                                ),
                                *span,
                            ));
                        }
                    }
                    Type::Unknown => {}
                    other => {
                        self.diags.push(Diagnostic::error(
                            "E0005",
                            format!("cannot use `?` in function returning `{other}`"),
                            *span,
                        ));
                    }
                }
                ok_ty
            }
            Expr::Unary { op, expr, .. } => {
                let ty = self.check_expr(expr);
                match op {
                    UnaryOp::Neg => {
                        if !matches!(ty, Type::Int | Type::Float | Type::Unknown) {
                            self.diags.push(Diagnostic::error(
                                "E0002",
                                format!("cannot negate `{ty}`"),
                                expr.span(),
                            ));
                        }
                        ty
                    }
                    UnaryOp::Not => {
                        if !types_compatible(&Type::Bool, &ty) {
                            self.diags.push(Diagnostic::error(
                                "E0002",
                                format!("type mismatch: expected `Bool`, found `{ty}`"),
                                expr.span(),
                            ));
                        }
                        Type::Bool
                    }
                }
            }
            Expr::Binary {
                op, left, right, ..
            } => {
                let lt = self.check_expr(left);
                let rt = self.check_expr(right);
                if !types_compatible(&lt, &rt) {
                    self.diags.push(Diagnostic::error(
                        "E0002",
                        format!("type mismatch: expected `{lt}`, found `{rt}`"),
                        right.span(),
                    ));
                    return Type::Unknown;
                }
                match op {
                    BinaryOp::Add
                    | BinaryOp::Sub
                    | BinaryOp::Mul
                    | BinaryOp::Div
                    | BinaryOp::Rem => {
                        if lt == Type::Unknown {
                            rt
                        } else {
                            lt
                        }
                    }
                    BinaryOp::Lt
                    | BinaryOp::LtEq
                    | BinaryOp::Gt
                    | BinaryOp::GtEq
                    | BinaryOp::Eq
                    | BinaryOp::NotEq
                    | BinaryOp::And
                    | BinaryOp::Or => Type::Bool,
                }
            }
            Expr::Call {
                callee,
                args,
                arg_names,
                span,
            } => self.check_call(callee, args, arg_names, *span),
            Expr::Block(b) => self.check_block(b),
            Expr::If {
                cond,
                then_branch,
                else_branch,
                ..
            } => {
                let cty = self.check_expr(cond);
                if !types_compatible(&Type::Bool, &cty) {
                    self.diags.push(Diagnostic::error(
                        "E0002",
                        format!("type mismatch: expected `Bool`, found `{cty}`"),
                        cond.span(),
                    ));
                }
                let tty = self.check_block(then_branch);
                if let Some(eb) = else_branch {
                    let ety = self.check_expr(eb);
                    if !types_compatible(&tty, &ety) {
                        self.diags.push(Diagnostic::error(
                            "E0002",
                            format!("type mismatch: expected `{tty}`, found `{ety}`"),
                            eb.span(),
                        ));
                    }
                    if tty == Type::Unknown {
                        ety
                    } else {
                        tty
                    }
                } else {
                    Type::Unit
                }
            }
            Expr::Match {
                scrutinee,
                arms,
                span,
            } => {
                let sty = self.check_expr(scrutinee);
                self.check_exhaustiveness(&sty, arms, *span);
                let mut result_ty = Type::Unknown;
                for arm in arms {
                    self.push_scope();
                    self.bind_pattern(&arm.pattern, &sty);
                    if let Some(guard) = &arm.guard {
                        let gty = self.check_expr(guard);
                        if !types_compatible(&Type::Bool, &gty) {
                            self.diags.push(Diagnostic::error(
                                "E0002",
                                format!("type mismatch: expected `Bool`, found `{gty}`"),
                                guard.span(),
                            ));
                        }
                    }
                    let aty = self.check_expr(&arm.body);
                    self.pop_scope();
                    if result_ty == Type::Unknown {
                        result_ty = aty;
                    } else if !types_compatible(&result_ty, &aty) {
                        self.diags.push(Diagnostic::error(
                            "E0002",
                            format!("type mismatch: expected `{result_ty}`, found `{aty}`"),
                            arm.body.span(),
                        ));
                    }
                }
                result_ty
            }
            Expr::Lambda { params, body, .. } => {
                self.push_scope();
                let mut ptys = Vec::with_capacity(params.len());
                for p in params {
                    let t = self.resolve_type(&p.ty);
                    self.define(p.name.clone(), t.clone(), false);
                    ptys.push(t);
                }
                let bty = self.check_expr(body);
                self.pop_scope();
                Type::Fn(ptys, Box::new(bty))
            }
        }
    }

    fn check_call(
        &mut self,
        callee: &Expr,
        args: &[Expr],
        arg_names: &[Option<String>],
        span: Span,
    ) -> Type {
        let arg_tys: Vec<Type> = args.iter().map(|a| self.check_expr(a)).collect();
        match callee {
            Expr::Ident(name, cspan) => match name.as_str() {
                "print" => Type::Unit,
                "panic" => Type::Unknown,
                "assert" => {
                    if let Some(cond_ty) = arg_tys.first() {
                        if !types_compatible(&Type::Bool, cond_ty) {
                            self.diags.push(Diagnostic::error(
                                "E0002",
                                format!("type mismatch: expected `Bool`, found `{cond_ty}`"),
                                args[0].span(),
                            ));
                        }
                    }
                    if let Some(msg_ty) = arg_tys.get(1) {
                        if !types_compatible(&Type::String, msg_ty) {
                            self.diags.push(Diagnostic::error(
                                "E0002",
                                format!("type mismatch: expected `String`, found `{msg_ty}`"),
                                args[1].span(),
                            ));
                        }
                    }
                    Type::Unit
                }
                "args" => Type::List(Box::new(Type::String)),
                "read_stdin" => Type::Result(Box::new(Type::String), Box::new(Type::String)),
                "read_file" => {
                    if let Some(arg_ty) = arg_tys.first() {
                        if !types_compatible(&Type::String, arg_ty) {
                            self.diags.push(Diagnostic::error(
                                "E0002",
                                format!("type mismatch: expected `String`, found `{arg_ty}`"),
                                args[0].span(),
                            ));
                        }
                    }
                    Type::Result(Box::new(Type::String), Box::new(Type::String))
                }
                "write_file" => {
                    for (i, arg_ty) in arg_tys.iter().take(2).enumerate() {
                        if !types_compatible(&Type::String, arg_ty) {
                            self.diags.push(Diagnostic::error(
                                "E0002",
                                format!("type mismatch: expected `String`, found `{arg_ty}`"),
                                args[i].span(),
                            ));
                        }
                    }
                    Type::Result(Box::new(Type::Unit), Box::new(Type::String))
                }
                "env_var" => {
                    if let Some(arg_ty) = arg_tys.first() {
                        if !types_compatible(&Type::String, arg_ty) {
                            self.diags.push(Diagnostic::error(
                                "E0002",
                                format!("type mismatch: expected `String`, found `{arg_ty}`"),
                                args[0].span(),
                            ));
                        }
                    }
                    Type::Option(Box::new(Type::String))
                }
                "json_get" => {
                    for (i, arg_ty) in arg_tys.iter().take(2).enumerate() {
                        if !types_compatible(&Type::String, arg_ty) {
                            self.diags.push(Diagnostic::error(
                                "E0002",
                                format!("type mismatch: expected `String`, found `{arg_ty}`"),
                                args[i].span(),
                            ));
                        }
                    }
                    Type::Result(Box::new(Type::String), Box::new(Type::String))
                }
                "parse_int" => {
                    if let Some(arg_ty) = arg_tys.first() {
                        if !types_compatible(&Type::String, arg_ty) {
                            self.diags.push(Diagnostic::error(
                                "E0002",
                                format!("type mismatch: expected `String`, found `{arg_ty}`"),
                                args[0].span(),
                            ));
                        }
                    }
                    Type::Result(Box::new(Type::Int), Box::new(Type::String))
                }
                "file_exists" => {
                    if let Some(arg_ty) = arg_tys.first() {
                        if !types_compatible(&Type::String, arg_ty) {
                            self.diags.push(Diagnostic::error(
                                "E0002",
                                format!("type mismatch: expected `String`, found `{arg_ty}`"),
                                args[0].span(),
                            ));
                        }
                    }
                    Type::Bool
                }
                "list_dir" => {
                    if let Some(arg_ty) = arg_tys.first() {
                        if !types_compatible(&Type::String, arg_ty) {
                            self.diags.push(Diagnostic::error(
                                "E0002",
                                format!("type mismatch: expected `String`, found `{arg_ty}`"),
                                args[0].span(),
                            ));
                        }
                    }
                    Type::Result(
                        Box::new(Type::List(Box::new(Type::String))),
                        Box::new(Type::String),
                    )
                }
                "exec" => {
                    if let Some(arg_ty) = arg_tys.first() {
                        if !types_compatible(&Type::String, arg_ty) {
                            self.diags.push(Diagnostic::error(
                                "E0002",
                                format!("type mismatch: expected `String`, found `{arg_ty}`"),
                                args[0].span(),
                            ));
                        }
                    }
                    Type::Result(Box::new(Type::String), Box::new(Type::String))
                }
                "exit" => {
                    if let Some(arg_ty) = arg_tys.first() {
                        if !types_compatible(&Type::Int, arg_ty) {
                            self.diags.push(Diagnostic::error(
                                "E0002",
                                format!("type mismatch: expected `Int`, found `{arg_ty}`"),
                                args[0].span(),
                            ));
                        }
                    }
                    Type::Unit
                }
                "now_ms" => Type::Int,
                "sleep_ms" => {
                    if let Some(arg_ty) = arg_tys.first() {
                        if !types_compatible(&Type::Int, arg_ty) {
                            self.diags.push(Diagnostic::error(
                                "E0002",
                                format!("type mismatch: expected `Int`, found `{arg_ty}`"),
                                args[0].span(),
                            ));
                        }
                    }
                    Type::Unit
                }
                "abs" => {
                    if let Some(arg_ty) = arg_tys.first() {
                        if !types_compatible(&Type::Int, arg_ty) {
                            self.diags.push(Diagnostic::error(
                                "E0002",
                                format!("type mismatch: expected `Int`, found `{arg_ty}`"),
                                args[0].span(),
                            ));
                        }
                    }
                    Type::Int
                }
                "min" | "max" => {
                    for (i, arg_ty) in arg_tys.iter().take(2).enumerate() {
                        if !types_compatible(&Type::Int, arg_ty) {
                            self.diags.push(Diagnostic::error(
                                "E0002",
                                format!("type mismatch: expected `Int`, found `{arg_ty}`"),
                                args[i].span(),
                            ));
                        }
                    }
                    Type::Int
                }
                "parse_float" => {
                    if let Some(arg_ty) = arg_tys.first() {
                        if !types_compatible(&Type::String, arg_ty) {
                            self.diags.push(Diagnostic::error(
                                "E0002",
                                format!("type mismatch: expected `String`, found `{arg_ty}`"),
                                args[0].span(),
                            ));
                        }
                    }
                    Type::Result(Box::new(Type::Float), Box::new(Type::String))
                }
                "int_to_float" => {
                    if let Some(arg_ty) = arg_tys.first() {
                        if !types_compatible(&Type::Int, arg_ty) {
                            self.diags.push(Diagnostic::error(
                                "E0002",
                                format!("type mismatch: expected `Int`, found `{arg_ty}`"),
                                args[0].span(),
                            ));
                        }
                    }
                    Type::Float
                }
                "float_to_int" => {
                    if let Some(arg_ty) = arg_tys.first() {
                        if !types_compatible(&Type::Float, arg_ty) {
                            self.diags.push(Diagnostic::error(
                                "E0002",
                                format!("type mismatch: expected `Float`, found `{arg_ty}`"),
                                args[0].span(),
                            ));
                        }
                    }
                    Type::Int
                }
                "append_file" => {
                    for (i, arg_ty) in arg_tys.iter().take(2).enumerate() {
                        if !types_compatible(&Type::String, arg_ty) {
                            self.diags.push(Diagnostic::error(
                                "E0002",
                                format!("type mismatch: expected `String`, found `{arg_ty}`"),
                                args[i].span(),
                            ));
                        }
                    }
                    Type::Result(Box::new(Type::Unit), Box::new(Type::String))
                }
                "remove_file" | "create_dir" => {
                    if let Some(arg_ty) = arg_tys.first() {
                        if !types_compatible(&Type::String, arg_ty) {
                            self.diags.push(Diagnostic::error(
                                "E0002",
                                format!("type mismatch: expected `String`, found `{arg_ty}`"),
                                args[0].span(),
                            ));
                        }
                    }
                    Type::Result(Box::new(Type::Unit), Box::new(Type::String))
                }
                "tcp_listen" => {
                    if let Some(arg_ty) = arg_tys.first() {
                        if !types_compatible(&Type::String, arg_ty) {
                            self.diags.push(Diagnostic::error(
                                "E0002",
                                format!("type mismatch: expected `String`, found `{arg_ty}`"),
                                args[0].span(),
                            ));
                        }
                    }
                    Type::Result(Box::new(Type::TcpListener), Box::new(Type::String))
                }
                "tcp_connect" => {
                    if let Some(arg_ty) = arg_tys.first() {
                        if !types_compatible(&Type::String, arg_ty) {
                            self.diags.push(Diagnostic::error(
                                "E0002",
                                format!("type mismatch: expected `String`, found `{arg_ty}`"),
                                args[0].span(),
                            ));
                        }
                    }
                    Type::Result(Box::new(Type::TcpStream), Box::new(Type::String))
                }
                "map_new" => Type::Map(Box::new(Type::Unknown), Box::new(Type::Unknown)),
                "set_new" => Type::Set(Box::new(Type::Unknown)),
                "channel_new" => Type::Channel(Box::new(Type::Unknown)),
                "spawn" => {
                    if let Some(Type::Fn(params, ret)) = arg_tys.first() {
                        if !params.is_empty() {
                            self.diags.push(Diagnostic::error(
                                "E0002",
                                "spawn expects a zero-argument closure `|| ...`".to_string(),
                                args[0].span(),
                            ));
                        }
                        Type::Task(ret.clone())
                    } else {
                        if let Some(arg) = args.first() {
                            self.diags.push(Diagnostic::error(
                                "E0002",
                                "spawn expects a closure `|| ...`".to_string(),
                                arg.span(),
                            ));
                        }
                        Type::Task(Box::new(Type::Unknown))
                    }
                }
                "Some" => {
                    let inner = arg_tys.into_iter().next().unwrap_or(Type::Unknown);
                    Type::Option(Box::new(inner))
                }
                "Ok" => {
                    let ok = arg_tys.into_iter().next().unwrap_or(Type::Unknown);
                    Type::Result(Box::new(ok), Box::new(Type::Unknown))
                }
                "Err" => {
                    let err = arg_tys.into_iter().next().unwrap_or(Type::Unknown);
                    Type::Result(Box::new(Type::Unknown), Box::new(err))
                }
                _ => {
                    if let Some((var_ty, _)) = self.lookup(name) {
                        return self.check_fn_value_call(&var_ty, &arg_tys, args, span);
                    }
                    let Some(sig) = self.functions.get(name).cloned() else {
                        self.diags.push(Diagnostic::error(
                            "E0001",
                            format!("cannot find name `{name}` in this scope"),
                            *cspan,
                        ));
                        return Type::Unknown;
                    };
                    let mut ordered_tys = vec![Type::Unknown; sig.params.len()];
                    let mut ordered_spans = vec![span; sig.params.len()];
                    let mut pos_idx = 0usize;
                    for (idx, actual) in arg_tys.iter().enumerate() {
                        let slot = if let Some(Some(aname)) = arg_names.get(idx) {
                            sig.param_names.iter().position(|pn| pn == aname)
                        } else {
                            let s = pos_idx;
                            pos_idx += 1;
                            if s < sig.params.len() {
                                Some(s)
                            } else {
                                None
                            }
                        };
                        if let Some(s) = slot {
                            ordered_tys[s] = actual.clone();
                            ordered_spans[s] = args[idx].span();
                        }
                    }
                    let mut subst = HashMap::new();
                    if !sig.type_params.is_empty() {
                        for (expected, actual) in sig.params.iter().zip(ordered_tys.iter()) {
                            infer_subst(expected, actual, &mut subst);
                        }
                    }
                    for (idx, (expected, actual)) in
                        sig.params.iter().zip(ordered_tys.iter()).enumerate()
                    {
                        if *actual == Type::Unknown {
                            continue;
                        }
                        let concrete = if sig.type_params.is_empty() {
                            expected.clone()
                        } else {
                            substitute_type(expected, &subst)
                        };
                        if !types_compatible(&concrete, actual) {
                            self.diags.push(Diagnostic::error(
                                "E0002",
                                format!("type mismatch: expected `{concrete}`, found `{actual}`"),
                                ordered_spans[idx],
                            ));
                        }
                    }
                    if sig.type_params.is_empty() {
                        sig.ret
                    } else {
                        substitute_type(&sig.ret, &subst)
                    }
                }
            },
            Expr::Field { base, name, .. } => {
                if let Expr::Ident(enum_name, _) = base.as_ref() {
                    if enum_name == "Map" && name == "new" {
                        return Type::Map(Box::new(Type::Unknown), Box::new(Type::Unknown));
                    }
                    if enum_name == "Set" && name == "new" {
                        return Type::Set(Box::new(Type::Unknown));
                    }
                    if enum_name == "Channel" && name == "new" {
                        return Type::Channel(Box::new(Type::Unknown));
                    }
                    if let Some(variants) = self.enums.get(enum_name).cloned() {
                        let tparams = self.enum_params.get(enum_name).cloned().unwrap_or_default();
                        if tparams.is_empty() {
                            return Type::Enum(enum_name.clone());
                        }
                        let mut subst = HashMap::new();
                        if let Some((_, ps)) = variants.iter().find(|(vn, _)| vn == name) {
                            for (pty, aty) in ps.iter().zip(arg_tys.iter()) {
                                infer_subst(pty, aty, &mut subst);
                            }
                        }
                        let args = tparams
                            .iter()
                            .map(|tp| subst.get(tp).cloned().unwrap_or(Type::Unknown))
                            .collect();
                        return Type::GenericEnum(enum_name.clone(), args);
                    }
                }
                let bty = self.check_expr(base);
                match (bty, name.as_str()) {
                    (Type::List(_), "len")
                    | (Type::Map(_, _), "len")
                    | (Type::Set(_), "len")
                    | (Type::String, "len") => Type::Int,
                    (Type::String, "lines") => Type::List(Box::new(Type::String)),
                    (Type::String, "trim") => Type::String,
                    (Type::String, "split") => {
                        if let Some(arg_ty) = arg_tys.first() {
                            if !types_compatible(&Type::String, arg_ty) {
                                self.diags.push(Diagnostic::error(
                                    "E0002",
                                    format!("type mismatch: expected `String`, found `{arg_ty}`"),
                                    args[0].span(),
                                ));
                            }
                        }
                        Type::List(Box::new(Type::String))
                    }
                    (Type::String, "starts_with") => {
                        if let Some(arg_ty) = arg_tys.first() {
                            if !types_compatible(&Type::String, arg_ty) {
                                self.diags.push(Diagnostic::error(
                                    "E0002",
                                    format!("type mismatch: expected `String`, found `{arg_ty}`"),
                                    args[0].span(),
                                ));
                            }
                        }
                        Type::Bool
                    }
                    (Type::String, "ends_with") => {
                        if let Some(arg_ty) = arg_tys.first() {
                            if !types_compatible(&Type::String, arg_ty) {
                                self.diags.push(Diagnostic::error(
                                    "E0002",
                                    format!("type mismatch: expected `String`, found `{arg_ty}`"),
                                    args[0].span(),
                                ));
                            }
                        }
                        Type::Bool
                    }
                    (Type::String, "replace") => {
                        for (i, arg_ty) in arg_tys.iter().take(2).enumerate() {
                            if !types_compatible(&Type::String, arg_ty) {
                                self.diags.push(Diagnostic::error(
                                    "E0002",
                                    format!("type mismatch: expected `String`, found `{arg_ty}`"),
                                    args[i].span(),
                                ));
                            }
                        }
                        Type::String
                    }
                    (Type::String, "contains") => {
                        if let Some(arg_ty) = arg_tys.first() {
                            if !types_compatible(&Type::String, arg_ty) {
                                self.diags.push(Diagnostic::error(
                                    "E0002",
                                    format!("type mismatch: expected `String`, found `{arg_ty}`"),
                                    args[0].span(),
                                ));
                            }
                        }
                        Type::Bool
                    }
                    (Type::List(inner), "push") => {
                        if let Some(arg_ty) = arg_tys.first() {
                            if !types_compatible(&inner, arg_ty) {
                                self.diags.push(Diagnostic::error(
                                    "E0002",
                                    format!("type mismatch: expected `{inner}`, found `{arg_ty}`"),
                                    args[0].span(),
                                ));
                            }
                        }
                        Type::Unit
                    }
                    (Type::List(_), "map") => match arg_tys.first() {
                        Some(Type::Fn(_, ret)) => Type::List(ret.clone()),
                        _ => Type::List(Box::new(Type::Unknown)),
                    },
                    (Type::List(inner), "filter") => Type::List(inner),
                    (Type::List(_), "fold") => arg_tys.first().cloned().unwrap_or(Type::Unknown),
                    (Type::List(_), "any") | (Type::List(_), "all") => Type::Bool,
                    (Type::List(inner), "find") => Type::Option(inner),
                    (Type::List(inner), "reverse") | (Type::List(inner), "sort") => {
                        Type::List(inner)
                    }
                    (Type::List(inner), "slice") => {
                        for (i, arg_ty) in arg_tys.iter().take(2).enumerate() {
                            if !types_compatible(&Type::Int, arg_ty) {
                                self.diags.push(Diagnostic::error(
                                    "E0002",
                                    format!("type mismatch: expected `Int`, found `{arg_ty}`"),
                                    args[i].span(),
                                ));
                            }
                        }
                        Type::List(inner)
                    }
                    (Type::List(_), "join") => {
                        if let Some(arg_ty) = arg_tys.first() {
                            if !types_compatible(&Type::String, arg_ty) {
                                self.diags.push(Diagnostic::error(
                                    "E0002",
                                    format!("type mismatch: expected `String`, found `{arg_ty}`"),
                                    args[0].span(),
                                ));
                            }
                        }
                        Type::String
                    }
                    (Type::String, "to_upper") | (Type::String, "to_lower") => Type::String,
                    (Type::String, "chars") => Type::List(Box::new(Type::String)),
                    (Type::String, "index_of") => {
                        if let Some(arg_ty) = arg_tys.first() {
                            if !types_compatible(&Type::String, arg_ty) {
                                self.diags.push(Diagnostic::error(
                                    "E0002",
                                    format!("type mismatch: expected `String`, found `{arg_ty}`"),
                                    args[0].span(),
                                ));
                            }
                        }
                        Type::Option(Box::new(Type::Int))
                    }
                    (Type::String, "repeat") => {
                        if let Some(arg_ty) = arg_tys.first() {
                            if !types_compatible(&Type::Int, arg_ty) {
                                self.diags.push(Diagnostic::error(
                                    "E0002",
                                    format!("type mismatch: expected `Int`, found `{arg_ty}`"),
                                    args[0].span(),
                                ));
                            }
                        }
                        Type::String
                    }
                    (Type::String, "substring") => {
                        for (i, arg_ty) in arg_tys.iter().take(2).enumerate() {
                            if !types_compatible(&Type::Int, arg_ty) {
                                self.diags.push(Diagnostic::error(
                                    "E0002",
                                    format!("type mismatch: expected `Int`, found `{arg_ty}`"),
                                    args[i].span(),
                                ));
                            }
                        }
                        Type::String
                    }
                    (Type::Map(k, v), "set") => {
                        if let Some(k_ty) = arg_tys.first() {
                            if !types_compatible(&k, k_ty) {
                                self.diags.push(Diagnostic::error(
                                    "E0002",
                                    format!("type mismatch: expected `{k}`, found `{k_ty}`"),
                                    args[0].span(),
                                ));
                            }
                        }
                        if let Some(v_ty) = arg_tys.get(1) {
                            if !types_compatible(&v, v_ty) {
                                self.diags.push(Diagnostic::error(
                                    "E0002",
                                    format!("type mismatch: expected `{v}`, found `{v_ty}`"),
                                    args[1].span(),
                                ));
                            }
                        }
                        Type::Unit
                    }
                    (Type::Map(k, v), "get") => {
                        if let Some(k_ty) = arg_tys.first() {
                            if !types_compatible(&k, k_ty) {
                                self.diags.push(Diagnostic::error(
                                    "E0002",
                                    format!("type mismatch: expected `{k}`, found `{k_ty}`"),
                                    args[0].span(),
                                ));
                            }
                        }
                        Type::Option(v)
                    }
                    (Type::Map(k, _), "contains") => {
                        if let Some(k_ty) = arg_tys.first() {
                            if !types_compatible(&k, k_ty) {
                                self.diags.push(Diagnostic::error(
                                    "E0002",
                                    format!("type mismatch: expected `{k}`, found `{k_ty}`"),
                                    args[0].span(),
                                ));
                            }
                        }
                        Type::Bool
                    }
                    (Type::Map(k, _), "keys") => Type::List(k),
                    (Type::Task(inner), "join") => *inner,
                    (Type::Channel(inner), "send") => {
                        if let Some(arg_ty) = arg_tys.first() {
                            if !types_compatible(&inner, arg_ty) {
                                self.diags.push(Diagnostic::error(
                                    "E0002",
                                    format!("type mismatch: expected `{inner}`, found `{arg_ty}`"),
                                    args[0].span(),
                                ));
                            }
                        }
                        Type::Unit
                    }
                    (Type::Channel(inner), "recv") => *inner,
                    (Type::TcpListener, "port") => Type::Int,
                    (Type::TcpListener, "accept") => {
                        Type::Result(Box::new(Type::TcpStream), Box::new(Type::String))
                    }
                    (Type::TcpListener, "close") | (Type::TcpStream, "close") => Type::Unit,
                    (Type::TcpStream, "write") => {
                        if let Some(arg_ty) = arg_tys.first() {
                            if !types_compatible(&Type::String, arg_ty) {
                                self.diags.push(Diagnostic::error(
                                    "E0002",
                                    format!("type mismatch: expected `String`, found `{arg_ty}`"),
                                    args[0].span(),
                                ));
                            }
                        }
                        Type::Result(Box::new(Type::Unit), Box::new(Type::String))
                    }
                    (Type::TcpStream, "read") => {
                        Type::Result(Box::new(Type::String), Box::new(Type::String))
                    }
                    (Type::Set(inner), "insert") => {
                        if let Some(arg_ty) = arg_tys.first() {
                            if !types_compatible(&inner, arg_ty) {
                                self.diags.push(Diagnostic::error(
                                    "E0002",
                                    format!("type mismatch: expected `{inner}`, found `{arg_ty}`"),
                                    args[0].span(),
                                ));
                            }
                        }
                        Type::Unit
                    }
                    (Type::Set(inner), "contains") | (Type::Set(inner), "remove") => {
                        if let Some(arg_ty) = arg_tys.first() {
                            if !types_compatible(&inner, arg_ty) {
                                self.diags.push(Diagnostic::error(
                                    "E0002",
                                    format!("type mismatch: expected `{inner}`, found `{arg_ty}`"),
                                    args[0].span(),
                                ));
                            }
                        }
                        Type::Bool
                    }
                    (Type::Set(inner), "to_list") => Type::List(inner),
                    (Type::Option(_), "is_some") | (Type::Option(_), "is_none") => Type::Bool,
                    (Type::Option(inner), "unwrap_or") => {
                        if let Some(arg_ty) = arg_tys.first() {
                            if !types_compatible(&inner, arg_ty) {
                                self.diags.push(Diagnostic::error(
                                    "E0002",
                                    format!("type mismatch: expected `{inner}`, found `{arg_ty}`"),
                                    args[0].span(),
                                ));
                            }
                        }
                        *inner
                    }
                    (Type::Option(_), "map") => {
                        if let Some(Type::Fn(_, ret)) = arg_tys.first() {
                            Type::Option(ret.clone())
                        } else {
                            Type::Option(Box::new(Type::Unknown))
                        }
                    }
                    (Type::Option(_), "and_then") => {
                        if let Some(Type::Fn(_, ret)) = arg_tys.first() {
                            *ret.clone()
                        } else {
                            Type::Option(Box::new(Type::Unknown))
                        }
                    }
                    (Type::Result(_, _), "is_ok") | (Type::Result(_, _), "is_err") => Type::Bool,
                    (Type::Result(_, err), "map") => {
                        if let Some(Type::Fn(_, ret)) = arg_tys.first() {
                            Type::Result(ret.clone(), err)
                        } else {
                            Type::Result(Box::new(Type::Unknown), err)
                        }
                    }
                    (Type::Result(_, _), "and_then") => {
                        if let Some(Type::Fn(_, ret)) = arg_tys.first() {
                            *ret.clone()
                        } else {
                            Type::Result(Box::new(Type::Unknown), Box::new(Type::Unknown))
                        }
                    }
                    (Type::Result(ok, _), "unwrap_or") => {
                        if let Some(arg_ty) = arg_tys.first() {
                            if !types_compatible(&ok, arg_ty) {
                                self.diags.push(Diagnostic::error(
                                    "E0002",
                                    format!("type mismatch: expected `{ok}`, found `{arg_ty}`"),
                                    args[0].span(),
                                ));
                            }
                        }
                        *ok
                    }
                    (Type::Unknown, _) => Type::Unknown,
                    (Type::Struct(ref tname), _) | (Type::Enum(ref tname), _) => {
                        if let Some(sig) = self.methods.get(&(tname.clone(), name.clone())).cloned()
                        {
                            for (idx, (expected, actual)) in
                                sig.params.iter().skip(1).zip(arg_tys.iter()).enumerate()
                            {
                                if !types_compatible(expected, actual) {
                                    self.diags.push(Diagnostic::error(
                                        "E0002",
                                        format!("type mismatch: expected `{expected}`, found `{actual}`"),
                                        args[idx].span(),
                                    ));
                                }
                            }
                            sig.ret
                        } else {
                            self.diags.push(Diagnostic::error(
                                "E0001",
                                format!("unknown method `{name}` on `{tname}`"),
                                span,
                            ));
                            Type::Unknown
                        }
                    }
                    (other, _) => {
                        self.diags.push(Diagnostic::error(
                            "E0001",
                            format!("unknown method `{name}` on `{other}`"),
                            span,
                        ));
                        Type::Unknown
                    }
                }
            }
            _ => {
                let cty = self.check_expr(callee);
                self.check_fn_value_call(&cty, &arg_tys, args, span)
            }
        }
    }

    fn check_fn_value_call(
        &mut self,
        callee_ty: &Type,
        arg_tys: &[Type],
        args: &[Expr],
        span: Span,
    ) -> Type {
        match callee_ty {
            Type::Fn(param_tys, ret_ty) => {
                if arg_tys.len() != param_tys.len() {
                    self.diags.push(Diagnostic::error(
                        "E0002",
                        format!(
                            "expected {} arguments, found {}",
                            param_tys.len(),
                            arg_tys.len()
                        ),
                        span,
                    ));
                }
                for (i, (expected, actual)) in param_tys.iter().zip(arg_tys.iter()).enumerate() {
                    if !types_compatible(expected, actual) {
                        self.diags.push(Diagnostic::error(
                            "E0002",
                            format!("type mismatch: expected `{expected}`, found `{actual}`"),
                            args[i].span(),
                        ));
                    }
                }
                *ret_ty.clone()
            }
            Type::Unknown => Type::Unknown,
            other => {
                self.diags.push(Diagnostic::error(
                    "E0002",
                    format!("cannot call value of type `{other}`"),
                    span,
                ));
                Type::Unknown
            }
        }
    }

    fn bind_pattern(&mut self, pat: &Pattern, ty: &Type) {
        match pat {
            Pattern::Ident(name, _) => {
                if !self.is_unit_variant(name, ty) {
                    self.define(name.clone(), ty.clone(), false);
                }
            }
            Pattern::Variant { name, args, .. } => {
                let payload_tys = self.variant_payload_types(name, ty);
                for (sub_pat, sub_ty) in args.iter().zip(payload_tys.iter()) {
                    self.bind_pattern(sub_pat, sub_ty);
                }
            }
            Pattern::Wildcard(_)
            | Pattern::Int(_, _)
            | Pattern::Bool(_, _)
            | Pattern::String(_, _) => {}
        }
    }

    fn is_unit_variant(&self, name: &str, ty: &Type) -> bool {
        match ty {
            Type::Option(_) => name == "None",
            Type::Enum(ename) | Type::GenericEnum(ename, _) => self
                .enums
                .get(ename)
                .is_some_and(|vs| vs.iter().any(|(vn, ps)| vn == name && ps.is_empty())),
            _ => false,
        }
    }

    fn variant_payload_types(&self, name: &str, ty: &Type) -> Vec<Type> {
        match ty {
            Type::Option(inner) if name == "Some" => vec![(**inner).clone()],
            Type::Result(ok, _) if name == "Ok" => vec![(**ok).clone()],
            Type::Result(_, err) if name == "Err" => vec![(**err).clone()],
            Type::Enum(ename) => self
                .enums
                .get(ename)
                .and_then(|vs| vs.iter().find(|(vn, _)| vn == name))
                .map(|(_, ps)| ps.clone())
                .unwrap_or_default(),
            Type::GenericEnum(ename, args) => {
                let tparams = self.enum_params.get(ename).cloned().unwrap_or_default();
                let subst: HashMap<String, Type> =
                    tparams.into_iter().zip(args.iter().cloned()).collect();
                self.enums
                    .get(ename)
                    .and_then(|vs| vs.iter().find(|(vn, _)| vn == name))
                    .map(|(_, ps)| ps.iter().map(|t| substitute_type(t, &subst)).collect())
                    .unwrap_or_default()
            }
            _ => Vec::new(),
        }
    }

    fn check_exhaustiveness(&mut self, ty: &Type, arms: &[MatchArm], match_span: Span) {
        let mut has_wildcard = false;
        let mut covered = HashSet::new();
        for arm in arms {
            match &arm.pattern {
                Pattern::Wildcard(_) => has_wildcard = true,
                Pattern::Ident(name, _) => {
                    if self.is_unit_variant(name, ty) {
                        covered.insert(name.clone());
                    } else {
                        has_wildcard = true;
                    }
                }
                Pattern::Variant { name, .. } => {
                    covered.insert(name.clone());
                }
                _ => {}
            }
        }
        if has_wildcard {
            return;
        }
        let expected: Vec<String> = match ty {
            Type::Enum(ename) | Type::GenericEnum(ename, _) => self
                .enums
                .get(ename)
                .map(|vs| vs.iter().map(|(vn, _)| vn.clone()).collect())
                .unwrap_or_default(),
            Type::Option(_) => vec!["Some".to_string(), "None".to_string()],
            Type::Result(_, _) => vec!["Ok".to_string(), "Err".to_string()],
            _ => return,
        };
        let missing: Vec<String> = expected
            .into_iter()
            .filter(|v| !covered.contains(v))
            .collect();
        if !missing.is_empty() {
            let formatted: Vec<String> = missing.iter().map(|m| format!("`{m}`")).collect();
            self.diags.push(Diagnostic::error(
                "E0004",
                format!("non-exhaustive match: missing {}", formatted.join(", ")),
                match_span,
            ));
        }
    }
}

fn types_compatible(a: &Type, b: &Type) -> bool {
    match (a, b) {
        (Type::Unknown, _) | (_, Type::Unknown) => true,
        (Type::List(x), Type::List(y))
        | (Type::Set(x), Type::Set(y))
        | (Type::Task(x), Type::Task(y))
        | (Type::Channel(x), Type::Channel(y))
        | (Type::Option(x), Type::Option(y)) => types_compatible(x, y),
        (Type::Map(k1, v1), Type::Map(k2, v2)) => {
            types_compatible(k1, k2) && types_compatible(v1, v2)
        }
        (Type::Result(ok1, err1), Type::Result(ok2, err2)) => {
            types_compatible(ok1, ok2) && types_compatible(err1, err2)
        }
        (Type::GenericStruct(n1, a1), Type::GenericStruct(n2, a2))
        | (Type::GenericEnum(n1, a1), Type::GenericEnum(n2, a2)) => {
            n1 == n2
                && a1.len() == a2.len()
                && a1
                    .iter()
                    .zip(a2.iter())
                    .all(|(x, y)| types_compatible(x, y))
        }
        _ => a == b,
    }
}

fn substitute_type(ty: &Type, subst: &HashMap<String, Type>) -> Type {
    match ty {
        Type::Param(p) => subst.get(p).cloned().unwrap_or(Type::Unknown),
        Type::List(t) => Type::List(Box::new(substitute_type(t, subst))),
        Type::Set(t) => Type::Set(Box::new(substitute_type(t, subst))),
        Type::Task(t) => Type::Task(Box::new(substitute_type(t, subst))),
        Type::Channel(t) => Type::Channel(Box::new(substitute_type(t, subst))),
        Type::Map(k, v) => Type::Map(
            Box::new(substitute_type(k, subst)),
            Box::new(substitute_type(v, subst)),
        ),
        Type::Option(t) => Type::Option(Box::new(substitute_type(t, subst))),
        Type::Result(ok, err) => Type::Result(
            Box::new(substitute_type(ok, subst)),
            Box::new(substitute_type(err, subst)),
        ),
        Type::GenericStruct(n, args) => Type::GenericStruct(
            n.clone(),
            args.iter().map(|a| substitute_type(a, subst)).collect(),
        ),
        Type::GenericEnum(n, args) => Type::GenericEnum(
            n.clone(),
            args.iter().map(|a| substitute_type(a, subst)).collect(),
        ),
        other => other.clone(),
    }
}

fn infer_subst(pat: &Type, actual: &Type, subst: &mut HashMap<String, Type>) {
    match (pat, actual) {
        (Type::Param(p), _) => {
            subst.entry(p.clone()).or_insert_with(|| actual.clone());
        }
        (Type::List(p), Type::List(a))
        | (Type::Set(p), Type::Set(a))
        | (Type::Task(p), Type::Task(a))
        | (Type::Channel(p), Type::Channel(a))
        | (Type::Option(p), Type::Option(a)) => {
            infer_subst(p, a, subst);
        }
        (Type::Result(po, pe), Type::Result(ao, ae)) | (Type::Map(po, pe), Type::Map(ao, ae)) => {
            infer_subst(po, ao, subst);
            infer_subst(pe, ae, subst);
        }
        (Type::GenericStruct(pn, pa), Type::GenericStruct(an, aa))
        | (Type::GenericEnum(pn, pa), Type::GenericEnum(an, aa))
            if pn == an =>
        {
            for (p, a) in pa.iter().zip(aa.iter()) {
                infer_subst(p, a, subst);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::check;
    use ind_syntax::parse;
    use std::fs;
    use std::path::Path;

    #[test]
    fn rejects_question_mark_in_non_result_fn() {
        let src = "fn f(): Result<Int, String> { Ok(1) }\nfn main() { let x = f()? }\n";
        let prog = parse(src).expect("parse");
        let diags = check(&prog);
        assert!(
            diags.iter().any(|d| d.code == "E0005"),
            "expected E0005, got {diags:?}"
        );
    }

    #[test]
    fn all_conformance_programs_typecheck_cleanly() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/conformance");
        for entry in fs::read_dir(&dir).expect("read conformance dir") {
            let path = entry.expect("entry").path();
            if path.extension().and_then(|e| e.to_str()) != Some("ind") {
                continue;
            }
            let src = fs::read_to_string(&path).expect("read .ind");
            let prog = parse(&src).expect("parse");
            let diags = check(&prog);
            assert!(
                diags.is_empty(),
                "unexpected diagnostics in {}: {:?}",
                path.display(),
                diags
            );
        }
    }
}
