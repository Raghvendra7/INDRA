//! Tree-walking interpreter for IND-RA Core 0.

use std::collections::HashMap;
use std::fmt;

use ind_syntax::ast::*;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Int(i64),
    Float(f64),
    Bool(bool),
    String(String),
    Unit,
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Int(n) => write!(f, "{n}"),
            Value::Float(x) => write!(f, "{x}"),
            Value::Bool(b) => write!(f, "{b}"),
            Value::String(s) => write!(f, "{s}"),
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
    let mut interp = Interpreter {
        functions: HashMap::new(),
    };
    for item in &program.items {
        if let Item::Fn(f) = item {
            interp.functions.insert(f.name.clone(), f.clone());
        }
    }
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
                let ForIter::Range { start, end } = iter else {
                    return Err(RuntimeError::err("iterable `for` not implemented yet"));
                };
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
                for i in s..e {
                    env.push_scope();
                    env.define(var.clone(), Value::Int(i), false);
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
                let v = env
                    .get(name)
                    .cloned()
                    .ok_or_else(|| RuntimeError::err(format!("unknown name `{name}`")))?;
                Ok((v, Flow::None))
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
                if let Expr::Ident(name, _) = callee.as_ref() {
                    if name == "print" {
                        if arg_vals.len() != 1 {
                            return Err(RuntimeError::err("`print` expects 1 argument"));
                        }
                        println!("{}", arg_vals[0]);
                        return Ok((Value::Unit, Flow::None));
                    }
                    if name == "panic" {
                        let msg = arg_vals.first().map(|v| v.to_string()).unwrap_or_default();
                        return Err(RuntimeError::panic(msg));
                    }
                    if let Some(func) = self.functions.get(name).cloned() {
                        let val = self.call_fn(&func, arg_vals, env)?;
                        return Ok((val, Flow::None));
                    }
                    return Err(RuntimeError::err(format!("unknown function `{name}`")));
                }
                Err(RuntimeError::err("unsupported call target"))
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
            _ => Err(RuntimeError::err("expression kind not implemented yet")),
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
        (BinaryOp::Add, Value::String(a), Value::String(b)) => Ok(Value::String(a + &b)),
        (BinaryOp::Lt, Value::Int(a), Value::Int(b)) => Ok(Value::Bool(a < b)),
        (BinaryOp::LtEq, Value::Int(a), Value::Int(b)) => Ok(Value::Bool(a <= b)),
        (BinaryOp::Gt, Value::Int(a), Value::Int(b)) => Ok(Value::Bool(a > b)),
        (BinaryOp::GtEq, Value::Int(a), Value::Int(b)) => Ok(Value::Bool(a >= b)),
        (BinaryOp::Eq, a, b) => Ok(Value::Bool(a == b)),
        (BinaryOp::NotEq, a, b) => Ok(Value::Bool(a != b)),
        _ => Err(RuntimeError::err("invalid binary operands")),
    }
}
