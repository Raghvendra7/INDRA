//! MIR interpreter for IND-RA Core 0.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex};

use ind_mir::{MirFn, MirProgram, MirStmt, MirStrPart, Operand, Rvalue, Terminator};
use ind_syntax::ast::UnaryOp;

use crate::{eval_binary, RuntimeError, Value};

#[derive(Debug, Clone)]
pub struct DebugCallFrame {
    pub fn_name: String,
    pub line: usize,
    pub locals: Vec<(String, String)>,
}

#[derive(Debug, Clone)]
pub struct DebugFrame {
    pub fn_name: String,
    pub block: usize,
    pub stmt_idx: usize,
    pub line: usize,
    pub locals: Vec<(String, String)>,
    pub stack: Vec<DebugCallFrame>,
    pub exception: Option<(String, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DebugControl {
    Continue,
    Stop,
}

pub fn run_mir(program: &MirProgram, args: &[String]) -> Result<(), RuntimeError> {
    run_mir_fn(program, "main", args)
}

fn parse_debug_value(raw: &str, existing: &Value) -> Value {
    let s = raw.trim();
    match existing {
        Value::Int(_) => s
            .parse::<i64>()
            .map(Value::Int)
            .unwrap_or_else(|_| existing.clone()),
        Value::Float(_) => s
            .parse::<f64>()
            .map(Value::Float)
            .unwrap_or_else(|_| existing.clone()),
        Value::Bool(_) => match s {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            _ => existing.clone(),
        },
        Value::String(_) => Value::String(s.trim_matches('"').to_string()),
        _ => {
            if let Ok(i) = s.parse::<i64>() {
                Value::Int(i)
            } else if s == "true" {
                Value::Bool(true)
            } else if s == "false" {
                Value::Bool(false)
            } else {
                Value::String(s.trim_matches('"').to_string())
            }
        }
    }
}

pub fn run_mir_debug<F>(
    program: &MirProgram,
    args: &[String],
    mut hook: F,
) -> Result<(), RuntimeError>
where
    F: FnMut(&DebugFrame, &mut Vec<(String, String)>) -> DebugControl,
{
    let mut functions = HashMap::new();
    for f in &program.functions {
        functions.insert(f.name.clone(), f);
    }
    let entry_fn = functions
        .get("main")
        .copied()
        .ok_or_else(|| RuntimeError::err("missing `main` function"))?;
    let mut interp = MirInterp {
        program,
        functions,
        cli_args: args.to_vec(),
        debug: Some(&mut hook),
        debug_stack: Vec::new(),
    };
    let _ = interp.call_fn(entry_fn, Vec::new())?;
    Ok(())
}

pub fn run_mir_fn(
    program: &MirProgram,
    fn_name: &str,
    args: &[String],
) -> Result<(), RuntimeError> {
    let mut functions = HashMap::new();
    for f in &program.functions {
        functions.insert(f.name.clone(), f);
    }
    let entry_fn = functions
        .get(fn_name)
        .copied()
        .ok_or_else(|| RuntimeError::err(format!("missing `{fn_name}` function")))?;
    let mut interp = MirInterp {
        program,
        functions,
        cli_args: args.to_vec(),
        debug: None,
        debug_stack: Vec::new(),
    };
    let _ = interp.call_fn(entry_fn, Vec::new())?;
    Ok(())
}

type DebugHook<'d> = &'d mut dyn FnMut(&DebugFrame, &mut Vec<(String, String)>) -> DebugControl;

struct MirInterp<'a, 'd> {
    program: &'a MirProgram,
    functions: HashMap<String, &'a MirFn>,
    cli_args: Vec<String>,
    debug: Option<DebugHook<'d>>,
    debug_stack: Vec<DebugCallFrame>,
}

impl<'a, 'd> MirInterp<'a, 'd> {
    fn call_fn(&mut self, func: &MirFn, args: Vec<Value>) -> Result<Value, RuntimeError> {
        let pushed_debug = self.debug.is_some();
        if pushed_debug {
            self.debug_stack.push(DebugCallFrame {
                fn_name: func.name.clone(),
                line: 0,
                locals: Vec::new(),
            });
        }
        let res = self.call_fn_inner(func, args);
        if pushed_debug {
            self.debug_stack.pop();
        }
        res
    }

    fn call_fn_inner(&mut self, func: &MirFn, args: Vec<Value>) -> Result<Value, RuntimeError> {
        let mut locals = vec![Value::Unit; func.locals.len()];
        for ((id, _), val) in func.params.iter().zip(args) {
            locals[id.0] = val;
        }
        let mut bb = 0usize;
        loop {
            let block = &func.blocks[bb];
            for (stmt_idx, stmt) in block.stmts.iter().enumerate() {
                if self.debug.is_some() {
                    let mut live = Vec::new();
                    for (idx, loc) in func.locals.iter().enumerate() {
                        if let Some(name) = &loc.name {
                            if !name.starts_with('_') {
                                live.push((name.clone(), format!("{}", locals[idx])));
                            }
                        }
                    }
                    let line = block.stmt_lines.get(stmt_idx).copied().unwrap_or(0);
                    if let Some(top) = self.debug_stack.last_mut() {
                        top.line = line;
                        top.locals = live.clone();
                    }
                    let stack: Vec<DebugCallFrame> =
                        self.debug_stack.iter().rev().cloned().collect();
                    let exception = match stmt {
                        MirStmt::Panic(op) => {
                            let msg = self
                                .eval_op(op, &locals)
                                .map(|v| format!("{v}"))
                                .unwrap_or_else(|_| "panic".to_string());
                            Some(("panic".to_string(), msg))
                        }
                        MirStmt::Assign(_, Rvalue::ResultErr { val, .. }) => {
                            let msg = self
                                .eval_op(val, &locals)
                                .map(|v| format!("{v}"))
                                .unwrap_or_else(|_| "Err".to_string());
                            Some(("err".to_string(), msg))
                        }
                        _ => None,
                    };
                    let frame = DebugFrame {
                        fn_name: func.name.clone(),
                        block: bb,
                        stmt_idx,
                        line,
                        locals: live,
                        stack,
                        exception,
                    };
                    if let Some(hook) = self.debug.as_deref_mut() {
                        let mut mutations = Vec::new();
                        let ctrl = hook(&frame, &mut mutations);
                        for (mname, mval) in mutations {
                            for (idx, loc) in func.locals.iter().enumerate() {
                                if loc.name.as_deref() == Some(mname.as_str()) {
                                    locals[idx] = parse_debug_value(&mval, &locals[idx]);
                                }
                            }
                        }
                        if ctrl == DebugControl::Stop {
                            return Err(RuntimeError::err("debug session aborted"));
                        }
                    }
                }
                match stmt {
                    MirStmt::Assign(id, rval) => {
                        locals[id.0] = self.eval_rvalue(rval, &locals)?;
                    }
                    MirStmt::Call { dst, callee, args } => {
                        let arg_vals: Vec<Value> = args
                            .iter()
                            .map(|a| self.eval_op(a, &locals))
                            .collect::<Result<_, _>>()?;
                        let res = self.eval_call(callee, arg_vals)?;
                        if let Some(d) = dst {
                            locals[d.0] = res;
                        }
                    }
                    MirStmt::CallClosure {
                        dst, callee, args, ..
                    } => {
                        let Value::Closure { func, captures } = self.eval_op(callee, &locals)?
                        else {
                            return Err(RuntimeError::err("CallClosure on non-Closure"));
                        };
                        let mut full_args = captures;
                        for (a, _) in args {
                            full_args.push(self.eval_op(a, &locals)?);
                        }
                        let target = self.functions.get(&func).copied().ok_or_else(|| {
                            RuntimeError::err(format!("unknown closure `{func}`"))
                        })?;
                        let res = self.call_fn(target, full_args)?;
                        if let Some(d) = dst {
                            locals[d.0] = res;
                        }
                    }
                    MirStmt::ListPush { list, item } => {
                        let lval = self.eval_op(list, &locals)?;
                        let ival = self.eval_op(item, &locals)?;
                        if let Value::List(l) = lval {
                            l.lock().unwrap().push(ival);
                        } else {
                            return Err(RuntimeError::err("`push` on non-List"));
                        }
                    }
                    MirStmt::MapSet { map, key, val } => {
                        let mval = self.eval_op(map, &locals)?;
                        let kval = self.eval_op(key, &locals)?;
                        let vval = self.eval_op(val, &locals)?;
                        if let Value::Map(entries) = mval {
                            let mut entries = entries.lock().unwrap();
                            if let Some((_, existing)) =
                                entries.iter_mut().find(|(ek, _)| map_key_eq(ek, &kval))
                            {
                                *existing = vval;
                            } else {
                                entries.push((kval, vval));
                            }
                        } else {
                            return Err(RuntimeError::err("`set` on non-Map"));
                        }
                    }
                    MirStmt::ChannelSend { ch, val, .. } => {
                        let Value::Channel(state) = self.eval_op(ch, &locals)? else {
                            return Err(RuntimeError::err("ChannelSend on non-Channel"));
                        };
                        let v = self.eval_op(val, &locals)?;
                        let (mu, cv) = &*state;
                        mu.lock().unwrap().push_back(v);
                        cv.notify_one();
                    }
                    MirStmt::SetInsert { set, item } => {
                        let Value::Set(entries) = self.eval_op(set, &locals)? else {
                            return Err(RuntimeError::err("insert on non-Set"));
                        };
                        let ival = self.eval_op(item, &locals)?;
                        let mut guard = entries.lock().unwrap();
                        if !guard.iter().any(|e| map_key_eq(e, &ival)) {
                            guard.push(ival);
                        }
                    }
                    MirStmt::Print(op, _) => {
                        let val = self.eval_op(op, &locals)?;
                        println!("{val}");
                    }
                    MirStmt::Panic(op) => {
                        let val = self.eval_op(op, &locals)?;
                        return Err(RuntimeError::panic(val.to_string()));
                    }
                    MirStmt::Retain(_) | MirStmt::Release(_) => {}
                }
            }
            match &block.term {
                Terminator::Goto(next) => bb = next.0,
                Terminator::Branch {
                    cond,
                    then_bb,
                    else_bb,
                } => {
                    let Value::Bool(b) = self.eval_op(cond, &locals)? else {
                        return Err(RuntimeError::err("branch condition must be Bool"));
                    };
                    bb = if b { then_bb.0 } else { else_bb.0 };
                }
                Terminator::Return(op) => {
                    return match op {
                        Some(o) => self.eval_op(o, &locals),
                        None => Ok(Value::Unit),
                    };
                }
                Terminator::Unreachable => {
                    return Err(RuntimeError::panic("entered unreachable code"));
                }
            }
        }
    }

    fn eval_call(&mut self, callee: &str, arg_vals: Vec<Value>) -> Result<Value, RuntimeError> {
        match callee {
            "args" => {
                let items = self.cli_args.iter().cloned().map(Value::String).collect();
                Ok(Value::List(Arc::new(Mutex::new(items))))
            }
            "read_stdin" => {
                use std::io::Read;
                let mut buf = String::new();
                Ok(match std::io::stdin().read_to_string(&mut buf) {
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
                })
            }
            "read_file" => {
                let Some(Value::String(path)) = arg_vals.first() else {
                    return Err(RuntimeError::err("`read_file` expects String path"));
                };
                Ok(match std::fs::read_to_string(path) {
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
                })
            }
            "write_file" => {
                let (Some(Value::String(path)), Some(Value::String(content))) =
                    (arg_vals.first(), arg_vals.get(1))
                else {
                    return Err(RuntimeError::err("`write_file` expects (String, String)"));
                };
                Ok(match std::fs::write(path, content) {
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
                })
            }
            "env_var" => {
                let Some(Value::String(key)) = arg_vals.first() else {
                    return Err(RuntimeError::err("`env_var` expects String"));
                };
                Ok(match std::env::var(key) {
                    Ok(v) => Value::Variant {
                        enum_name: "Option".to_string(),
                        variant: "Some".to_string(),
                        payload: vec![Value::String(v)],
                    },
                    Err(_) => Value::Variant {
                        enum_name: "Option".to_string(),
                        variant: "None".to_string(),
                        payload: Vec::new(),
                    },
                })
            }
            "json_get" => {
                let (Some(Value::String(json)), Some(Value::String(key))) =
                    (arg_vals.first(), arg_vals.get(1))
                else {
                    return Err(RuntimeError::err("`json_get` expects (String, String)"));
                };
                Ok(match json_get_str(json, key) {
                    Ok(v) => Value::Variant {
                        enum_name: "Result".to_string(),
                        variant: "Ok".to_string(),
                        payload: vec![Value::String(v)],
                    },
                    Err(e) => Value::Variant {
                        enum_name: "Result".to_string(),
                        variant: "Err".to_string(),
                        payload: vec![Value::String(e)],
                    },
                })
            }
            "parse_int" => {
                let Some(Value::String(s)) = arg_vals.first() else {
                    return Err(RuntimeError::err("`parse_int` expects String"));
                };
                Ok(match s.parse::<i64>() {
                    Ok(n) => Value::Variant {
                        enum_name: "Result".to_string(),
                        variant: "Ok".to_string(),
                        payload: vec![Value::Int(n)],
                    },
                    Err(e) => Value::Variant {
                        enum_name: "Result".to_string(),
                        variant: "Err".to_string(),
                        payload: vec![Value::String(e.to_string())],
                    },
                })
            }
            "file_exists" => {
                let Some(Value::String(p)) = arg_vals.first() else {
                    return Err(RuntimeError::err("`file_exists` expects String"));
                };
                Ok(Value::Bool(std::path::Path::new(p).exists()))
            }
            "list_dir" => {
                let Some(Value::String(p)) = arg_vals.first() else {
                    return Err(RuntimeError::err("`list_dir` expects String"));
                };
                Ok(match std::fs::read_dir(p) {
                    Ok(rd) => {
                        let mut names: Vec<Value> = rd
                            .filter_map(|e| e.ok())
                            .map(|e| Value::String(e.file_name().to_string_lossy().to_string()))
                            .collect();
                        names.sort_by_key(|a| a.to_string());
                        Value::Variant {
                            enum_name: "Result".to_string(),
                            variant: "Ok".to_string(),
                            payload: vec![Value::List(Arc::new(Mutex::new(names)))],
                        }
                    }
                    Err(e) => Value::Variant {
                        enum_name: "Result".to_string(),
                        variant: "Err".to_string(),
                        payload: vec![Value::String(e.to_string())],
                    },
                })
            }
            "exec" => {
                let Some(Value::String(cmd)) = arg_vals.first() else {
                    return Err(RuntimeError::err("`exec` expects String"));
                };
                Ok(
                    match std::process::Command::new("/bin/sh")
                        .arg("-c")
                        .arg(cmd)
                        .output()
                    {
                        Ok(out) if out.status.success() => Value::Variant {
                            enum_name: "Result".to_string(),
                            variant: "Ok".to_string(),
                            payload: vec![Value::String(
                                String::from_utf8_lossy(&out.stdout).to_string(),
                            )],
                        },
                        Ok(out) => Value::Variant {
                            enum_name: "Result".to_string(),
                            variant: "Err".to_string(),
                            payload: vec![Value::String(
                                String::from_utf8_lossy(&out.stderr).to_string(),
                            )],
                        },
                        Err(e) => Value::Variant {
                            enum_name: "Result".to_string(),
                            variant: "Err".to_string(),
                            payload: vec![Value::String(e.to_string())],
                        },
                    },
                )
            }
            "exit" => {
                let Some(Value::Int(code)) = arg_vals.first() else {
                    return Err(RuntimeError::err("`exit` expects Int"));
                };
                std::process::exit(*code as i32);
            }
            "now_ms" => {
                let ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as i64)
                    .unwrap_or(0);
                Ok(Value::Int(ms))
            }
            "sleep_ms" => {
                let Some(Value::Int(ms)) = arg_vals.first() else {
                    return Err(RuntimeError::err("`sleep_ms` expects Int"));
                };
                if *ms > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(*ms as u64));
                }
                Ok(Value::Unit)
            }
            "abs" => {
                let Some(Value::Int(x)) = arg_vals.first() else {
                    return Err(RuntimeError::err("`abs` expects Int"));
                };
                Ok(Value::Int(x.saturating_abs()))
            }
            "min" => {
                let (Some(Value::Int(a)), Some(Value::Int(b))) =
                    (arg_vals.first(), arg_vals.get(1))
                else {
                    return Err(RuntimeError::err("`min` expects (Int, Int)"));
                };
                Ok(Value::Int((*a).min(*b)))
            }
            "max" => {
                let (Some(Value::Int(a)), Some(Value::Int(b))) =
                    (arg_vals.first(), arg_vals.get(1))
                else {
                    return Err(RuntimeError::err("`max` expects (Int, Int)"));
                };
                Ok(Value::Int((*a).max(*b)))
            }
            "parse_float" => {
                let Some(Value::String(s)) = arg_vals.first() else {
                    return Err(RuntimeError::err("`parse_float` expects String"));
                };
                Ok(match s.trim().parse::<f64>() {
                    Ok(x) => Value::Variant {
                        enum_name: "Result".to_string(),
                        variant: "Ok".to_string(),
                        payload: vec![Value::Float(x)],
                    },
                    Err(e) => Value::Variant {
                        enum_name: "Result".to_string(),
                        variant: "Err".to_string(),
                        payload: vec![Value::String(e.to_string())],
                    },
                })
            }
            "int_to_float" => {
                let Some(Value::Int(n)) = arg_vals.first() else {
                    return Err(RuntimeError::err("`int_to_float` expects Int"));
                };
                Ok(Value::Float(*n as f64))
            }
            "float_to_int" => {
                let Some(Value::Float(x)) = arg_vals.first() else {
                    return Err(RuntimeError::err("`float_to_int` expects Float"));
                };
                Ok(Value::Int(*x as i64))
            }
            "append_file" => {
                let (Some(Value::String(p)), Some(Value::String(c))) =
                    (arg_vals.first(), arg_vals.get(1))
                else {
                    return Err(RuntimeError::err("`append_file` expects (String, String)"));
                };
                use std::io::Write;
                let res = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(p)
                    .and_then(|mut f| f.write_all(c.as_bytes()));
                Ok(match res {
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
                })
            }
            "remove_file" => {
                let Some(Value::String(p)) = arg_vals.first() else {
                    return Err(RuntimeError::err("`remove_file` expects String"));
                };
                Ok(match std::fs::remove_file(p) {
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
                })
            }
            "create_dir" => {
                let Some(Value::String(p)) = arg_vals.first() else {
                    return Err(RuntimeError::err("`create_dir` expects String"));
                };
                Ok(match std::fs::create_dir_all(p) {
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
                })
            }
            "tcp_listen" => {
                let Some(Value::String(addr)) = arg_vals.first() else {
                    return Err(RuntimeError::err("`tcp_listen` expects String"));
                };
                Ok(match std::net::TcpListener::bind(addr) {
                    Ok(l) => Value::Variant {
                        enum_name: "Result".to_string(),
                        variant: "Ok".to_string(),
                        payload: vec![Value::TcpListener(Arc::new(Mutex::new(Some(l))))],
                    },
                    Err(e) => Value::Variant {
                        enum_name: "Result".to_string(),
                        variant: "Err".to_string(),
                        payload: vec![Value::String(e.to_string())],
                    },
                })
            }
            "tcp_connect" => {
                let Some(Value::String(addr)) = arg_vals.first() else {
                    return Err(RuntimeError::err("`tcp_connect` expects String"));
                };
                Ok(match std::net::TcpStream::connect(addr) {
                    Ok(s) => Value::Variant {
                        enum_name: "Result".to_string(),
                        variant: "Ok".to_string(),
                        payload: vec![Value::TcpStream(Arc::new(Mutex::new(Some(s))))],
                    },
                    Err(e) => Value::Variant {
                        enum_name: "Result".to_string(),
                        variant: "Err".to_string(),
                        payload: vec![Value::String(e.to_string())],
                    },
                })
            }
            "__tcp_listener_port" => {
                let Some(Value::TcpListener(l)) = arg_vals.first() else {
                    return Err(RuntimeError::err("port on non-TcpListener"));
                };
                let port = l
                    .lock()
                    .unwrap()
                    .as_ref()
                    .and_then(|lst| lst.local_addr().ok())
                    .map(|a| a.port() as i64)
                    .unwrap_or(0);
                Ok(Value::Int(port))
            }
            "__tcp_listener_accept" => {
                let Some(Value::TcpListener(l)) = arg_vals.first() else {
                    return Err(RuntimeError::err("accept on non-TcpListener"));
                };
                let cloned = l
                    .lock()
                    .unwrap()
                    .as_ref()
                    .and_then(|lst| lst.try_clone().ok());
                let Some(lst) = cloned else {
                    return Ok(Value::Variant {
                        enum_name: "Result".to_string(),
                        variant: "Err".to_string(),
                        payload: vec![Value::String("listener closed".to_string())],
                    });
                };
                Ok(match lst.accept() {
                    Ok((stream, _)) => Value::Variant {
                        enum_name: "Result".to_string(),
                        variant: "Ok".to_string(),
                        payload: vec![Value::TcpStream(Arc::new(Mutex::new(Some(stream))))],
                    },
                    Err(e) => Value::Variant {
                        enum_name: "Result".to_string(),
                        variant: "Err".to_string(),
                        payload: vec![Value::String(e.to_string())],
                    },
                })
            }
            "__tcp_listener_close" => {
                if let Some(Value::TcpListener(l)) = arg_vals.first() {
                    *l.lock().unwrap() = None;
                }
                Ok(Value::Unit)
            }
            "__tcp_stream_write" => {
                use std::io::Write;
                let (Some(Value::TcpStream(s)), Some(Value::String(data))) =
                    (arg_vals.first(), arg_vals.get(1))
                else {
                    return Err(RuntimeError::err("write on non-TcpStream"));
                };
                let mut guard = s.lock().unwrap();
                let Some(stream) = guard.as_mut() else {
                    return Ok(Value::Variant {
                        enum_name: "Result".to_string(),
                        variant: "Err".to_string(),
                        payload: vec![Value::String("stream closed".to_string())],
                    });
                };
                Ok(match stream.write_all(data.as_bytes()) {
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
                })
            }
            "__tcp_stream_read" => {
                use std::io::Read;
                let Some(Value::TcpStream(s)) = arg_vals.first() else {
                    return Err(RuntimeError::err("read on non-TcpStream"));
                };
                let mut guard = s.lock().unwrap();
                let Some(stream) = guard.as_mut() else {
                    return Ok(Value::Variant {
                        enum_name: "Result".to_string(),
                        variant: "Err".to_string(),
                        payload: vec![Value::String("stream closed".to_string())],
                    });
                };
                let mut buf = [0u8; 4096];
                Ok(match stream.read(&mut buf) {
                    Ok(n) => Value::Variant {
                        enum_name: "Result".to_string(),
                        variant: "Ok".to_string(),
                        payload: vec![Value::String(
                            String::from_utf8_lossy(&buf[..n]).to_string(),
                        )],
                    },
                    Err(e) => Value::Variant {
                        enum_name: "Result".to_string(),
                        variant: "Err".to_string(),
                        payload: vec![Value::String(e.to_string())],
                    },
                })
            }
            "__tcp_stream_close" => {
                if let Some(Value::TcpStream(s)) = arg_vals.first() {
                    *s.lock().unwrap() = None;
                }
                Ok(Value::Unit)
            }
            _ => {
                let func = self
                    .functions
                    .get(callee)
                    .copied()
                    .ok_or_else(|| RuntimeError::err(format!("unknown function `{callee}`")))?;
                self.call_fn(func, arg_vals)
            }
        }
    }

    fn eval_op(&self, op: &Operand, locals: &[Value]) -> Result<Value, RuntimeError> {
        Ok(match op {
            Operand::Copy(id) => locals[id.0].clone(),
            Operand::Int(n) => Value::Int(*n),
            Operand::Float(x) => Value::Float(*x),
            Operand::Bool(b) => Value::Bool(*b),
            Operand::Str(s) => Value::String(s.clone()),
            Operand::Unit => Value::Unit,
        })
    }

    fn eval_rvalue(&self, rval: &Rvalue, locals: &[Value]) -> Result<Value, RuntimeError> {
        match rval {
            Rvalue::Use(op) => self.eval_op(op, locals),
            Rvalue::Unary(op, inner, _) => {
                let v = self.eval_op(inner, locals)?;
                match (op, v) {
                    (UnaryOp::Neg, Value::Int(n)) => Ok(Value::Int(
                        n.checked_neg()
                            .ok_or_else(|| RuntimeError::panic("integer overflow"))?,
                    )),
                    (UnaryOp::Neg, Value::Float(x)) => Ok(Value::Float(-x)),
                    (UnaryOp::Not, Value::Bool(b)) => Ok(Value::Bool(!b)),
                    _ => Err(RuntimeError::err("invalid unary operand")),
                }
            }
            Rvalue::Binary {
                op, left, right, ..
            } => {
                let l = self.eval_op(left, locals)?;
                let r = self.eval_op(right, locals)?;
                eval_binary(*op, l, r)
            }
            Rvalue::StructLit { name, fields } => {
                let mut map = HashMap::with_capacity(fields.len());
                for (k, v) in fields {
                    map.insert(k.clone(), self.eval_op(v, locals)?);
                }
                Ok(Value::Struct {
                    name: name.clone(),
                    fields: map,
                })
            }
            Rvalue::Field { base, field, .. } => {
                let Value::Struct { fields, .. } = self.eval_op(base, locals)? else {
                    return Err(RuntimeError::err("field access on non-struct"));
                };
                fields
                    .get(field)
                    .cloned()
                    .ok_or_else(|| RuntimeError::err(format!("unknown field `{field}`")))
            }
            Rvalue::EnumVariant {
                enum_name,
                variant,
                payload,
            } => {
                let ps = payload
                    .iter()
                    .map(|p| self.eval_op(p, locals))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(Value::Variant {
                    enum_name: enum_name.clone(),
                    variant: variant.clone(),
                    payload: ps,
                })
            }
            Rvalue::OptionSome(op, _) => Ok(Value::Variant {
                enum_name: "Option".to_string(),
                variant: "Some".to_string(),
                payload: vec![self.eval_op(op, locals)?],
            }),
            Rvalue::OptionNone(_) => Ok(Value::Variant {
                enum_name: "Option".to_string(),
                variant: "None".to_string(),
                payload: Vec::new(),
            }),
            Rvalue::ResultOk { val, .. } => Ok(Value::Variant {
                enum_name: "Result".to_string(),
                variant: "Ok".to_string(),
                payload: vec![self.eval_op(val, locals)?],
            }),
            Rvalue::ResultErr { val, .. } => Ok(Value::Variant {
                enum_name: "Result".to_string(),
                variant: "Err".to_string(),
                payload: vec![self.eval_op(val, locals)?],
            }),
            Rvalue::ListNew { items, .. } => {
                let vals = items
                    .iter()
                    .map(|i| self.eval_op(i, locals))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(Value::List(Arc::new(Mutex::new(vals))))
            }
            Rvalue::ListIndex { base, index } => {
                let Value::List(list) = self.eval_op(base, locals)? else {
                    return Err(RuntimeError::err("index on non-List"));
                };
                let Value::Int(idx) = self.eval_op(index, locals)? else {
                    return Err(RuntimeError::err("index must be Int"));
                };
                let borrowed = list.lock().unwrap();
                if idx < 0 || (idx as usize) >= borrowed.len() {
                    return Err(RuntimeError::panic(format!(
                        "index out of bounds: index {idx}, len {}",
                        borrowed.len()
                    )));
                }
                Ok(borrowed[idx as usize].clone())
            }
            Rvalue::ListLen(base) => {
                let Value::List(list) = self.eval_op(base, locals)? else {
                    return Err(RuntimeError::err("len on non-List"));
                };
                let len = list.lock().unwrap().len() as i64;
                Ok(Value::Int(len))
            }
            Rvalue::MapNew { .. } => Ok(Value::Map(Arc::new(Mutex::new(Vec::new())))),
            Rvalue::MapGet { base, key, .. } => {
                let Value::Map(entries) = self.eval_op(base, locals)? else {
                    return Err(RuntimeError::err("get on non-Map"));
                };
                let kval = self.eval_op(key, locals)?;
                let found = entries
                    .lock()
                    .unwrap()
                    .iter()
                    .find(|(ek, _)| map_key_eq(ek, &kval))
                    .map(|(_, v)| v.clone());
                Ok(match found {
                    Some(v) => Value::Variant {
                        enum_name: "Option".to_string(),
                        variant: "Some".to_string(),
                        payload: vec![v],
                    },
                    None => Value::Variant {
                        enum_name: "Option".to_string(),
                        variant: "None".to_string(),
                        payload: Vec::new(),
                    },
                })
            }
            Rvalue::MapContains { base, key } => {
                let Value::Map(entries) = self.eval_op(base, locals)? else {
                    return Err(RuntimeError::err("contains on non-Map"));
                };
                let kval = self.eval_op(key, locals)?;
                let found = entries
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|(ek, _)| map_key_eq(ek, &kval));
                Ok(Value::Bool(found))
            }
            Rvalue::MapLen(base) => {
                let Value::Map(entries) = self.eval_op(base, locals)? else {
                    return Err(RuntimeError::err("len on non-Map"));
                };
                let len = entries.lock().unwrap().len() as i64;
                Ok(Value::Int(len))
            }
            Rvalue::MapKeys { base, .. } => {
                let Value::Map(entries) = self.eval_op(base, locals)? else {
                    return Err(RuntimeError::err("keys on non-Map"));
                };
                let keys = entries
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|(k, _)| k.clone())
                    .collect();
                Ok(Value::List(Arc::new(Mutex::new(keys))))
            }
            Rvalue::StringLen(base) => {
                let Value::String(s) = self.eval_op(base, locals)? else {
                    return Err(RuntimeError::err("len on non-String"));
                };
                Ok(Value::Int(s.len() as i64))
            }
            Rvalue::StringLines(base) => {
                let Value::String(s) = self.eval_op(base, locals)? else {
                    return Err(RuntimeError::err("lines on non-String"));
                };
                let lines = s.lines().map(|l| Value::String(l.to_string())).collect();
                Ok(Value::List(Arc::new(Mutex::new(lines))))
            }
            Rvalue::StringTrim(base) => {
                let Value::String(s) = self.eval_op(base, locals)? else {
                    return Err(RuntimeError::err("trim on non-String"));
                };
                Ok(Value::String(s.trim().to_string()))
            }
            Rvalue::StringSplit { base, sep } => {
                let Value::String(s) = self.eval_op(base, locals)? else {
                    return Err(RuntimeError::err("split on non-String"));
                };
                let Value::String(sep_s) = self.eval_op(sep, locals)? else {
                    return Err(RuntimeError::err("split arg must be String"));
                };
                let parts = s
                    .split(sep_s.as_str())
                    .map(|p| Value::String(p.to_string()))
                    .collect();
                Ok(Value::List(Arc::new(Mutex::new(parts))))
            }
            Rvalue::StringStartsWith { base, prefix } => {
                let Value::String(s) = self.eval_op(base, locals)? else {
                    return Err(RuntimeError::err("starts_with on non-String"));
                };
                let Value::String(pref) = self.eval_op(prefix, locals)? else {
                    return Err(RuntimeError::err("starts_with arg must be String"));
                };
                Ok(Value::Bool(s.starts_with(pref.as_str())))
            }
            Rvalue::StringEndsWith { base, suffix } => {
                let Value::String(s) = self.eval_op(base, locals)? else {
                    return Err(RuntimeError::err("ends_with on non-String"));
                };
                let Value::String(suf) = self.eval_op(suffix, locals)? else {
                    return Err(RuntimeError::err("ends_with arg must be String"));
                };
                Ok(Value::Bool(s.ends_with(suf.as_str())))
            }
            Rvalue::StringReplace { base, from, to } => {
                let Value::String(s) = self.eval_op(base, locals)? else {
                    return Err(RuntimeError::err("replace on non-String"));
                };
                let Value::String(from_s) = self.eval_op(from, locals)? else {
                    return Err(RuntimeError::err("replace arg 1 must be String"));
                };
                let Value::String(to_s) = self.eval_op(to, locals)? else {
                    return Err(RuntimeError::err("replace arg 2 must be String"));
                };
                Ok(Value::String(s.replace(from_s.as_str(), to_s.as_str())))
            }
            Rvalue::StringContains { base, sub } => {
                let Value::String(s) = self.eval_op(base, locals)? else {
                    return Err(RuntimeError::err("contains on non-String"));
                };
                let Value::String(needle) = self.eval_op(sub, locals)? else {
                    return Err(RuntimeError::err("contains arg must be String"));
                };
                Ok(Value::Bool(s.contains(needle.as_str())))
            }
            Rvalue::StringToUpper(base) => {
                let Value::String(s) = self.eval_op(base, locals)? else {
                    return Err(RuntimeError::err("to_upper on non-String"));
                };
                Ok(Value::String(s.to_uppercase()))
            }
            Rvalue::StringToLower(base) => {
                let Value::String(s) = self.eval_op(base, locals)? else {
                    return Err(RuntimeError::err("to_lower on non-String"));
                };
                Ok(Value::String(s.to_lowercase()))
            }
            Rvalue::StringChars(base) => {
                let Value::String(s) = self.eval_op(base, locals)? else {
                    return Err(RuntimeError::err("chars on non-String"));
                };
                let chars: Vec<Value> = s.chars().map(|c| Value::String(c.to_string())).collect();
                Ok(Value::List(Arc::new(Mutex::new(chars))))
            }
            Rvalue::StringIndexOf { base, sub } => {
                let Value::String(s) = self.eval_op(base, locals)? else {
                    return Err(RuntimeError::err("index_of on non-String"));
                };
                let Value::String(needle) = self.eval_op(sub, locals)? else {
                    return Err(RuntimeError::err("index_of arg must be String"));
                };
                Ok(match s.find(needle.as_str()) {
                    Some(idx) => Value::Variant {
                        enum_name: "Option".to_string(),
                        variant: "Some".to_string(),
                        payload: vec![Value::Int(idx as i64)],
                    },
                    None => Value::Variant {
                        enum_name: "Option".to_string(),
                        variant: "None".to_string(),
                        payload: Vec::new(),
                    },
                })
            }
            Rvalue::StringRepeat { base, count } => {
                let Value::String(s) = self.eval_op(base, locals)? else {
                    return Err(RuntimeError::err("repeat on non-String"));
                };
                let Value::Int(n) = self.eval_op(count, locals)? else {
                    return Err(RuntimeError::err("repeat count must be Int"));
                };
                Ok(Value::String(if n <= 0 {
                    String::new()
                } else {
                    s.repeat(n as usize)
                }))
            }
            Rvalue::StringSubstring { base, start, end } => {
                let Value::String(s) = self.eval_op(base, locals)? else {
                    return Err(RuntimeError::err("substring on non-String"));
                };
                let Value::Int(st) = self.eval_op(start, locals)? else {
                    return Err(RuntimeError::err("substring start must be Int"));
                };
                let Value::Int(en) = self.eval_op(end, locals)? else {
                    return Err(RuntimeError::err("substring end must be Int"));
                };
                let bytes = s.as_bytes();
                let lo = (st.max(0) as usize).min(bytes.len());
                let hi = (en.max(0) as usize).min(bytes.len()).max(lo);
                Ok(Value::String(
                    String::from_utf8_lossy(&bytes[lo..hi]).to_string(),
                ))
            }
            Rvalue::ListJoin { base, sep } => {
                let Value::List(items) = self.eval_op(base, locals)? else {
                    return Err(RuntimeError::err("join on non-List"));
                };
                let Value::String(sep_s) = self.eval_op(sep, locals)? else {
                    return Err(RuntimeError::err("join sep must be String"));
                };
                let parts: Vec<String> = items
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|v| v.to_string())
                    .collect();
                Ok(Value::String(parts.join(&sep_s)))
            }
            Rvalue::ListReverse { base, .. } => {
                let Value::List(items) = self.eval_op(base, locals)? else {
                    return Err(RuntimeError::err("reverse on non-List"));
                };
                let mut cloned = items.lock().unwrap().clone();
                cloned.reverse();
                Ok(Value::List(Arc::new(Mutex::new(cloned))))
            }
            Rvalue::ListSort { base, .. } => {
                let Value::List(items) = self.eval_op(base, locals)? else {
                    return Err(RuntimeError::err("sort on non-List"));
                };
                let mut cloned = items.lock().unwrap().clone();
                cloned.sort_by(|a, b| match (a, b) {
                    (Value::Int(x), Value::Int(y)) => x.cmp(y),
                    (Value::Float(x), Value::Float(y)) => {
                        x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal)
                    }
                    (Value::String(x), Value::String(y)) => x.cmp(y),
                    _ => std::cmp::Ordering::Equal,
                });
                Ok(Value::List(Arc::new(Mutex::new(cloned))))
            }
            Rvalue::ListSlice {
                base, start, end, ..
            } => {
                let Value::List(items) = self.eval_op(base, locals)? else {
                    return Err(RuntimeError::err("slice on non-List"));
                };
                let Value::Int(st) = self.eval_op(start, locals)? else {
                    return Err(RuntimeError::err("slice start must be Int"));
                };
                let Value::Int(en) = self.eval_op(end, locals)? else {
                    return Err(RuntimeError::err("slice end must be Int"));
                };
                let guard = items.lock().unwrap();
                let lo = (st.max(0) as usize).min(guard.len());
                let hi = (en.max(0) as usize).min(guard.len()).max(lo);
                Ok(Value::List(Arc::new(Mutex::new(guard[lo..hi].to_vec()))))
            }
            Rvalue::StringInterp(parts) => {
                let mut out = String::new();
                for p in parts {
                    match p {
                        MirStrPart::Text(t) => out.push_str(t),
                        MirStrPart::Val(op, _) => {
                            out.push_str(&self.eval_op(op, locals)?.to_string());
                        }
                    }
                }
                Ok(Value::String(out))
            }
            Rvalue::EnumTag(base) => {
                let Value::Variant {
                    enum_name, variant, ..
                } = self.eval_op(base, locals)?
                else {
                    return Err(RuntimeError::err("EnumTag on non-Variant"));
                };
                let tag = match enum_name.as_str() {
                    "Option" => i64::from(variant == "Some"),
                    "Result" => i64::from(variant == "Err"),
                    _ => self
                        .program
                        .enums
                        .get(&enum_name)
                        .and_then(|vs| vs.iter().position(|(vn, _)| vn == &variant))
                        .unwrap_or(0) as i64,
                };
                Ok(Value::Int(tag))
            }
            Rvalue::VariantPayload { base, index, .. } => {
                let Value::Variant { payload, .. } = self.eval_op(base, locals)? else {
                    return Err(RuntimeError::err("VariantPayload on non-Variant"));
                };
                Ok(payload[*index].clone())
            }
            Rvalue::OptionVal(base) | Rvalue::ResultOkVal(base) | Rvalue::ResultErrVal(base) => {
                let Value::Variant { payload, .. } = self.eval_op(base, locals)? else {
                    return Err(RuntimeError::err("payload extract on non-Variant"));
                };
                Ok(payload[0].clone())
            }
            Rvalue::MakeClosure { func, captures } => {
                let mut cap_vals = Vec::with_capacity(captures.len());
                for (op, _) in captures {
                    cap_vals.push(self.eval_op(op, locals)?);
                }
                Ok(Value::Closure {
                    func: func.clone(),
                    captures: cap_vals,
                })
            }
            Rvalue::Spawn { func, .. } => {
                let Value::Closure { func, captures } = self.eval_op(func, locals)? else {
                    return Err(RuntimeError::err("spawn on non-Closure"));
                };
                let prog_cloned = self.program.clone();
                let cli_args = self.cli_args.clone();
                let handle = std::thread::spawn(move || {
                    let mut functions = HashMap::new();
                    for f in &prog_cloned.functions {
                        functions.insert(f.name.clone(), f);
                    }
                    let target = functions
                        .get(&func)
                        .copied()
                        .ok_or_else(|| RuntimeError::err(format!("unknown closure `{func}`")))?;
                    let mut interp = MirInterp {
                        program: &prog_cloned,
                        functions,
                        cli_args,
                        debug: None,
                        debug_stack: Vec::new(),
                    };
                    interp.call_fn(target, captures)
                });
                Ok(Value::Task(Arc::new(Mutex::new(Some(handle)))))
            }
            Rvalue::TaskJoin { task, .. } => {
                let Value::Task(handle) = self.eval_op(task, locals)? else {
                    return Err(RuntimeError::err("join on non-Task"));
                };
                let jh = handle
                    .lock()
                    .unwrap()
                    .take()
                    .ok_or_else(|| RuntimeError::err("task already joined"))?;
                jh.join()
                    .map_err(|_| RuntimeError::err("spawned task panicked"))?
            }
            Rvalue::ChannelNew(_) => Ok(Value::Channel(Arc::new((
                Mutex::new(VecDeque::new()),
                Condvar::new(),
            )))),
            Rvalue::ChannelRecv { ch, .. } => {
                let Value::Channel(state) = self.eval_op(ch, locals)? else {
                    return Err(RuntimeError::err("recv on non-Channel"));
                };
                let (mu, cv) = &*state;
                let mut q = mu.lock().unwrap();
                while q.is_empty() {
                    q = cv.wait(q).unwrap();
                }
                Ok(q.pop_front().unwrap())
            }
            Rvalue::SetNew(_) => Ok(Value::Set(Arc::new(Mutex::new(Vec::new())))),
            Rvalue::SetContains { base, item } => {
                let Value::Set(entries) = self.eval_op(base, locals)? else {
                    return Err(RuntimeError::err("contains on non-Set"));
                };
                let ival = self.eval_op(item, locals)?;
                let found = entries.lock().unwrap().iter().any(|e| map_key_eq(e, &ival));
                Ok(Value::Bool(found))
            }
            Rvalue::SetRemove { base, item } => {
                let Value::Set(entries) = self.eval_op(base, locals)? else {
                    return Err(RuntimeError::err("remove on non-Set"));
                };
                let ival = self.eval_op(item, locals)?;
                let mut guard = entries.lock().unwrap();
                if let Some(pos) = guard.iter().position(|e| map_key_eq(e, &ival)) {
                    guard.remove(pos);
                    Ok(Value::Bool(true))
                } else {
                    Ok(Value::Bool(false))
                }
            }
            Rvalue::SetLen(base) => {
                let Value::Set(entries) = self.eval_op(base, locals)? else {
                    return Err(RuntimeError::err("len on non-Set"));
                };
                let len = entries.lock().unwrap().len() as i64;
                Ok(Value::Int(len))
            }
            Rvalue::SetToList { base, .. } => {
                let Value::Set(entries) = self.eval_op(base, locals)? else {
                    return Err(RuntimeError::err("to_list on non-Set"));
                };
                let items = entries.lock().unwrap().clone();
                Ok(Value::List(Arc::new(Mutex::new(items))))
            }
        }
    }
}

fn map_key_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => x == y,
        (Value::Float(x), Value::Float(y)) => x == y,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::String(x), Value::String(y)) => x == y,
        (Value::Unit, Value::Unit) => true,
        _ => false,
    }
}

fn json_get_str(json: &str, key: &str) -> Result<String, String> {
    let needle = format!("\"{key}\"");
    let Some(idx) = json.find(&needle) else {
        return Err(format!("key `{key}` not found"));
    };
    let rest = json[idx + needle.len()..].trim_start();
    let Some(after_colon) = rest.strip_prefix(':') else {
        return Err("invalid json".to_string());
    };
    let val = after_colon.trim_start();
    if let Some(after_q) = val.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = after_q.chars();
        while let Some(c) = chars.next() {
            match c {
                '"' => return Ok(out),
                '\\' => match chars.next() {
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('t') => out.push('\t'),
                    Some(other) => out.push(other),
                    None => return Err("unterminated string".to_string()),
                },
                other => out.push(other),
            }
        }
        Err("unterminated string".to_string())
    } else {
        let raw: String = val
            .chars()
            .take_while(|c| !matches!(c, ',' | '}' | ']' | ' ' | '\n' | '\r' | '\t'))
            .collect();
        if raw.is_empty() {
            Err("invalid json value".to_string())
        } else {
            Ok(raw)
        }
    }
}
