//! Interpreter for IND-RA Core 0 (AST and MIR).

pub mod mir;
pub use mir::{run_mir, run_mir_debug, run_mir_fn, DebugCallFrame, DebugControl, DebugFrame};

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use ind_syntax::ast::*;

pub type TaskHandle = Arc<Mutex<Option<JoinHandle<Result<Value, RuntimeError>>>>>;
pub type ChannelState = Arc<(Mutex<VecDeque<Value>>, Condvar)>;

#[derive(Debug, Clone)]
pub enum Value {
    Int(i64),
    Float(f64),
    Bool(bool),
    String(String),
    Struct {
        name: String,
        fields: HashMap<String, Value>,
    },
    Variant {
        enum_name: String,
        variant: String,
        payload: Vec<Value>,
    },
    List(Arc<Mutex<Vec<Value>>>),
    Map(Arc<Mutex<Vec<(Value, Value)>>>),
    Set(Arc<Mutex<Vec<Value>>>),
    Closure {
        func: String,
        captures: Vec<Value>,
    },
    Task(TaskHandle),
    Channel(ChannelState),
    TcpListener(Arc<Mutex<Option<std::net::TcpListener>>>),
    TcpStream(Arc<Mutex<Option<std::net::TcpStream>>>),
    Unit,
}

impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Value::Int(a), Value::Int(b)) => a == b,
            (Value::Float(a), Value::Float(b)) => a == b,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::String(a), Value::String(b)) => a == b,
            (
                Value::Struct {
                    name: na,
                    fields: fa,
                },
                Value::Struct {
                    name: nb,
                    fields: fb,
                },
            ) => na == nb && fa == fb,
            (
                Value::Variant {
                    enum_name: ea,
                    variant: va,
                    payload: pa,
                },
                Value::Variant {
                    enum_name: eb,
                    variant: vb,
                    payload: pb,
                },
            ) => ea == eb && va == vb && pa == pb,
            (Value::List(a), Value::List(b)) => {
                Arc::ptr_eq(a, b) || *a.lock().unwrap() == *b.lock().unwrap()
            }
            (Value::Map(a), Value::Map(b)) => {
                Arc::ptr_eq(a, b) || *a.lock().unwrap() == *b.lock().unwrap()
            }
            (Value::Set(a), Value::Set(b)) => {
                Arc::ptr_eq(a, b) || *a.lock().unwrap() == *b.lock().unwrap()
            }
            (
                Value::Closure {
                    func: fa,
                    captures: ca,
                },
                Value::Closure {
                    func: fb,
                    captures: cb,
                },
            ) => fa == fb && ca == cb,
            (Value::Task(a), Value::Task(b)) => Arc::ptr_eq(a, b),
            (Value::Channel(a), Value::Channel(b)) => Arc::ptr_eq(a, b),
            (Value::TcpListener(a), Value::TcpListener(b)) => Arc::ptr_eq(a, b),
            (Value::TcpStream(a), Value::TcpStream(b)) => Arc::ptr_eq(a, b),
            (Value::Unit, Value::Unit) => true,
            _ => false,
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Int(n) => write!(f, "{n}"),
            Value::Float(x) => write!(f, "{x}"),
            Value::Bool(b) => write!(f, "{b}"),
            Value::String(s) => write!(f, "{s}"),
            Value::Struct { name, .. } => write!(f, "<struct {name}>"),
            Value::Variant {
                enum_name, variant, ..
            } => write!(f, "{enum_name}.{variant}"),
            Value::List(items) => write!(f, "<list len={}>", items.lock().unwrap().len()),
            Value::Map(items) => write!(f, "<map len={}>", items.lock().unwrap().len()),
            Value::Set(items) => write!(f, "<set len={}>", items.lock().unwrap().len()),
            Value::Closure { func, .. } => write!(f, "<fn {func}>"),
            Value::Task(_) => write!(f, "<task>"),
            Value::Channel(_) => write!(f, "<channel>"),
            Value::TcpListener(_) => write!(f, "<tcp_listener>"),
            Value::TcpStream(_) => write!(f, "<tcp_stream>"),
            Value::Unit => write!(f, "()"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct RuntimeError {
    pub message: String,
    pub is_panic: bool,
}

impl RuntimeError {
    fn panic(msg: impl Into<String>) -> Self {
        Self {
            message: msg.into(),
            is_panic: true,
        }
    }

    fn err(msg: impl Into<String>) -> Self {
        Self {
            message: msg.into(),
            is_panic: false,
        }
    }
}

enum Flow {
    None,
    Return(Value),
    Break,
    Continue,
}

#[derive(Debug, Clone)]
struct Binding {
    value: Value,
    mutable: bool,
}

struct Env {
    scopes: Vec<HashMap<String, Binding>>,
}

impl Env {
    fn new() -> Self {
        Self {
            scopes: vec![HashMap::new()],
        }
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn define(&mut self, name: String, value: Value, mutable: bool) {
        if let Some(top) = self.scopes.last_mut() {
            top.insert(name, Binding { value, mutable });
        }
    }

    fn get(&self, name: &str) -> Option<&Value> {
        for scope in self.scopes.iter().rev() {
            if let Some(b) = scope.get(name) {
                return Some(&b.value);
            }
        }
        None
    }

    fn assign(&mut self, name: &str, value: Value) -> Result<(), RuntimeError> {
        for scope in self.scopes.iter_mut().rev() {
            if let Some(b) = scope.get_mut(name) {
                if !b.mutable {
                    return Err(RuntimeError::err(format!(
                        "cannot assign to immutable variable `{name}`"
                    )));
                }
                b.value = value;
                return Ok(());
            }
        }
        Err(RuntimeError::err(format!("unknown variable `{name}`")))
    }
}

pub fn run(program: &Program) -> Result<(), RuntimeError> {
    run_with_args(program, &[])
}

pub fn run_with_args(program: &Program, args: &[String]) -> Result<(), RuntimeError> {
    let mut functions = HashMap::new();
    let mut enums = HashMap::new();
    let mut unit_variants = HashSet::new();
    unit_variants.insert("None".to_string());

    for item in &program.items {
        match item {
            Item::Fn(f) => {
                functions.insert(f.name.clone(), f.clone());
            }
            Item::Enum(e) => {
                for v in &e.variants {
                    if v.payload.is_empty() {
                        unit_variants.insert(v.name.clone());
                    }
                }
                enums.insert(e.name.clone(), e.clone());
            }
            Item::Struct(_) | Item::Import(_) | Item::Impl(_) | Item::Trait(_) => {}
        }
    }

    let interp = Interpreter {
        functions,
        enums,
        unit_variants,
        cli_args: args.to_vec(),
    };
    let main_fn = interp
        .functions
        .get("main")
        .cloned()
        .ok_or_else(|| RuntimeError::err("missing `main` function"))?;
    let mut env = Env::new();
    let _ = interp.call_fn(&main_fn, Vec::new(), &mut env)?;
    Ok(())
}

struct Interpreter {
    functions: HashMap<String, FnDef>,
    enums: HashMap<String, EnumDef>,
    unit_variants: HashSet<String>,
    cli_args: Vec<String>,
}

impl Interpreter {
    fn call_fn(
        &self,
        func: &FnDef,
        args: Vec<Value>,
        _caller_env: &mut Env,
    ) -> Result<Value, RuntimeError> {
        if func.params.len() != args.len() {
            return Err(RuntimeError::err(format!(
                "function `{}` expected {} args, got {}",
                func.name,
                func.params.len(),
                args.len()
            )));
        }
        let mut fn_env = Env::new();
        for (param, val) in func.params.iter().zip(args) {
            fn_env.define(param.name.clone(), val, false);
        }
        let (val, flow) = self.eval_block(&func.body, &mut fn_env)?;
        match flow {
            Flow::Return(v) => Ok(v),
            Flow::None => Ok(val),
            Flow::Break | Flow::Continue => {
                Err(RuntimeError::err("`break`/`continue` outside of loop"))
            }
        }
    }

    fn eval_block(&self, block: &Block, env: &mut Env) -> Result<(Value, Flow), RuntimeError> {
        env.push_scope();
        for stmt in &block.stmts {
            let flow = self.eval_stmt(stmt, env)?;
            if !matches!(flow, Flow::None) {
                env.pop_scope();
                return Ok((Value::Unit, flow));
            }
        }
        let val = if let Some(tail) = &block.tail {
            let (v, flow) = self.eval_expr(tail, env)?;
            if !matches!(flow, Flow::None) {
                env.pop_scope();
                return Ok((Value::Unit, flow));
            }
            v
        } else {
            Value::Unit
        };
        env.pop_scope();
        Ok((val, Flow::None))
    }

    fn eval_stmt(&self, stmt: &Stmt, env: &mut Env) -> Result<Flow, RuntimeError> {
        match stmt {
            Stmt::Let {
                mutable,
                name,
                value,
                ..
            } => {
                let (v, flow) = self.eval_expr(value, env)?;
                if !matches!(flow, Flow::None) {
                    return Ok(flow);
                }
                env.define(name.clone(), v, *mutable);
                Ok(Flow::None)
            }
            Stmt::LetStruct { .. } => Ok(Flow::None),
            Stmt::Assign { name, value, .. } => {
                let (v, flow) = self.eval_expr(value, env)?;
                if !matches!(flow, Flow::None) {
                    return Ok(flow);
                }
                env.assign(name, v)?;
                Ok(Flow::None)
            }
            Stmt::Return { value, .. } => {
                let v = if let Some(expr) = value {
                    let (v, flow) = self.eval_expr(expr, env)?;
                    if !matches!(flow, Flow::None) {
                        return Ok(flow);
                    }
                    v
                } else {
                    Value::Unit
                };
                Ok(Flow::Return(v))
            }
            Stmt::Break(_) => Ok(Flow::Break),
            Stmt::Continue(_) => Ok(Flow::Continue),
            Stmt::Defer(_) => Ok(Flow::None),
            Stmt::While { cond, body, .. } => {
                loop {
                    let (cv, flow) = self.eval_expr(cond, env)?;
                    if !matches!(flow, Flow::None) {
                        return Ok(flow);
                    }
                    let Value::Bool(b) = cv else {
                        return Err(RuntimeError::err("`while` condition must be Bool"));
                    };
                    if !b {
                        break;
                    }
                    let (_, bflow) = self.eval_block(body, env)?;
                    match bflow {
                        Flow::None | Flow::Continue => {}
                        Flow::Break => break,
                        Flow::Return(v) => return Ok(Flow::Return(v)),
                    }
                }
                Ok(Flow::None)
            }
            Stmt::Loop { body, .. } => {
                loop {
                    let (_, bflow) = self.eval_block(body, env)?;
                    match bflow {
                        Flow::None | Flow::Continue => {}
                        Flow::Break => break,
                        Flow::Return(v) => return Ok(Flow::Return(v)),
                    }
                }
                Ok(Flow::None)
            }
            Stmt::For {
                var, iter, body, ..
            } => {
                let items: Vec<Value> = match iter {
                    ForIter::Range { start, end } => {
                        let (sv, sflow) = self.eval_expr(start, env)?;
                        if !matches!(sflow, Flow::None) {
                            return Ok(sflow);
                        }
                        let (ev, eflow) = self.eval_expr(end, env)?;
                        if !matches!(eflow, Flow::None) {
                            return Ok(eflow);
                        }
                        let (Value::Int(s), Value::Int(e)) = (sv, ev) else {
                            return Err(RuntimeError::err("range bounds must be Int"));
                        };
                        (s..e).map(Value::Int).collect()
                    }
                    ForIter::Expr(expr) => {
                        let (v, flow) = self.eval_expr(expr, env)?;
                        if !matches!(flow, Flow::None) {
                            return Ok(flow);
                        }
                        let Value::List(list) = v else {
                            return Err(RuntimeError::err("`for..of` requires a List"));
                        };
                        let items = list.lock().unwrap().clone();
                        items
                    }
                };
                for item in items {
                    env.push_scope();
                    env.define(var.clone(), item, false);
                    let (_, bflow) = self.eval_block(body, env)?;
                    env.pop_scope();
                    match bflow {
                        Flow::None | Flow::Continue => {}
                        Flow::Break => break,
                        Flow::Return(v) => return Ok(Flow::Return(v)),
                    }
                }
                Ok(Flow::None)
            }
            Stmt::Expr(expr) => {
                let (_, flow) = self.eval_expr(expr, env)?;
                Ok(flow)
            }
        }
    }

    fn eval_expr(&self, expr: &Expr, env: &mut Env) -> Result<(Value, Flow), RuntimeError> {
        match expr {
            Expr::Int(n, _) => Ok((Value::Int(*n), Flow::None)),
            Expr::Float(x, _) => Ok((Value::Float(*x), Flow::None)),
            Expr::Bool(b, _) => Ok((Value::Bool(*b), Flow::None)),
            Expr::String(parts, _) => {
                let mut out = String::new();
                for part in parts {
                    match part {
                        ExprStringPart::Text(t) => out.push_str(t),
                        ExprStringPart::Expr(e) => {
                            let (v, flow) = self.eval_expr(e, env)?;
                            if !matches!(flow, Flow::None) {
                                return Ok((Value::Unit, flow));
                            }
                            out.push_str(&v.to_string());
                        }
                    }
                }
                Ok((Value::String(out), Flow::None))
            }
            Expr::Ident(name, _) => {
                if let Some(v) = env.get(name) {
                    return Ok((v.clone(), Flow::None));
                }
                if name == "None" {
                    return Ok((
                        Value::Variant {
                            enum_name: "Option".to_string(),
                            variant: "None".to_string(),
                            payload: Vec::new(),
                        },
                        Flow::None,
                    ));
                }
                Err(RuntimeError::err(format!("unknown name `{name}`")))
            }
            Expr::List(items, _) => {
                let mut vals = Vec::with_capacity(items.len());
                for item in items {
                    let (v, flow) = self.eval_expr(item, env)?;
                    if !matches!(flow, Flow::None) {
                        return Ok((Value::Unit, flow));
                    }
                    vals.push(v);
                }
                Ok((Value::List(Arc::new(Mutex::new(vals))), Flow::None))
            }
            Expr::StructLit { name, fields, .. } => {
                let mut map = HashMap::with_capacity(fields.len());
                for (fname, fexpr) in fields {
                    let (v, flow) = self.eval_expr(fexpr, env)?;
                    if !matches!(flow, Flow::None) {
                        return Ok((Value::Unit, flow));
                    }
                    map.insert(fname.clone(), v);
                }
                Ok((
                    Value::Struct {
                        name: name.clone(),
                        fields: map,
                    },
                    Flow::None,
                ))
            }
            Expr::Field { base, name, .. } => {
                if let Expr::Ident(enum_name, _) = base.as_ref() {
                    if self.enums.contains_key(enum_name) {
                        return Ok((
                            Value::Variant {
                                enum_name: enum_name.clone(),
                                variant: name.clone(),
                                payload: Vec::new(),
                            },
                            Flow::None,
                        ));
                    }
                }
                let (bval, flow) = self.eval_expr(base, env)?;
                if !matches!(flow, Flow::None) {
                    return Ok((Value::Unit, flow));
                }
                match bval {
                    Value::Struct { fields, .. } => {
                        let v = fields
                            .get(name)
                            .cloned()
                            .ok_or_else(|| RuntimeError::err(format!("unknown field `{name}`")))?;
                        Ok((v, Flow::None))
                    }
                    _ => Err(RuntimeError::err("field access on non-struct")),
                }
            }
            Expr::Index { base, index, .. } => {
                let (bval, bflow) = self.eval_expr(base, env)?;
                if !matches!(bflow, Flow::None) {
                    return Ok((Value::Unit, bflow));
                }
                let (ival, iflow) = self.eval_expr(index, env)?;
                if !matches!(iflow, Flow::None) {
                    return Ok((Value::Unit, iflow));
                }
                match (bval, ival) {
                    (Value::List(list), Value::Int(idx)) => {
                        let borrowed = list.lock().unwrap();
                        if idx < 0 || (idx as usize) >= borrowed.len() {
                            return Err(RuntimeError::panic(format!(
                                "index out of bounds: index {idx}, len {}",
                                borrowed.len()
                            )));
                        }
                        Ok((borrowed[idx as usize].clone(), Flow::None))
                    }
                    _ => Err(RuntimeError::err("invalid index operation")),
                }
            }
            Expr::Try { expr, .. } => {
                let (val, flow) = self.eval_expr(expr, env)?;
                if !matches!(flow, Flow::None) {
                    return Ok((Value::Unit, flow));
                }
                match val {
                    Value::Variant {
                        variant, payload, ..
                    } if variant == "Ok" && payload.len() == 1 => {
                        Ok((payload[0].clone(), Flow::None))
                    }
                    Value::Variant {
                        enum_name,
                        variant,
                        payload,
                    } if variant == "Err" => Ok((
                        Value::Unit,
                        Flow::Return(Value::Variant {
                            enum_name,
                            variant,
                            payload,
                        }),
                    )),
                    _ => Err(RuntimeError::err("`?` requires a Result value")),
                }
            }
            Expr::Unary { op, expr, .. } => {
                let (v, flow) = self.eval_expr(expr, env)?;
                if !matches!(flow, Flow::None) {
                    return Ok((Value::Unit, flow));
                }
                let res = match (op, v) {
                    (UnaryOp::Neg, Value::Int(n)) => Value::Int(
                        n.checked_neg()
                            .ok_or_else(|| RuntimeError::panic("integer overflow"))?,
                    ),
                    (UnaryOp::Neg, Value::Float(x)) => Value::Float(-x),
                    (UnaryOp::Not, Value::Bool(b)) => Value::Bool(!b),
                    _ => return Err(RuntimeError::err("invalid unary operand")),
                };
                Ok((res, Flow::None))
            }
            Expr::Binary {
                op, left, right, ..
            } => {
                if *op == BinaryOp::And {
                    let (lv, lflow) = self.eval_expr(left, env)?;
                    if !matches!(lflow, Flow::None) {
                        return Ok((Value::Unit, lflow));
                    }
                    let Value::Bool(lb) = lv else {
                        return Err(RuntimeError::err("`&&` requires Bool"));
                    };
                    if !lb {
                        return Ok((Value::Bool(false), Flow::None));
                    }
                    let (rv, rflow) = self.eval_expr(right, env)?;
                    if !matches!(rflow, Flow::None) {
                        return Ok((Value::Unit, rflow));
                    }
                    return Ok((rv, Flow::None));
                }
                if *op == BinaryOp::Or {
                    let (lv, lflow) = self.eval_expr(left, env)?;
                    if !matches!(lflow, Flow::None) {
                        return Ok((Value::Unit, lflow));
                    }
                    let Value::Bool(lb) = lv else {
                        return Err(RuntimeError::err("`||` requires Bool"));
                    };
                    if lb {
                        return Ok((Value::Bool(true), Flow::None));
                    }
                    let (rv, rflow) = self.eval_expr(right, env)?;
                    if !matches!(rflow, Flow::None) {
                        return Ok((Value::Unit, rflow));
                    }
                    return Ok((rv, Flow::None));
                }

                let (lv, lflow) = self.eval_expr(left, env)?;
                if !matches!(lflow, Flow::None) {
                    return Ok((Value::Unit, lflow));
                }
                let (rv, rflow) = self.eval_expr(right, env)?;
                if !matches!(rflow, Flow::None) {
                    return Ok((Value::Unit, rflow));
                }
                let res = eval_binary(*op, lv, rv)?;
                Ok((res, Flow::None))
            }
            Expr::Call { callee, args, .. } => {
                let mut arg_vals = Vec::with_capacity(args.len());
                for arg in args {
                    let (v, flow) = self.eval_expr(arg, env)?;
                    if !matches!(flow, Flow::None) {
                        return Ok((Value::Unit, flow));
                    }
                    arg_vals.push(v);
                }
                match callee.as_ref() {
                    Expr::Ident(name, _) => match name.as_str() {
                        "print" => {
                            if arg_vals.len() != 1 {
                                return Err(RuntimeError::err("`print` expects 1 argument"));
                            }
                            println!("{}", arg_vals[0]);
                            Ok((Value::Unit, Flow::None))
                        }
                        "panic" => {
                            let msg = arg_vals.first().map(|v| v.to_string()).unwrap_or_default();
                            Err(RuntimeError::panic(msg))
                        }
                        "args" => {
                            let items = self.cli_args.iter().cloned().map(Value::String).collect();
                            Ok((Value::List(Arc::new(Mutex::new(items))), Flow::None))
                        }
                        "read_stdin" => {
                            use std::io::Read;
                            let mut buf = String::new();
                            let res = match std::io::stdin().read_to_string(&mut buf) {
                                Ok(_) => Value::Variant {
                                    enum_name: "Result".to_string(),
                                    variant: "Ok".to_string(),
                                    payload: vec![Value::String(buf)],
                                },
                                Err(e) => Value::Variant {
                                    enum_name: "Result".to_string(),
                                    variant: "Err".to_string(),
                                    payload: vec![Value::String(e.to_string())],
                                },
                            };
                            Ok((res, Flow::None))
                        }
                        "read_file" => {
                            let Some(Value::String(path)) = arg_vals.first() else {
                                return Err(RuntimeError::err("`read_file` expects String path"));
                            };
                            let res = match std::fs::read_to_string(path) {
                                Ok(s) => Value::Variant {
                                    enum_name: "Result".to_string(),
                                    variant: "Ok".to_string(),
                                    payload: vec![Value::String(s)],
                                },
                                Err(e) => Value::Variant {
                                    enum_name: "Result".to_string(),
                                    variant: "Err".to_string(),
                                    payload: vec![Value::String(e.to_string())],
                                },
                            };
                            Ok((res, Flow::None))
                        }
                        "write_file" => {
                            let (Some(Value::String(path)), Some(Value::String(content))) =
                                (arg_vals.first(), arg_vals.get(1))
                            else {
                                return Err(RuntimeError::err(
                                    "`write_file` expects (String, String)",
                                ));
                            };
                            let res = match std::fs::write(path, content) {
                                Ok(()) => Value::Variant {
                                    enum_name: "Result".to_string(),
                                    variant: "Ok".to_string(),
                                    payload: vec![Value::Unit],
                                },
                                Err(e) => Value::Variant {
                                    enum_name: "Result".to_string(),
                                    variant: "Err".to_string(),
                                    payload: vec![Value::String(e.to_string())],
                                },
                            };
                            Ok((res, Flow::None))
                        }
                        "Some" => Ok((
                            Value::Variant {
                                enum_name: "Option".to_string(),
                                variant: "Some".to_string(),
                                payload: arg_vals,
                            },
                            Flow::None,
                        )),
                        "Ok" | "Err" => Ok((
                            Value::Variant {
                                enum_name: "Result".to_string(),
                                variant: name.clone(),
                                payload: arg_vals,
                            },
                            Flow::None,
                        )),
                        _ => {
                            if let Some(func) = self.functions.get(name).cloned() {
                                let val = self.call_fn(&func, arg_vals, env)?;
                                Ok((val, Flow::None))
                            } else {
                                Err(RuntimeError::err(format!("unknown function `{name}`")))
                            }
                        }
                    },
                    Expr::Field { base, name, .. } => {
                        if let Expr::Ident(enum_name, _) = base.as_ref() {
                            if self.enums.contains_key(enum_name) {
                                return Ok((
                                    Value::Variant {
                                        enum_name: enum_name.clone(),
                                        variant: name.clone(),
                                        payload: arg_vals,
                                    },
                                    Flow::None,
                                ));
                            }
                        }
                        let (bval, flow) = self.eval_expr(base, env)?;
                        if !matches!(flow, Flow::None) {
                            return Ok((Value::Unit, flow));
                        }
                        match (bval, name.as_str()) {
                            (Value::List(list), "len") => {
                                Ok((Value::Int(list.lock().unwrap().len() as i64), Flow::None))
                            }
                            (Value::List(list), "push") => {
                                let item = arg_vals.into_iter().next().ok_or_else(|| {
                                    RuntimeError::err("`push` expects 1 argument")
                                })?;
                                list.lock().unwrap().push(item);
                                Ok((Value::Unit, Flow::None))
                            }
                            (Value::String(s), "len") => {
                                Ok((Value::Int(s.len() as i64), Flow::None))
                            }
                            (Value::String(s), "lines") => {
                                let lines =
                                    s.lines().map(|l| Value::String(l.to_string())).collect();
                                Ok((Value::List(Arc::new(Mutex::new(lines))), Flow::None))
                            }
                            (Value::String(s), "contains") => {
                                let Some(Value::String(sub)) = arg_vals.first() else {
                                    return Err(RuntimeError::err("`contains` expects String"));
                                };
                                Ok((Value::Bool(s.contains(sub.as_str())), Flow::None))
                            }
                            _ => Err(RuntimeError::err(format!("unknown method `{name}`"))),
                        }
                    }
                    _ => Err(RuntimeError::err("unsupported call target")),
                }
            }
            Expr::Block(b) => self.eval_block(b, env),
            Expr::If {
                cond,
                then_branch,
                else_branch,
                ..
            } => {
                let (cv, cflow) = self.eval_expr(cond, env)?;
                if !matches!(cflow, Flow::None) {
                    return Ok((Value::Unit, cflow));
                }
                let Value::Bool(b) = cv else {
                    return Err(RuntimeError::err("`if` condition must be Bool"));
                };
                if b {
                    self.eval_block(then_branch, env)
                } else if let Some(eb) = else_branch {
                    self.eval_expr(eb, env)
                } else {
                    Ok((Value::Unit, Flow::None))
                }
            }
            Expr::Match {
                scrutinee, arms, ..
            } => {
                let (sval, sflow) = self.eval_expr(scrutinee, env)?;
                if !matches!(sflow, Flow::None) {
                    return Ok((Value::Unit, sflow));
                }
                for arm in arms {
                    let mut bindings = Vec::new();
                    if self.match_pattern(&arm.pattern, &sval, &mut bindings) {
                        env.push_scope();
                        for (bname, bval) in bindings {
                            env.define(bname, bval, false);
                        }
                        let res = self.eval_expr(&arm.body, env);
                        env.pop_scope();
                        return res;
                    }
                }
                Err(RuntimeError::panic("non-exhaustive match at runtime"))
            }
            Expr::Lambda { .. } => Err(RuntimeError::err("lambdas require MIR interpreter")),
        }
    }

    fn match_pattern(
        &self,
        pat: &Pattern,
        val: &Value,
        bindings: &mut Vec<(String, Value)>,
    ) -> bool {
        match pat {
            Pattern::Wildcard(_) => true,
            Pattern::Int(n, _) => matches!(val, Value::Int(v) if v == n),
            Pattern::Bool(b, _) => matches!(val, Value::Bool(v) if v == b),
            Pattern::String(s, _) => matches!(val, Value::String(v) if v == s),
            Pattern::Ident(name, _) => {
                if self.unit_variants.contains(name) {
                    matches!(
                        val,
                        Value::Variant {
                            variant,
                            payload,
                            ..
                        } if variant == name && payload.is_empty()
                    )
                } else {
                    bindings.push((name.clone(), val.clone()));
                    true
                }
            }
            Pattern::Variant { name, args, .. } => {
                if let Value::Variant {
                    variant, payload, ..
                } = val
                {
                    if variant == name && payload.len() == args.len() {
                        for (sub_pat, sub_val) in args.iter().zip(payload.iter()) {
                            if !self.match_pattern(sub_pat, sub_val, bindings) {
                                return false;
                            }
                        }
                        return true;
                    }
                }
                false
            }
        }
    }
}

fn eval_binary(op: BinaryOp, left: Value, right: Value) -> Result<Value, RuntimeError> {
    match (op, left, right) {
        (BinaryOp::Add, Value::Int(a), Value::Int(b)) => Ok(Value::Int(
            a.checked_add(b)
                .ok_or_else(|| RuntimeError::panic("integer overflow"))?,
        )),
        (BinaryOp::Sub, Value::Int(a), Value::Int(b)) => Ok(Value::Int(
            a.checked_sub(b)
                .ok_or_else(|| RuntimeError::panic("integer overflow"))?,
        )),
        (BinaryOp::Mul, Value::Int(a), Value::Int(b)) => Ok(Value::Int(
            a.checked_mul(b)
                .ok_or_else(|| RuntimeError::panic("integer overflow"))?,
        )),
        (BinaryOp::Div, Value::Int(a), Value::Int(b)) => {
            if b == 0 {
                return Err(RuntimeError::panic("division by zero"));
            }
            Ok(Value::Int(
                a.checked_div(b)
                    .ok_or_else(|| RuntimeError::panic("integer overflow"))?,
            ))
        }
        (BinaryOp::Rem, Value::Int(a), Value::Int(b)) => {
            if b == 0 {
                return Err(RuntimeError::panic("division by zero"));
            }
            Ok(Value::Int(
                a.checked_rem(b)
                    .ok_or_else(|| RuntimeError::panic("integer overflow"))?,
            ))
        }
        (BinaryOp::Add, Value::Float(a), Value::Float(b)) => Ok(Value::Float(a + b)),
        (BinaryOp::Sub, Value::Float(a), Value::Float(b)) => Ok(Value::Float(a - b)),
        (BinaryOp::Mul, Value::Float(a), Value::Float(b)) => Ok(Value::Float(a * b)),
        (BinaryOp::Div, Value::Float(a), Value::Float(b)) => Ok(Value::Float(a / b)),
        (BinaryOp::Rem, Value::Float(a), Value::Float(b)) => Ok(Value::Float(a % b)),
        (BinaryOp::Add, Value::String(a), Value::String(b)) => Ok(Value::String(a + &b)),
        (BinaryOp::Lt, Value::Int(a), Value::Int(b)) => Ok(Value::Bool(a < b)),
        (BinaryOp::LtEq, Value::Int(a), Value::Int(b)) => Ok(Value::Bool(a <= b)),
        (BinaryOp::Gt, Value::Int(a), Value::Int(b)) => Ok(Value::Bool(a > b)),
        (BinaryOp::GtEq, Value::Int(a), Value::Int(b)) => Ok(Value::Bool(a >= b)),
        (BinaryOp::Lt, Value::Float(a), Value::Float(b)) => Ok(Value::Bool(a < b)),
        (BinaryOp::LtEq, Value::Float(a), Value::Float(b)) => Ok(Value::Bool(a <= b)),
        (BinaryOp::Gt, Value::Float(a), Value::Float(b)) => Ok(Value::Bool(a > b)),
        (BinaryOp::GtEq, Value::Float(a), Value::Float(b)) => Ok(Value::Bool(a >= b)),
        (BinaryOp::Eq, a, b) => Ok(Value::Bool(a == b)),
        (BinaryOp::NotEq, a, b) => Ok(Value::Bool(a != b)),
        _ => Err(RuntimeError::err("invalid binary operands")),
    }
}
