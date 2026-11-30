//! MIR-to-C11 code generator with reference counting for IND-RA Core 0.

use std::collections::BTreeMap;
use std::fmt::Write;

use ind_mir::{
    is_refcounted, BasicBlock, LocalId, MirFn, MirProgram, MirStmt, MirStrPart, Operand, Rvalue,
    Terminator,
};
use ind_syntax::ast::{BinaryOp, UnaryOp};
use ind_types::Type;

use crate::{c_fn_name, escape_c_str, mangle_type, C_RUNTIME};

pub fn emit_c_mir(program: &MirProgram) -> Result<String, String> {
    let mut cg = MirCodegen {
        program,
        option_types: BTreeMap::new(),
        result_types: BTreeMap::new(),
    };
    cg.generate()
}

fn retain_call(ty: &Type, expr: &str) -> Option<String> {
    match ty {
        Type::String => Some(format!("ind_str_retain({expr}); ")),
        Type::List(_) => Some(format!("ind_list_retain({expr}); ")),
        Type::Map(_, _) | Type::Set(_) => Some(format!("ind_map_retain({expr}); ")),
        Type::Fn(_, _) => Some(format!("ind_closure_retain({expr}); ")),
        Type::Task(_) => Some(format!("ind_task_retain({expr}); ")),
        Type::Channel(_) => Some(format!("ind_chan_retain({expr}); ")),
        Type::TcpListener | Type::TcpStream => Some(format!("ind_socket_retain({expr}); ")),
        _ => None,
    }
}

struct MirCodegen<'a> {
    program: &'a MirProgram,
    option_types: BTreeMap<String, Type>,
    result_types: BTreeMap<String, (Type, Type)>,
}

impl<'a> MirCodegen<'a> {
    fn register_type(&mut self, ty: &Type) {
        match ty {
            Type::Option(inner) => {
                self.register_type(inner);
                self.option_types.insert(mangle_type(ty), (**inner).clone());
            }
            Type::Result(ok, err) => {
                self.register_type(ok);
                self.register_type(err);
                self.result_types
                    .insert(mangle_type(ty), ((**ok).clone(), (**err).clone()));
            }
            Type::List(inner) => self.register_type(inner),
            Type::Map(k, v) => {
                self.register_type(k);
                self.register_type(v);
                self.register_type(&Type::Option(v.clone()));
            }
            _ => {}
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
            Type::Map(_, _) | Type::Set(_) => "IndMap".to_string(),
            Type::Task(_) => "IndTask".to_string(),
            Type::Channel(_) => "IndChan".to_string(),
            Type::TcpListener | Type::TcpStream => "IndSocket".to_string(),
            Type::Fn(_, _) => "IndClosure".to_string(),
            Type::Option(_) | Type::Result(_, _) => mangle_type(ty),
            Type::Struct(n) => format!("IndStruct_{n}"),
            Type::Enum(n) => format!("IndEnum_{n}"),
            Type::Unknown
            | Type::GenericStruct(_, _)
            | Type::GenericEnum(_, _)
            | Type::Param(_) => "int64_t".to_string(),
        }
    }

    fn c_field_type(&self, ty: &Type) -> String {
        match ty {
            Type::Unit => "int".to_string(),
            _ => self.c_type(ty),
        }
    }

    fn generate(&mut self) -> Result<String, String> {
        let mut out = String::new();
        out.push_str(C_RUNTIME);
        out.push_str(RC_RUNTIME);

        for fields in self.program.structs.values() {
            for (_, ty) in fields {
                self.register_type(ty);
            }
        }
        for variants in self.program.enums.values() {
            for (_, ps) in variants {
                for ty in ps {
                    self.register_type(ty);
                }
            }
        }
        for f in &self.program.functions {
            for (_, ty) in &f.params {
                self.register_type(ty);
            }
            self.register_type(&f.ret);
            for l in &f.locals {
                self.register_type(&l.ty);
            }
        }

        for (sname, fields) in &self.program.structs {
            let _ = writeln!(out, "typedef struct {{");
            for (fname, fty) in fields {
                let _ = writeln!(out, "    {} {fname};", self.c_field_type(fty));
            }
            let _ = writeln!(out, "}} IndStruct_{sname};");
        }

        for (ename, variants) in &self.program.enums {
            let _ = writeln!(out, "typedef struct {{");
            let _ = writeln!(out, "    int tag;");
            if variants.iter().any(|(_, ps)| !ps.is_empty()) {
                let _ = writeln!(out, "    union {{");
                for (vname, ps) in variants {
                    if !ps.is_empty() {
                        let _ = writeln!(out, "        struct {{");
                        for (i, pty) in ps.iter().enumerate() {
                            let _ = writeln!(out, "            {} f{i};", self.c_field_type(pty));
                        }
                        let _ = writeln!(out, "        }} {vname};");
                    }
                }
                let _ = writeln!(out, "    }} data;");
            }
            let _ = writeln!(out, "}} IndEnum_{ename};");
        }

        let opts: Vec<_> = self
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
        let ress: Vec<_> = self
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

        for f in &self.program.functions {
            let cname = c_fn_name(&f.name);
            let ret_str = self.c_type(&f.ret);
            if f.name.starts_with("__closure_") {
                if f.capture_count > 0 {
                    let _ = writeln!(out, "typedef struct {{");
                    for (i, (_, cap_ty)) in f.params[..f.capture_count].iter().enumerate() {
                        let _ = writeln!(out, "    {} c{i};", self.c_field_type(cap_ty));
                    }
                    let _ = writeln!(out, "}} IndEnv_{cname};");
                    let _ = writeln!(out, "static void ind_drop_env_{cname}(void* _env) {{");
                    let _ = writeln!(out, "    IndEnv_{cname}* env = (IndEnv_{cname}*)_env;");
                    for (i, (_, cap_ty)) in f.params[..f.capture_count].iter().enumerate() {
                        match cap_ty {
                            Type::String => {
                                let _ = writeln!(out, "    ind_str_release(env->c{i});");
                            }
                            Type::List(_) => {
                                let _ = writeln!(out, "    ind_list_release(env->c{i});");
                            }
                            Type::Map(_, _) | Type::Set(_) => {
                                let _ = writeln!(out, "    ind_map_release(env->c{i});");
                            }
                            Type::Fn(_, _) => {
                                let _ = writeln!(out, "    ind_closure_release(env->c{i});");
                            }
                            Type::Task(_) => {
                                let _ = writeln!(out, "    ind_task_release(env->c{i});");
                            }
                            Type::Channel(_) => {
                                let _ = writeln!(out, "    ind_chan_release(env->c{i});");
                            }
                            Type::TcpListener | Type::TcpStream => {
                                let _ = writeln!(out, "    ind_socket_release(env->c{i});");
                            }
                            _ => {}
                        }
                    }
                    let _ = writeln!(out, "    free(env);");
                    let _ = writeln!(out, "}}");
                }
                let user_params = &f.params[f.capture_count..];
                let mut params_str = "void* _env".to_string();
                for (id, t) in user_params {
                    params_str.push_str(&format!(", {} {}", self.c_type(t), local_name(*id)));
                }
                let _ = writeln!(out, "static {ret_str} {cname}({params_str});");
            } else {
                let params_str = if f.params.is_empty() {
                    "void".to_string()
                } else {
                    f.params
                        .iter()
                        .map(|(id, t)| format!("{} {}", self.c_type(t), local_name(*id)))
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                let _ = writeln!(out, "static {ret_str} {cname}({params_str});");
            }
        }
        out.push('\n');

        let mut spawn_ret_types: Vec<Type> = Vec::new();
        for f in &self.program.functions {
            for bb in &f.blocks {
                for stmt in &bb.stmts {
                    if let MirStmt::Assign(_, Rvalue::Spawn { ret_ty, .. }) = stmt {
                        if !spawn_ret_types.contains(ret_ty) {
                            spawn_ret_types.push(ret_ty.clone());
                        }
                    }
                }
            }
        }
        for rty in &spawn_ret_types {
            let mangled = mangle_type(rty);
            if *rty == Type::Unit {
                let _ = writeln!(
                    out,
                    "static void* ind_spawn_tramp_{mangled}(void* _arg) {{\n    IndClosure c = (IndClosure)_arg;\n    ((void (*)(void*))c->fn)(c->env);\n    ind_closure_release(c);\n    return NULL;\n}}"
                );
            } else {
                let cty = self.c_type(rty);
                let _ = writeln!(
                    out,
                    "static void* ind_spawn_tramp_{mangled}(void* _arg) {{\n    IndClosure c = (IndClosure)_arg;\n    {cty} res = (({cty} (*)(void*))c->fn)(c->env);\n    ind_closure_release(c);\n    {cty}* box = ({cty}*)malloc(sizeof({cty}));\n    if (!box) ind_panic(\"out of memory\");\n    *box = res;\n    return (void*)box;\n}}"
                );
            }
        }

        for f in &self.program.functions {
            self.emit_fn(&mut out, f)?;
        }

        out.push_str(
            "int main(int argc, char** argv) {\n    g_argc = argc;\n    g_argv = argv;\n    ind_fn_main();\n    return 0;\n}\n",
        );
        Ok(out)
    }

    fn emit_fn(&self, out: &mut String, f: &MirFn) -> Result<(), String> {
        let cname = c_fn_name(&f.name);
        let ret_str = self.c_type(&f.ret);
        let is_closure = f.name.starts_with("__closure_");
        let params_str = if is_closure {
            let user_params = &f.params[f.capture_count..];
            let mut s = "void* _env".to_string();
            for (id, t) in user_params {
                s.push_str(&format!(", {} {}", self.c_type(t), local_name(*id)));
            }
            s
        } else if f.params.is_empty() {
            "void".to_string()
        } else {
            f.params
                .iter()
                .map(|(id, t)| format!("{} {}", self.c_type(t), local_name(*id)))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let _ = writeln!(out, "static {ret_str} {cname}({params_str}) {{");

        if is_closure && f.capture_count > 0 {
            let _ = writeln!(out, "    (void)_env;");
            let _ = writeln!(out, "    IndEnv_{cname}* _cap_env = (IndEnv_{cname}*)_env;");
            for (i, (id, t)) in f.params[..f.capture_count].iter().enumerate() {
                let _ = writeln!(
                    out,
                    "    {} {} = _cap_env->c{i};",
                    self.c_type(t),
                    local_name(*id)
                );
            }
        } else if is_closure {
            let _ = writeln!(out, "    (void)_env;");
        }

        let param_ids: Vec<LocalId> = f.params.iter().map(|(id, _)| *id).collect();
        for local in &f.locals {
            if param_ids.contains(&local.id) || local.ty == Type::Unit {
                continue;
            }
            let cty = self.c_type(&local.ty);
            let lname = local_name(local.id);
            if is_refcounted(&local.ty) {
                let _ = writeln!(out, "    {cty} {lname} = NULL;");
            } else {
                let _ = writeln!(out, "    {cty} {lname};");
            }
        }

        for bb in &f.blocks {
            self.emit_block(out, f, bb)?;
        }
        let _ = writeln!(out, "}}\n");
        Ok(())
    }

    fn emit_block(&self, out: &mut String, f: &MirFn, bb: &BasicBlock) -> Result<(), String> {
        let _ = writeln!(out, "bb_{}:;", bb.id.0);
        for stmt in &bb.stmts {
            self.emit_stmt(out, f, stmt)?;
        }
        match &bb.term {
            Terminator::Goto(next) => {
                let _ = writeln!(out, "    goto bb_{};", next.0);
            }
            Terminator::Branch {
                cond,
                then_bb,
                else_bb,
            } => {
                let c_str = emit_op(cond);
                let _ = writeln!(
                    out,
                    "    if ({c_str}) goto bb_{}; else goto bb_{};",
                    then_bb.0, else_bb.0
                );
            }
            Terminator::Return(op) => {
                if let Some(o) = op {
                    if f.ret == Type::Unit {
                        let _ = writeln!(out, "    return;");
                    } else {
                        let _ = writeln!(out, "    return {};", emit_op(o));
                    }
                } else {
                    let _ = writeln!(out, "    return;");
                }
            }
            Terminator::Unreachable => {
                let _ = writeln!(out, "    ind_panic(\"unreachable\");");
            }
        }
        Ok(())
    }

    fn emit_stmt(&self, out: &mut String, f: &MirFn, stmt: &MirStmt) -> Result<(), String> {
        match stmt {
            MirStmt::Assign(id, Rvalue::ListNew { elem_ty, items }) => {
                let lname = local_name(*id);
                let ecty = self.c_type(elem_ty);
                let _ = writeln!(out, "    {lname} = ind_list_new(sizeof({ecty}));");
                for item in items {
                    let retain = retain_call(elem_ty, "_it").unwrap_or_default();
                    let _ = writeln!(
                        out,
                        "    {{ {ecty} _it = {}; {retain}ind_list_push({lname}, &_it); }}",
                        emit_op(item)
                    );
                }
            }
            MirStmt::Assign(id, Rvalue::MakeClosure { func, captures }) => {
                let lname = local_name(*id);
                let cname = c_fn_name(func);
                if captures.is_empty() {
                    let _ = writeln!(
                        out,
                        "    {lname} = ind_closure_new((void*){cname}, NULL, NULL);"
                    );
                } else {
                    let _ = writeln!(out, "    {{");
                    let _ = writeln!(
                        out,
                        "        IndEnv_{cname}* _env = (IndEnv_{cname}*)malloc(sizeof(IndEnv_{cname}));"
                    );
                    let _ = writeln!(out, "        if (!_env) ind_panic(\"out of memory\");");
                    for (i, (op, ty)) in captures.iter().enumerate() {
                        let val_str = emit_op(op);
                        let _ = writeln!(out, "        _env->c{i} = {val_str};");
                        match ty {
                            Type::String => {
                                let _ = writeln!(out, "        ind_str_retain(_env->c{i});");
                            }
                            Type::List(_) => {
                                let _ = writeln!(out, "        ind_list_retain(_env->c{i});");
                            }
                            Type::Map(_, _) | Type::Set(_) => {
                                let _ = writeln!(out, "        ind_map_retain(_env->c{i});");
                            }
                            Type::Fn(_, _) => {
                                let _ = writeln!(out, "        ind_closure_retain(_env->c{i});");
                            }
                            Type::Task(_) => {
                                let _ = writeln!(out, "        ind_task_retain(_env->c{i});");
                            }
                            Type::Channel(_) => {
                                let _ = writeln!(out, "        ind_chan_retain(_env->c{i});");
                            }
                            Type::TcpListener | Type::TcpStream => {
                                let _ = writeln!(out, "        ind_socket_retain(_env->c{i});");
                            }
                            _ => {}
                        }
                    }
                    let _ = writeln!(
                        out,
                        "        {lname} = ind_closure_new((void*){cname}, _env, ind_drop_env_{cname});"
                    );
                    let _ = writeln!(out, "    }}");
                }
            }
            MirStmt::Assign(id, Rvalue::Spawn { func, ret_ty }) => {
                let lname = local_name(*id);
                let fop = emit_op(func);
                let mangled = mangle_type(ret_ty);
                let _ = writeln!(
                    out,
                    "    {lname} = ind_task_spawn({fop}, ind_spawn_tramp_{mangled});"
                );
            }
            MirStmt::Assign(id, Rvalue::TaskJoin { task, ret_ty }) => {
                let top = emit_op(task);
                if *ret_ty == Type::Unit {
                    let _ = writeln!(out, "    ind_task_join({top});");
                } else {
                    let lname = local_name(*id);
                    let cty = self.c_type(ret_ty);
                    let _ = writeln!(out, "    {{");
                    let _ = writeln!(out, "        void* _jres = ind_task_join({top});");
                    let _ = writeln!(out, "        {lname} = *({cty}*)_jres;");
                    let _ = writeln!(out, "        free(_jres);");
                    let _ = writeln!(out, "    }}");
                }
            }
            MirStmt::Assign(id, Rvalue::ChannelNew(elem_ty)) => {
                let lname = local_name(*id);
                let ecty = self.c_field_type(elem_ty);
                let _ = writeln!(out, "    {lname} = ind_chan_new(sizeof({ecty}));");
            }
            MirStmt::Assign(id, Rvalue::ChannelRecv { ch, .. }) => {
                let lname = local_name(*id);
                let chop = emit_op(ch);
                let _ = writeln!(out, "    ind_chan_recv({chop}, &{lname});");
            }
            MirStmt::ChannelSend { ch, val, elem_ty } => {
                let chop = emit_op(ch);
                let vop = emit_op(val);
                let ecty = self.c_field_type(elem_ty);
                let _ = writeln!(
                    out,
                    "    {{ {ecty} _ctmp = {vop}; ind_chan_send({chop}, &_ctmp); }}"
                );
            }
            MirStmt::Assign(id, Rvalue::SetNew(elem_ty)) => {
                let lname = local_name(*id);
                let ecty = self.c_field_type(elem_ty);
                let str_elem = if *elem_ty == Type::String { 1 } else { 0 };
                let _ = writeln!(
                    out,
                    "    {lname} = ind_map_new(sizeof({ecty}), 1, {str_elem});"
                );
            }
            MirStmt::SetInsert { set, item } => {
                let sop = emit_op(set);
                let iop = emit_op(item);
                let elem_ty = match set {
                    Operand::Copy(sid) => match &f.locals[sid.0].ty {
                        Type::Set(t) => (**t).clone(),
                        _ => Type::Int,
                    },
                    _ => Type::Int,
                };
                let ecty = self.c_field_type(&elem_ty);
                let _ = writeln!(
                    out,
                    "    {{ {ecty} _sk = {iop}; char _sv = 1; ind_map_set({sop}, &_sk, &_sv); }}"
                );
            }
            MirStmt::Assign(id, Rvalue::SetContains { base, item }) => {
                let lname = local_name(*id);
                let bop = emit_op(base);
                let iop = emit_op(item);
                let elem_ty = match base {
                    Operand::Copy(sid) => match &f.locals[sid.0].ty {
                        Type::Set(t) => (**t).clone(),
                        _ => Type::Int,
                    },
                    _ => Type::Int,
                };
                let ecty = self.c_field_type(&elem_ty);
                let _ = writeln!(
                    out,
                    "    {{ {ecty} _sk = {iop}; {lname} = ind_map_contains({bop}, &_sk); }}"
                );
            }
            MirStmt::Assign(id, Rvalue::SetRemove { base, item }) => {
                let lname = local_name(*id);
                let bop = emit_op(base);
                let iop = emit_op(item);
                let elem_ty = match base {
                    Operand::Copy(sid) => match &f.locals[sid.0].ty {
                        Type::Set(t) => (**t).clone(),
                        _ => Type::Int,
                    },
                    _ => Type::Int,
                };
                let ecty = self.c_field_type(&elem_ty);
                let _ = writeln!(
                    out,
                    "    {{ {ecty} _sk = {iop}; {lname} = ind_map_remove({bop}, &_sk); }}"
                );
            }
            MirStmt::Assign(id, Rvalue::MapNew { key_ty, val_ty }) => {
                let lname = local_name(*id);
                let kcty = self.c_type(key_ty);
                let vcty = self.c_type(val_ty);
                let str_key = if *key_ty == Type::String { 1 } else { 0 };
                let _ = writeln!(
                    out,
                    "    {lname} = ind_map_new(sizeof({kcty}), sizeof({vcty}), {str_key});"
                );
            }
            MirStmt::Assign(id, Rvalue::StringIndexOf { base, sub }) => {
                let lname = local_name(*id);
                let bop = emit_op(base);
                let sop = emit_op(sub);
                let _ = writeln!(
                    out,
                    "    {{ int64_t _idx = ind_str_index_of({bop}, {sop}); if (_idx >= 0) {{ {lname}.tag = 1; {lname}.val = _idx; }} else {{ {lname}.tag = 0; }} }}"
                );
            }
            MirStmt::Assign(id, Rvalue::MapGet { base, key, val_ty }) => {
                let lname = local_name(*id);
                let m = emit_op(base);
                let k = emit_op(key);
                let vcty = self.c_type(val_ty);
                let val_retain = retain_call(val_ty, &format!("{lname}.val")).unwrap_or_default();
                let _ = writeln!(
                    out,
                    "    {{ __typeof__({k}) _mk = {k}; void* _mp = ind_map_get_ptr({m}, &_mk); if (_mp) {{ {lname}.tag = 1; {lname}.val = *({vcty}*)_mp; {val_retain}}} else {{ {lname}.tag = 0; }} }}"
                );
            }
            MirStmt::Assign(id, Rvalue::MapContains { base, key }) => {
                let lname = local_name(*id);
                let m = emit_op(base);
                let k = emit_op(key);
                let _ = writeln!(
                    out,
                    "    {{ __typeof__({k}) _mk = {k}; {lname} = ind_map_contains({m}, &_mk); }}"
                );
            }
            MirStmt::Assign(id, rval) => {
                let lname = local_name(*id);
                let lty = &f.locals[id.0].ty;
                if *lty == Type::Unit {
                    return Ok(());
                }
                match rval {
                    Rvalue::StructLit { name, fields } => {
                        if let Some(sfields) = self.program.structs.get(name) {
                            for (fname, fop) in fields {
                                if let Some((_, fty)) = sfields.iter().find(|(n, _)| n == fname) {
                                    if let Some(rc) = retain_call(fty, &emit_op(fop)) {
                                        let _ = writeln!(out, "    {rc}");
                                    }
                                }
                            }
                        }
                    }
                    Rvalue::EnumVariant {
                        enum_name,
                        variant,
                        payload,
                    } => {
                        if let Some(variants) = self.program.enums.get(enum_name) {
                            if let Some((_, ptys)) = variants.iter().find(|(v, _)| v == variant) {
                                for (p, pty) in payload.iter().zip(ptys.iter()) {
                                    if let Some(rc) = retain_call(pty, &emit_op(p)) {
                                        let _ = writeln!(out, "    {rc}");
                                    }
                                }
                            }
                        }
                    }
                    Rvalue::OptionSome(op, Type::Option(inner)) => {
                        if let Some(rc) = retain_call(inner, &emit_op(op)) {
                            let _ = writeln!(out, "    {rc}");
                        }
                    }
                    Rvalue::ResultOk {
                        val,
                        res_ty: Type::Result(ok_ty, _),
                    } => {
                        if let Some(rc) = retain_call(ok_ty, &emit_op(val)) {
                            let _ = writeln!(out, "    {rc}");
                        }
                    }
                    Rvalue::ResultErr {
                        val,
                        res_ty: Type::Result(_, err_ty),
                    } => {
                        if let Some(rc) = retain_call(err_ty, &emit_op(val)) {
                            let _ = writeln!(out, "    {rc}");
                        }
                    }
                    _ => {}
                }
                let rhs = self.emit_rvalue(out, f, rval, lty)?;
                let _ = writeln!(out, "    {lname} = {rhs};");
            }
            MirStmt::CallClosure {
                dst,
                callee,
                args,
                ret_ty,
            } => {
                let c_op = emit_op(callee);
                let ret_str = self.c_type(ret_ty);
                let mut fn_sig_params = "void*".to_string();
                let mut call_args = format!("({c_op})->env");
                for (op, ty) in args {
                    fn_sig_params.push_str(&format!(", {}", self.c_type(ty)));
                    call_args.push_str(&format!(", {}", emit_op(op)));
                }
                let call_expr =
                    format!("(({ret_str} (*)({fn_sig_params}))({c_op})->fn)({call_args})");
                if let Some(d) = dst {
                    if *ret_ty != Type::Unit {
                        let _ = writeln!(out, "    {} = {call_expr};", local_name(*d));
                    } else {
                        let _ = writeln!(out, "    {call_expr};");
                    }
                } else {
                    let _ = writeln!(out, "    {call_expr};");
                }
            }
            MirStmt::Call { dst, callee, args } => match callee.as_str() {
                "args" => {
                    if let Some(d) = dst {
                        let _ = writeln!(out, "    {} = ind_args();", local_name(*d));
                    }
                }
                "read_stdin" => {
                    if let Some(d) = dst {
                        let lname = local_name(*d);
                        let _ = writeln!(out, "    {{ IndStr _err = NULL; IndStr _ok = ind_read_all_fp(stdin, &_err); if (_ok) {{ {lname}.tag = 0; {lname}.ok = _ok; }} else {{ {lname}.tag = 1; {lname}.err = _err; }} }}");
                    }
                }
                "read_file" => {
                    if let Some(d) = dst {
                        let lname = local_name(*d);
                        let p = emit_op(&args[0]);
                        let _ = writeln!(out, "    {{ IndStr _err = NULL; IndStr _ok = ind_read_file({p}, &_err); if (_ok) {{ {lname}.tag = 0; {lname}.ok = _ok; }} else {{ {lname}.tag = 1; {lname}.err = _err; }} }}");
                    }
                }
                "write_file" => {
                    if let Some(d) = dst {
                        let lname = local_name(*d);
                        let p = emit_op(&args[0]);
                        let c = emit_op(&args[1]);
                        let _ = writeln!(out, "    {{ IndStr _err = NULL; if (ind_write_file({p}, {c}, &_err)) {{ {lname}.tag = 0; {lname}.ok = 0; }} else {{ {lname}.tag = 1; {lname}.err = _err; }} }}");
                    }
                }
                "env_var" => {
                    if let Some(d) = dst {
                        let lname = local_name(*d);
                        let k = emit_op(&args[0]);
                        let _ = writeln!(out, "    {{ const char* _ev = getenv(({k})->data); if (_ev) {{ {lname}.tag = 1; {lname}.val = ind_str_lit(_ev); }} else {{ {lname}.tag = 0; }} }}");
                    }
                }
                "json_get" => {
                    if let Some(d) = dst {
                        let lname = local_name(*d);
                        let j = emit_op(&args[0]);
                        let k = emit_op(&args[1]);
                        let _ = writeln!(out, "    {{ IndStr _err = NULL; IndStr _ok = ind_json_get({j}, {k}, &_err); if (_ok) {{ {lname}.tag = 0; {lname}.ok = _ok; }} else {{ {lname}.tag = 1; {lname}.err = _err; }} }}");
                    }
                }
                "parse_int" => {
                    if let Some(d) = dst {
                        let lname = local_name(*d);
                        let s = emit_op(&args[0]);
                        let _ = writeln!(out, "    {{ int64_t _ok = 0; IndStr _err = NULL; if (ind_parse_int({s}, &_ok, &_err)) {{ {lname}.tag = 0; {lname}.ok = _ok; }} else {{ {lname}.tag = 1; {lname}.err = _err; }} }}");
                    }
                }
                "file_exists" => {
                    if let Some(d) = dst {
                        let lname = local_name(*d);
                        let p = emit_op(&args[0]);
                        let _ = writeln!(out, "    {lname} = ind_file_exists({p});");
                    }
                }
                "list_dir" => {
                    if let Some(d) = dst {
                        let lname = local_name(*d);
                        let p = emit_op(&args[0]);
                        let _ = writeln!(out, "    {{ IndStr _err = NULL; IndList _ok = ind_list_dir({p}, &_err); if (_ok) {{ {lname}.tag = 0; {lname}.ok = _ok; }} else {{ {lname}.tag = 1; {lname}.err = _err; }} }}");
                    }
                }
                "exec" => {
                    if let Some(d) = dst {
                        let lname = local_name(*d);
                        let c = emit_op(&args[0]);
                        let _ = writeln!(out, "    {{ IndStr _err = NULL; IndStr _ok = ind_exec({c}, &_err); if (_ok) {{ {lname}.tag = 0; {lname}.ok = _ok; }} else {{ {lname}.tag = 1; {lname}.err = _err; }} }}");
                    }
                }
                "exit" => {
                    let c = emit_op(&args[0]);
                    let _ = writeln!(out, "    exit((int)({c}));");
                }
                "now_ms" => {
                    if let Some(d) = dst {
                        let _ = writeln!(out, "    {} = ind_now_ms();", local_name(*d));
                    }
                }
                "sleep_ms" => {
                    let ms = emit_op(&args[0]);
                    let _ = writeln!(out, "    ind_sleep_ms({ms});");
                }
                "abs" => {
                    if let Some(d) = dst {
                        let x = emit_op(&args[0]);
                        let _ = writeln!(
                            out,
                            "    {{ int64_t _ax = {x}; {} = _ax < 0 ? -_ax : _ax; }}",
                            local_name(*d)
                        );
                    }
                }
                "min" => {
                    if let Some(d) = dst {
                        let a = emit_op(&args[0]);
                        let b = emit_op(&args[1]);
                        let _ = writeln!(
                            out,
                            "    {{ int64_t _ma = {a}, _mb = {b}; {} = _ma < _mb ? _ma : _mb; }}",
                            local_name(*d)
                        );
                    }
                }
                "max" => {
                    if let Some(d) = dst {
                        let a = emit_op(&args[0]);
                        let b = emit_op(&args[1]);
                        let _ = writeln!(
                            out,
                            "    {{ int64_t _ma = {a}, _mb = {b}; {} = _ma > _mb ? _ma : _mb; }}",
                            local_name(*d)
                        );
                    }
                }
                "parse_float" => {
                    if let Some(d) = dst {
                        let lname = local_name(*d);
                        let s = emit_op(&args[0]);
                        let _ = writeln!(out, "    {{ double _ok = 0.0; IndStr _err = NULL; if (ind_parse_float({s}, &_ok, &_err)) {{ {lname}.tag = 0; {lname}.ok = _ok; }} else {{ {lname}.tag = 1; {lname}.err = _err; }} }}");
                    }
                }
                "int_to_float" => {
                    if let Some(d) = dst {
                        let n = emit_op(&args[0]);
                        let _ = writeln!(out, "    {} = (double)({n});", local_name(*d));
                    }
                }
                "float_to_int" => {
                    if let Some(d) = dst {
                        let x = emit_op(&args[0]);
                        let _ = writeln!(out, "    {} = (int64_t)({x});", local_name(*d));
                    }
                }
                "append_file" => {
                    if let Some(d) = dst {
                        let lname = local_name(*d);
                        let p = emit_op(&args[0]);
                        let c = emit_op(&args[1]);
                        let _ = writeln!(out, "    {{ IndStr _err = NULL; if (ind_append_file({p}, {c}, &_err)) {{ {lname}.tag = 0; }} else {{ {lname}.tag = 1; {lname}.err = _err; }} }}");
                    }
                }
                "remove_file" => {
                    if let Some(d) = dst {
                        let lname = local_name(*d);
                        let p = emit_op(&args[0]);
                        let _ = writeln!(out, "    {{ if (remove(({p})->data) == 0) {{ {lname}.tag = 0; }} else {{ {lname}.tag = 1; {lname}.err = ind_str_lit(\"remove failed\"); }} }}");
                    }
                }
                "create_dir" => {
                    if let Some(d) = dst {
                        let lname = local_name(*d);
                        let p = emit_op(&args[0]);
                        let _ = writeln!(out, "    {{ if (ind_create_dir(({p})->data)) {{ {lname}.tag = 0; }} else {{ {lname}.tag = 1; {lname}.err = ind_str_lit(\"mkdir failed\"); }} }}");
                    }
                }
                "tcp_listen" => {
                    if let Some(d) = dst {
                        let lname = local_name(*d);
                        let a = emit_op(&args[0]);
                        let _ = writeln!(out, "    {{ IndStr _err = NULL; IndSocket _ok = ind_tcp_listen({a}, &_err); if (_ok) {{ {lname}.tag = 0; {lname}.ok = _ok; }} else {{ {lname}.tag = 1; {lname}.err = _err; }} }}");
                    }
                }
                "tcp_connect" => {
                    if let Some(d) = dst {
                        let lname = local_name(*d);
                        let a = emit_op(&args[0]);
                        let _ = writeln!(out, "    {{ IndStr _err = NULL; IndSocket _ok = ind_tcp_connect({a}, &_err); if (_ok) {{ {lname}.tag = 0; {lname}.ok = _ok; }} else {{ {lname}.tag = 1; {lname}.err = _err; }} }}");
                    }
                }
                "__tcp_listener_port" => {
                    if let Some(d) = dst {
                        let l = emit_op(&args[0]);
                        let _ = writeln!(out, "    {} = (int64_t)({l})->port;", local_name(*d));
                    }
                }
                "__tcp_listener_accept" => {
                    if let Some(d) = dst {
                        let lname = local_name(*d);
                        let l = emit_op(&args[0]);
                        let _ = writeln!(out, "    {{ IndStr _err = NULL; IndSocket _ok = ind_tcp_accept({l}, &_err); if (_ok) {{ {lname}.tag = 0; {lname}.ok = _ok; }} else {{ {lname}.tag = 1; {lname}.err = _err; }} }}");
                    }
                }
                "__tcp_listener_close" | "__tcp_stream_close" => {
                    let s = emit_op(&args[0]);
                    let _ = writeln!(out, "    ind_socket_close({s});");
                }
                "__tcp_stream_write" => {
                    if let Some(d) = dst {
                        let lname = local_name(*d);
                        let s = emit_op(&args[0]);
                        let data = emit_op(&args[1]);
                        let _ = writeln!(out, "    {{ IndStr _err = NULL; if (ind_tcp_write({s}, {data}, &_err)) {{ {lname}.tag = 0; }} else {{ {lname}.tag = 1; {lname}.err = _err; }} }}");
                    }
                }
                "__tcp_stream_read" => {
                    if let Some(d) = dst {
                        let lname = local_name(*d);
                        let s = emit_op(&args[0]);
                        let _ = writeln!(out, "    {{ IndStr _err = NULL; IndStr _ok = ind_tcp_read({s}, &_err); if (_ok) {{ {lname}.tag = 0; {lname}.ok = _ok; }} else {{ {lname}.tag = 1; {lname}.err = _err; }} }}");
                    }
                }
                _ => {
                    let arg_strs: Vec<String> = args.iter().map(emit_op).collect();
                    let call = format!("{}({})", c_fn_name(callee), arg_strs.join(", "));
                    if let Some(d) = dst {
                        let _ = writeln!(out, "    {} = {call};", local_name(*d));
                    } else {
                        let _ = writeln!(out, "    {call};");
                    }
                }
            },
            MirStmt::ListPush { list, item } => {
                let l = emit_op(list);
                let i = emit_op(item);
                let retain = match list {
                    Operand::Copy(lid) => {
                        if let Some(local) = f.locals.iter().find(|loc| loc.id == *lid) {
                            if let Type::List(inner) = &local.ty {
                                retain_call(inner, "_item").unwrap_or_default()
                            } else {
                                String::new()
                            }
                        } else {
                            String::new()
                        }
                    }
                    _ => String::new(),
                };
                let _ = writeln!(
                    out,
                    "    {{ __typeof__({i}) _item = {i}; {retain}ind_list_push({l}, &_item); }}"
                );
            }
            MirStmt::MapSet { map, key, val } => {
                let m = emit_op(map);
                let k = emit_op(key);
                let v = emit_op(val);
                let (k_retain, v_retain) = match map {
                    Operand::Copy(lid) => {
                        if let Some(local) = f.locals.iter().find(|loc| loc.id == *lid) {
                            match &local.ty {
                                Type::Map(kty, vty) => (
                                    retain_call(kty, "_mk").unwrap_or_default(),
                                    retain_call(vty, "_mv").unwrap_or_default(),
                                ),
                                Type::Set(kty) => {
                                    (retain_call(kty, "_mk").unwrap_or_default(), String::new())
                                }
                                _ => (String::new(), String::new()),
                            }
                        } else {
                            (String::new(), String::new())
                        }
                    }
                    _ => (String::new(), String::new()),
                };
                let _ = writeln!(
                    out,
                    "    {{ __typeof__({k}) _mk = {k}; __typeof__({v}) _mv = {v}; {k_retain}{v_retain}ind_map_set({m}, &_mk, &_mv); }}"
                );
            }
            MirStmt::Print(op, ty) => {
                let s = emit_op(op);
                match ty {
                    Type::Int => {
                        let _ = writeln!(out, "    printf(\"%lld\\n\", (long long){s});");
                    }
                    Type::Float => {
                        let _ = writeln!(out, "    printf(\"%g\\n\", {s});");
                    }
                    Type::Bool => {
                        let _ =
                            writeln!(out, "    printf(\"%s\\n\", ({s}) ? \"true\" : \"false\");");
                    }
                    Type::String => {
                        let _ = writeln!(out, "    printf(\"%s\\n\", ({s})->data);");
                    }
                    _ => return Err(format!("cannot print type `{ty}`")),
                }
            }
            MirStmt::Panic(op) => {
                let s = emit_op(op);
                let _ = writeln!(out, "    ind_panic(({s})->data);");
            }
            MirStmt::Retain(id) => {
                let lname = local_name(*id);
                match &f.locals[id.0].ty {
                    Type::String => {
                        let _ = writeln!(out, "    ind_str_retain({lname});");
                    }
                    Type::List(_) => {
                        let _ = writeln!(out, "    ind_list_retain({lname});");
                    }
                    Type::Map(_, _) | Type::Set(_) => {
                        let _ = writeln!(out, "    ind_map_retain({lname});");
                    }
                    Type::Fn(_, _) => {
                        let _ = writeln!(out, "    ind_closure_retain({lname});");
                    }
                    Type::Task(_) => {
                        let _ = writeln!(out, "    ind_task_retain({lname});");
                    }
                    Type::Channel(_) => {
                        let _ = writeln!(out, "    ind_chan_retain({lname});");
                    }
                    Type::TcpListener | Type::TcpStream => {
                        let _ = writeln!(out, "    ind_socket_retain({lname});");
                    }
                    _ => {}
                }
            }
            MirStmt::Release(id) => {
                let lname = local_name(*id);
                match &f.locals[id.0].ty {
                    Type::String => {
                        let _ = writeln!(out, "    ind_str_release({lname});");
                    }
                    Type::List(_) => {
                        let _ = writeln!(out, "    ind_list_release({lname});");
                    }
                    Type::Map(_, _) | Type::Set(_) => {
                        let _ = writeln!(out, "    ind_map_release({lname});");
                    }
                    Type::Fn(_, _) => {
                        let _ = writeln!(out, "    ind_closure_release({lname});");
                    }
                    Type::Task(_) => {
                        let _ = writeln!(out, "    ind_task_release({lname});");
                    }
                    Type::Channel(_) => {
                        let _ = writeln!(out, "    ind_chan_release({lname});");
                    }
                    Type::TcpListener | Type::TcpStream => {
                        let _ = writeln!(out, "    ind_socket_release({lname});");
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }

    fn emit_rvalue(
        &self,
        _out: &mut String,
        f: &MirFn,
        rval: &Rvalue,
        dst_ty: &Type,
    ) -> Result<String, String> {
        Ok(match rval {
            Rvalue::Use(op) => emit_op(op),
            Rvalue::Unary(op, inner, ty) => {
                let s = emit_op(inner);
                match op {
                    UnaryOp::Neg => {
                        if *ty == Type::Float {
                            format!("(-({s}))")
                        } else {
                            format!("ind_neg({s})")
                        }
                    }
                    UnaryOp::Not => format!("(!({s}))"),
                }
            }
            Rvalue::Binary {
                op,
                left,
                right,
                ty,
            } => {
                let l = emit_op(left);
                let r = emit_op(right);
                match (op, ty) {
                    (BinaryOp::Add, Type::Int) => format!("ind_add({l}, {r})"),
                    (BinaryOp::Sub, Type::Int) => format!("ind_sub({l}, {r})"),
                    (BinaryOp::Mul, Type::Int) => format!("ind_mul({l}, {r})"),
                    (BinaryOp::Div, Type::Int) => format!("ind_div({l}, {r})"),
                    (BinaryOp::Rem, Type::Int) => format!("ind_rem({l}, {r})"),
                    (BinaryOp::Add, Type::Float) => format!("(({l}) + ({r}))"),
                    (BinaryOp::Sub, Type::Float) => format!("(({l}) - ({r}))"),
                    (BinaryOp::Mul, Type::Float) => format!("(({l}) * ({r}))"),
                    (BinaryOp::Div, Type::Float) => format!("(({l}) / ({r}))"),
                    (BinaryOp::Add, Type::String) => format!("ind_str_cat({l}, {r})"),
                    (BinaryOp::Lt, _) => format!("(({l}) < ({r}))"),
                    (BinaryOp::LtEq, _) => format!("(({l}) <= ({r}))"),
                    (BinaryOp::Gt, _) => format!("(({l}) > ({r}))"),
                    (BinaryOp::GtEq, _) => format!("(({l}) >= ({r}))"),
                    (BinaryOp::Eq, _) => {
                        let is_str = matches!(left, Operand::Str(_))
                            || matches!(right, Operand::Str(_))
                            || matches!(left, Operand::Copy(id) if f.locals[id.0].ty == Type::String)
                            || matches!(right, Operand::Copy(id) if f.locals[id.0].ty == Type::String);
                        if is_str {
                            format!("ind_str_eq({l}, {r})")
                        } else {
                            format!("(({l}) == ({r}))")
                        }
                    }
                    (BinaryOp::NotEq, _) => {
                        let is_str = matches!(left, Operand::Str(_))
                            || matches!(right, Operand::Str(_))
                            || matches!(left, Operand::Copy(id) if f.locals[id.0].ty == Type::String)
                            || matches!(right, Operand::Copy(id) if f.locals[id.0].ty == Type::String);
                        if is_str {
                            format!("(!ind_str_eq({l}, {r}))")
                        } else {
                            format!("(({l}) != ({r}))")
                        }
                    }
                    _ => format!("(({l}) + ({r}))"),
                }
            }
            Rvalue::StructLit { name, fields } => {
                let parts: Vec<String> = fields
                    .iter()
                    .map(|(k, v)| format!(".{k} = {}", emit_op(v)))
                    .collect();
                format!("((IndStruct_{name}){{ {} }})", parts.join(", "))
            }
            Rvalue::Field { base, field, .. } => format!("({}).{field}", emit_op(base)),
            Rvalue::EnumVariant {
                enum_name,
                variant,
                payload,
            } => {
                let tag = self
                    .program
                    .enums
                    .get(enum_name)
                    .and_then(|vs| vs.iter().position(|(vn, _)| vn == variant))
                    .unwrap_or(0);
                if payload.is_empty() {
                    format!("((IndEnum_{enum_name}){{ .tag = {tag} }})")
                } else {
                    let ps: Vec<String> = payload
                        .iter()
                        .enumerate()
                        .map(|(i, p)| format!(".f{i} = {}", emit_op(p)))
                        .collect();
                    format!(
                        "((IndEnum_{enum_name}){{ .tag = {tag}, .data.{variant} = {{ {} }} }})",
                        ps.join(", ")
                    )
                }
            }
            Rvalue::OptionSome(op, opt_ty) => {
                format!(
                    "(({}){{ .tag = 1, .val = {} }})",
                    self.c_type(opt_ty),
                    emit_op(op)
                )
            }
            Rvalue::OptionNone(opt_ty) => {
                format!("(({}){{ .tag = 0 }})", self.c_type(opt_ty))
            }
            Rvalue::ResultOk { val, res_ty } => {
                format!(
                    "(({}){{ .tag = 0, .ok = {} }})",
                    self.c_type(res_ty),
                    emit_op(val)
                )
            }
            Rvalue::ResultErr { val, res_ty } => {
                format!(
                    "(({}){{ .tag = 1, .err = {} }})",
                    self.c_type(res_ty),
                    emit_op(val)
                )
            }
            Rvalue::ListNew { .. }
            | Rvalue::MapNew { .. }
            | Rvalue::MapGet { .. }
            | Rvalue::MapContains { .. }
            | Rvalue::MakeClosure { .. }
            | Rvalue::Spawn { .. }
            | Rvalue::TaskJoin { .. }
            | Rvalue::ChannelNew(_)
            | Rvalue::ChannelRecv { .. }
            | Rvalue::SetNew(_)
            | Rvalue::SetContains { .. }
            | Rvalue::SetRemove { .. } => unreachable!("handled in emit_stmt"),
            Rvalue::SetLen(base) => format!("((int64_t)({})->len)", emit_op(base)),
            Rvalue::SetToList { base, .. } => format!("ind_map_keys({})", emit_op(base)),
            Rvalue::MapLen(base) => format!("((int64_t)({})->len)", emit_op(base)),
            Rvalue::MapKeys { base, .. } => format!("ind_map_keys({})", emit_op(base)),
            Rvalue::ListIndex { base, index } => {
                let ecty = self.c_type(dst_ty);
                format!(
                    "(*({ecty}*)ind_list_get_ptr({}, {}))",
                    emit_op(base),
                    emit_op(index)
                )
            }
            Rvalue::ListLen(base) => format!("((int64_t)({})->len)", emit_op(base)),
            Rvalue::StringLen(base) => format!("((int64_t)({})->len)", emit_op(base)),
            Rvalue::StringLines(base) => format!("ind_str_lines({})", emit_op(base)),
            Rvalue::StringTrim(base) => format!("ind_str_trim({})", emit_op(base)),
            Rvalue::StringSplit { base, sep } => {
                format!("ind_str_split({}, {})", emit_op(base), emit_op(sep))
            }
            Rvalue::StringStartsWith { base, prefix } => {
                format!(
                    "ind_str_starts_with({}, {})",
                    emit_op(base),
                    emit_op(prefix)
                )
            }
            Rvalue::StringEndsWith { base, suffix } => {
                format!("ind_str_ends_with({}, {})", emit_op(base), emit_op(suffix))
            }
            Rvalue::StringReplace { base, from, to } => {
                format!(
                    "ind_str_replace({}, {}, {})",
                    emit_op(base),
                    emit_op(from),
                    emit_op(to)
                )
            }
            Rvalue::StringContains { base, sub } => {
                format!("ind_str_contains({}, {})", emit_op(base), emit_op(sub))
            }
            Rvalue::StringToUpper(base) => format!("ind_str_upper({})", emit_op(base)),
            Rvalue::StringToLower(base) => format!("ind_str_lower({})", emit_op(base)),
            Rvalue::StringChars(base) => format!("ind_str_chars({})", emit_op(base)),
            Rvalue::StringRepeat { base, count } => {
                format!("ind_str_repeat({}, {})", emit_op(base), emit_op(count))
            }
            Rvalue::StringIndexOf { .. } => unreachable!("handled in emit_stmt"),
            Rvalue::StringSubstring { base, start, end } => format!(
                "ind_str_substring({}, {}, {})",
                emit_op(base),
                emit_op(start),
                emit_op(end)
            ),
            Rvalue::ListJoin { base, sep } => {
                format!("ind_list_join({}, {})", emit_op(base), emit_op(sep))
            }
            Rvalue::ListReverse { base, .. } => format!("ind_list_reverse({})", emit_op(base)),
            Rvalue::ListSort { base, elem_ty } => {
                let kind = match elem_ty {
                    Type::Float => 1,
                    Type::String => 2,
                    _ => 0,
                };
                format!("ind_list_sort({}, {kind})", emit_op(base))
            }
            Rvalue::ListSlice {
                base, start, end, ..
            } => format!(
                "ind_list_slice({}, {}, {})",
                emit_op(base),
                emit_op(start),
                emit_op(end)
            ),
            Rvalue::StringInterp(parts) => {
                if parts.is_empty() {
                    "ind_str_lit(\"\")".to_string()
                } else {
                    let mut acc: Option<String> = None;
                    for p in parts {
                        let piece = match p {
                            MirStrPart::Text(t) => {
                                format!("ind_str_lit(\"{}\")", escape_c_str(t))
                            }
                            MirStrPart::Val(op, ty) => {
                                let s = emit_op(op);
                                match ty {
                                    Type::Int => format!("ind_fmt_int({s})"),
                                    Type::Float => format!("ind_fmt_float({s})"),
                                    Type::Bool => format!("ind_fmt_bool({s})"),
                                    Type::String => s,
                                    _ => return Err(format!("cannot interpolate `{ty}`")),
                                }
                            }
                        };
                        acc = Some(match acc {
                            None => piece,
                            Some(prev) => format!("ind_str_cat({prev}, {piece})"),
                        });
                    }
                    acc.unwrap_or_else(|| "ind_str_lit(\"\")".to_string())
                }
            }
            Rvalue::EnumTag(base) => format!("((int64_t)({}).tag)", emit_op(base)),
            Rvalue::VariantPayload {
                base,
                variant,
                index,
                ..
            } => format!("({}).data.{variant}.f{index}", emit_op(base)),
            Rvalue::OptionVal(base) => format!("({}).val", emit_op(base)),
            Rvalue::ResultOkVal(base) => format!("({}).ok", emit_op(base)),
            Rvalue::ResultErrVal(base) => format!("({}).err", emit_op(base)),
        })
    }
}

fn local_name(id: LocalId) -> String {
    format!("_l{}", id.0)
}

fn emit_op(op: &Operand) -> String {
    match op {
        Operand::Copy(id) => local_name(*id),
        Operand::Int(n) => format!("((int64_t){n}LL)"),
        Operand::Float(x) => format!("{x:?}"),
        Operand::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        Operand::Str(s) => format!("ind_str_lit(\"{}\")", escape_c_str(s)),
        Operand::Unit => "0".to_string(),
    }
}

const RC_RUNTIME: &str = r#"
#define _POSIX_C_SOURCE 200809L
#include <arpa/inet.h>
#include <ctype.h>
#include <dirent.h>
#include <netinet/in.h>
#include <pthread.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <time.h>
#include <unistd.h>

static IndStr ind_str_upper(IndStr s) {
    char* buf = (char*)malloc(s->len + 1);
    if (!buf) ind_panic("out of memory");
    for (size_t i = 0; i < s->len; i++) buf[i] = (char)toupper((unsigned char)s->data[i]);
    buf[s->len] = '\0';
    IndStr res = ind_str_slice(buf, s->len);
    free(buf);
    return res;
}

static IndStr ind_str_lower(IndStr s) {
    char* buf = (char*)malloc(s->len + 1);
    if (!buf) ind_panic("out of memory");
    for (size_t i = 0; i < s->len; i++) buf[i] = (char)tolower((unsigned char)s->data[i]);
    buf[s->len] = '\0';
    IndStr res = ind_str_slice(buf, s->len);
    free(buf);
    return res;
}

static IndStr ind_list_join(IndList l, IndStr sep) {
    if (l->len == 0) return ind_str_lit("");
    size_t total = 0;
    for (size_t i = 0; i < l->len; i++) {
        IndStr item = *(IndStr*)(l->data + i * l->elem_size);
        total += item->len;
        if (i + 1 < l->len) total += sep->len;
    }
    char* buf = (char*)malloc(total + 1);
    if (!buf) ind_panic("out of memory");
    size_t pos = 0;
    for (size_t i = 0; i < l->len; i++) {
        IndStr item = *(IndStr*)(l->data + i * l->elem_size);
        memcpy(buf + pos, item->data, item->len);
        pos += item->len;
        if (i + 1 < l->len) {
            memcpy(buf + pos, sep->data, sep->len);
            pos += sep->len;
        }
    }
    buf[pos] = '\0';
    IndStr res = ind_str_slice(buf, pos);
    free(buf);
    return res;
}

static bool ind_append_file(IndStr p, IndStr c, IndStr* out_err) {
    FILE* f = fopen(p->data, "ab");
    if (!f) {
        *out_err = ind_str_lit("failed to open file");
        return false;
    }
    fwrite(c->data, 1, c->len, f);
    fclose(f);
    return true;
}

static bool ind_create_dir(const char* path) {
    struct stat st;
    if (stat(path, &st) == 0) return true;
    return mkdir(path, 0755) == 0;
}

static int64_t ind_str_index_of(IndStr s, IndStr sub) {
    if (sub->len == 0) return 0;
    const char* found = strstr(s->data, sub->data);
    if (!found) return -1;
    return (int64_t)(found - s->data);
}

static IndStr ind_str_repeat(IndStr s, int64_t count) {
    if (count <= 0 || s->len == 0) return ind_str_lit("");
    size_t total = s->len * (size_t)count;
    char* buf = (char*)malloc(total + 1);
    if (!buf) ind_panic("out of memory");
    for (int64_t i = 0; i < count; i++) {
        memcpy(buf + (size_t)i * s->len, s->data, s->len);
    }
    buf[total] = '\0';
    IndStr res = ind_str_slice(buf, total);
    free(buf);
    return res;
}

static bool ind_parse_float(IndStr s, double* out_val, IndStr* out_err) {
    char* end = NULL;
    double v = strtod(s->data, &end);
    if (end == s->data || *end != '\0') {
        *out_err = ind_str_lit("invalid float");
        return false;
    }
    *out_val = v;
    return true;
}

static IndList ind_list_reverse(IndList l) {
    IndList out = ind_list_new(l->elem_size);
    for (size_t i = l->len; i > 0; i--) {
        ind_list_push(out, l->data + (i - 1) * l->elem_size);
    }
    return out;
}

static IndList ind_list_slice(IndList l, int64_t start, int64_t end) {
    size_t lo = start < 0 ? 0 : (size_t)start;
    if (lo > l->len) lo = l->len;
    size_t hi = end < 0 ? 0 : (size_t)end;
    if (hi > l->len) hi = l->len;
    if (hi < lo) hi = lo;
    IndList out = ind_list_new(l->elem_size);
    for (size_t i = lo; i < hi; i++) {
        ind_list_push(out, l->data + i * l->elem_size);
    }
    return out;
}

static int ind_cmp_i64(const void* a, const void* b) {
    int64_t x = *(const int64_t*)a, y = *(const int64_t*)b;
    return (x > y) - (x < y);
}

static int ind_cmp_f64(const void* a, const void* b) {
    double x = *(const double*)a, y = *(const double*)b;
    return (x > y) - (x < y);
}

static int ind_cmp_str(const void* a, const void* b) {
    IndStr x = *(const IndStr*)a, y = *(const IndStr*)b;
    return strcmp(x->data, y->data);
}

static IndList ind_list_sort(IndList l, int kind) {
    IndList out = ind_list_new(l->elem_size);
    for (size_t i = 0; i < l->len; i++) {
        ind_list_push(out, l->data + i * l->elem_size);
    }
    if (out->len > 1) {
        if (kind == 1) qsort(out->data, out->len, out->elem_size, ind_cmp_f64);
        else if (kind == 2) qsort(out->data, out->len, out->elem_size, ind_cmp_str);
        else qsort(out->data, out->len, out->elem_size, ind_cmp_i64);
    }
    return out;
}

static int64_t ind_now_ms(void) {
    struct timeval tv;
    gettimeofday(&tv, NULL);
    return (int64_t)tv.tv_sec * 1000LL + (int64_t)(tv.tv_usec / 1000);
}

static void ind_sleep_ms(int64_t ms) {
    if (ms <= 0) return;
    struct timespec ts;
    ts.tv_sec = (time_t)(ms / 1000);
    ts.tv_nsec = (long)((ms % 1000) * 1000000LL);
    nanosleep(&ts, NULL);
}

static IndList ind_str_chars(IndStr s) {
    IndList l = ind_list_new(sizeof(IndStr));
    for (size_t i = 0; i < s->len; i++) {
        IndStr ch = ind_str_slice(s->data + i, 1);
        ind_list_push(l, &ch);
    }
    return l;
}

static IndStr ind_str_substring(IndStr s, int64_t start, int64_t end) {
    size_t lo = start < 0 ? 0 : (size_t)start;
    if (lo > s->len) lo = s->len;
    size_t hi = end < 0 ? 0 : (size_t)end;
    if (hi > s->len) hi = s->len;
    if (hi < lo) hi = lo;
    return ind_str_slice(s->data + lo, hi - lo);
}

static bool ind_file_exists(IndStr p) {
    struct stat st;
    return stat(p->data, &st) == 0;
}

static IndList ind_list_dir(IndStr p, IndStr* out_err) {
    DIR* d = opendir(p->data);
    if (!d) {
        *out_err = ind_str_lit("failed to open directory");
        return NULL;
    }
    IndList l = ind_list_new(sizeof(IndStr));
    struct dirent* ent;
    while ((ent = readdir(d)) != NULL) {
        if (strcmp(ent->d_name, ".") == 0 || strcmp(ent->d_name, "..") == 0) continue;
        IndStr s = ind_str_lit(ent->d_name);
        ind_list_push(l, &s);
    }
    closedir(d);
    return l;
}

static IndStr ind_exec(IndStr cmd, IndStr* out_err) {
    FILE* fp = popen(cmd->data, "r");
    if (!fp) {
        *out_err = ind_str_lit("popen failed");
        return NULL;
    }
    size_t cap = 1024;
    size_t len = 0;
    char* buf = (char*)malloc(cap);
    if (!buf) ind_panic("out of memory");
    for (;;) {
        if (len + 512 >= cap) {
            cap *= 2;
            buf = (char*)realloc(buf, cap);
            if (!buf) ind_panic("out of memory");
        }
        size_t n = fread(buf + len, 1, 512, fp);
        len += n;
        if (n < 512) break;
    }
    int rc = pclose(fp);
    if (rc != 0) {
        free(buf);
        *out_err = ind_str_lit("command failed");
        return NULL;
    }
    IndStr res = ind_str_slice(buf, len);
    free(buf);
    return res;
}

static void ind_str_retain(IndStr s) {
    if (s) __atomic_add_fetch(&s->rc, 1, __ATOMIC_RELAXED);
}

static void ind_str_release(IndStr s) {
    if (s && __atomic_sub_fetch(&s->rc, 1, __ATOMIC_ACQ_REL) == 0) free(s);
}

static void ind_list_retain(IndList l) {
    if (l) __atomic_add_fetch(&l->rc, 1, __ATOMIC_RELAXED);
}

static void ind_list_release(IndList l) {
    if (l && __atomic_sub_fetch(&l->rc, 1, __ATOMIC_ACQ_REL) == 0) {
        free(l->data);
        free(l);
    }
}

static IndStr ind_json_get(IndStr json, IndStr key, IndStr* out_err) {
    size_t klen = key->len;
    char* pat = (char*)malloc(klen + 3);
    if (!pat) ind_panic("out of memory");
    pat[0] = '"';
    memcpy(pat + 1, key->data, klen);
    pat[klen + 1] = '"';
    pat[klen + 2] = '\0';
    const char* found = strstr(json->data, pat);
    free(pat);
    if (!found) {
        *out_err = ind_str_lit("key not found");
        return NULL;
    }
    const char* p = found + klen + 2;
    while (*p == ' ' || *p == '\t' || *p == '\n' || *p == '\r') p++;
    if (*p != ':') {
        *out_err = ind_str_lit("invalid json");
        return NULL;
    }
    p++;
    while (*p == ' ' || *p == '\t' || *p == '\n' || *p == '\r') p++;
    if (*p == '"') {
        p++;
        const char* start = p;
        while (*p && *p != '"') {
            if (*p == '\\' && *(p + 1)) p += 2;
            else p++;
        }
        if (*p != '"') {
            *out_err = ind_str_lit("unterminated string");
            return NULL;
        }
        return ind_str_slice(start, (size_t)(p - start));
    }
    const char* start = p;
    while (*p && *p != ',' && *p != '}' && *p != ']' && *p != ' ' && *p != '\n' && *p != '\r' && *p != '\t') p++;
    if (p == start) {
        *out_err = ind_str_lit("invalid json value");
        return NULL;
    }
    return ind_str_slice(start, (size_t)(p - start));
}

static IndStr ind_str_trim(IndStr s) {
    size_t start = 0;
    while (start < s->len && (s->data[start] == ' ' || s->data[start] == '\t' || s->data[start] == '\n' || s->data[start] == '\r')) {
        start++;
    }
    size_t end = s->len;
    while (end > start && (s->data[end - 1] == ' ' || s->data[end - 1] == '\t' || s->data[end - 1] == '\n' || s->data[end - 1] == '\r')) {
        end--;
    }
    return ind_str_slice(s->data + start, end - start);
}

static bool ind_str_starts_with(IndStr s, IndStr prefix) {
    if (prefix->len > s->len) return false;
    return memcmp(s->data, prefix->data, prefix->len) == 0;
}

static IndList ind_str_split(IndStr s, IndStr sep) {
    IndList l = ind_list_new(sizeof(IndStr));
    if (sep->len == 0) {
        IndStr empty = ind_str_lit("");
        ind_list_push(l, &empty);
        for (size_t i = 0; i < s->len; i++) {
            IndStr ch = ind_str_slice(s->data + i, 1);
            ind_list_push(l, &ch);
        }
        if (s->len > 0) {
            IndStr empty2 = ind_str_lit("");
            ind_list_push(l, &empty2);
        }
        return l;
    }
    size_t start = 0;
    size_t i = 0;
    while (i + sep->len <= s->len) {
        if (memcmp(s->data + i, sep->data, sep->len) == 0) {
            IndStr part = ind_str_slice(s->data + start, i - start);
            ind_list_push(l, &part);
            i += sep->len;
            start = i;
        } else {
            i++;
        }
    }
    IndStr tail = ind_str_slice(s->data + start, s->len - start);
    ind_list_push(l, &tail);
    return l;
}

static bool ind_str_ends_with(IndStr s, IndStr suffix) {
    if (suffix->len > s->len) return false;
    return memcmp(s->data + (s->len - suffix->len), suffix->data, suffix->len) == 0;
}

static IndStr ind_str_replace(IndStr s, IndStr from, IndStr to) {
    if (from->len == 0) {
        return ind_str_slice(s->data, s->len);
    }
    size_t count = 0;
    size_t i = 0;
    while (i + from->len <= s->len) {
        if (memcmp(s->data + i, from->data, from->len) == 0) {
            count++;
            i += from->len;
        } else {
            i++;
        }
    }
    if (count == 0) {
        return ind_str_slice(s->data, s->len);
    }
    size_t new_len = s->len - count * from->len + count * to->len;
    IndStr obj = (IndStr)malloc(sizeof(IndStrObj) + new_len + 1);
    if (!obj) ind_panic("out of memory");
    obj->rc = 1;
    obj->len = new_len;
    size_t dst = 0;
    size_t src = 0;
    while (src + from->len <= s->len) {
        if (memcmp(s->data + src, from->data, from->len) == 0) {
            memcpy(obj->data + dst, to->data, to->len);
            dst += to->len;
            src += from->len;
        } else {
            obj->data[dst++] = s->data[src++];
        }
    }
    while (src < s->len) {
        obj->data[dst++] = s->data[src++];
    }
    obj->data[new_len] = '\0';
    return obj;
}

static bool ind_parse_int(IndStr s, int64_t* out_val, IndStr* out_err) {
    if (s->len == 0) {
        *out_err = ind_str_lit("cannot parse integer from empty string");
        return false;
    }
    size_t i = 0;
    bool neg = false;
    if (s->data[i] == '-') {
        neg = true;
        i++;
    } else if (s->data[i] == '+') {
        i++;
    }
    if (i == s->len) {
        *out_err = ind_str_lit("invalid digit found in string");
        return false;
    }
    uint64_t acc = 0;
    uint64_t limit = neg ? ((uint64_t)INT64_MAX + 1ULL) : (uint64_t)INT64_MAX;
    for (; i < s->len; i++) {
        char c = s->data[i];
        if (c < '0' || c > '9') {
            *out_err = ind_str_lit("invalid digit found in string");
            return false;
        }
        uint64_t d = (uint64_t)(c - '0');
        if (acc > (limit - d) / 10ULL) {
            *out_err = ind_str_lit("number too large to fit in target type");
            return false;
        }
        acc = acc * 10ULL + d;
    }
    *out_val = neg ? (acc == (uint64_t)INT64_MAX + 1ULL ? INT64_MIN : -(int64_t)acc) : (int64_t)acc;
    return true;
}

typedef struct IndMapObj {
    int64_t rc;
    size_t len;
    size_t cap;
    size_t key_size;
    size_t val_size;
    int str_key;
    char* keys;
    char* vals;
} IndMapObj;
typedef IndMapObj* IndMap;

static IndMap ind_map_new(size_t key_size, size_t val_size, int str_key) {
    IndMap m = (IndMap)malloc(sizeof(IndMapObj));
    if (!m) ind_panic("out of memory");
    m->rc = 1;
    m->len = 0;
    m->cap = 8;
    m->key_size = key_size;
    m->val_size = val_size;
    m->str_key = str_key;
    m->keys = (char*)malloc(m->cap * key_size);
    m->vals = (char*)malloc(m->cap * val_size);
    if (!m->keys || !m->vals) ind_panic("out of memory");
    return m;
}

static void ind_map_retain(IndMap m) {
    if (m) __atomic_add_fetch(&m->rc, 1, __ATOMIC_RELAXED);
}

static void ind_map_release(IndMap m) {
    if (m && __atomic_sub_fetch(&m->rc, 1, __ATOMIC_ACQ_REL) == 0) {
        free(m->keys);
        free(m->vals);
        free(m);
    }
}

static int64_t ind_map_find(IndMap m, const void* key) {
    for (size_t i = 0; i < m->len; i++) {
        const char* kptr = m->keys + i * m->key_size;
        if (m->str_key) {
            IndStr a = *(const IndStr*)kptr;
            IndStr b = *(const IndStr*)key;
            if (ind_str_eq(a, b)) return (int64_t)i;
        } else {
            if (memcmp(kptr, key, m->key_size) == 0) return (int64_t)i;
        }
    }
    return -1;
}

static void ind_map_set(IndMap m, const void* key, const void* val) {
    int64_t idx = ind_map_find(m, key);
    if (idx >= 0) {
        memcpy(m->vals + (size_t)idx * m->val_size, val, m->val_size);
        return;
    }
    if (m->len == m->cap) {
        m->cap *= 2;
        m->keys = (char*)realloc(m->keys, m->cap * m->key_size);
        m->vals = (char*)realloc(m->vals, m->cap * m->val_size);
        if (!m->keys || !m->vals) ind_panic("out of memory");
    }
    memcpy(m->keys + m->len * m->key_size, key, m->key_size);
    memcpy(m->vals + m->len * m->val_size, val, m->val_size);
    m->len++;
}

static void* ind_map_get_ptr(IndMap m, const void* key) {
    int64_t idx = ind_map_find(m, key);
    if (idx < 0) return NULL;
    return m->vals + (size_t)idx * m->val_size;
}

static bool ind_map_contains(IndMap m, const void* key) {
    return ind_map_find(m, key) >= 0;
}

static bool ind_map_remove(IndMap m, const void* key) {
    int64_t idx = ind_map_find(m, key);
    if (idx < 0) return false;
    size_t i = (size_t)idx;
    if (i + 1 < m->len) {
        memmove(m->keys + i * m->key_size, m->keys + (i + 1) * m->key_size, (m->len - i - 1) * m->key_size);
        memmove(m->vals + i * m->val_size, m->vals + (i + 1) * m->val_size, (m->len - i - 1) * m->val_size);
    }
    m->len--;
    return true;
}

static IndList ind_map_keys(IndMap m) {
    IndList l = ind_list_new(m->key_size);
    for (size_t i = 0; i < m->len; i++) {
        ind_list_push(l, m->keys + i * m->key_size);
    }
    return l;
}

typedef struct {
    int64_t rc;
    void* fn;
    void* env;
    void (*drop_env)(void*);
} IndClosureObj;
typedef IndClosureObj* IndClosure;

static IndClosure ind_closure_new(void* fn, void* env, void (*drop_env)(void*)) {
    IndClosure c = (IndClosure)malloc(sizeof(IndClosureObj));
    if (!c) ind_panic("out of memory");
    c->rc = 1;
    c->fn = fn;
    c->env = env;
    c->drop_env = drop_env;
    return c;
}

static void ind_closure_retain(IndClosure c) {
    if (c) __atomic_add_fetch(&c->rc, 1, __ATOMIC_RELAXED);
}

static void ind_closure_release(IndClosure c) {
    if (c && __atomic_sub_fetch(&c->rc, 1, __ATOMIC_ACQ_REL) == 0) {
        if (c->drop_env && c->env) c->drop_env(c->env);
        free(c);
    }
}

typedef struct {
    int64_t rc;
    pthread_t thread;
    void* result;
    int joined;
} IndTaskObj;
typedef IndTaskObj* IndTask;

static IndTask ind_task_spawn(IndClosure c, void* (*trampoline)(void*)) {
    IndTask t = (IndTask)malloc(sizeof(IndTaskObj));
    if (!t) ind_panic("out of memory");
    t->rc = 1;
    t->result = NULL;
    t->joined = 0;
    ind_closure_retain(c);
    if (pthread_create(&t->thread, NULL, trampoline, (void*)c) != 0) {
        ind_panic("pthread_create failed");
    }
    return t;
}

static void* ind_task_join(IndTask t) {
    if (!t->joined) {
        pthread_join(t->thread, &t->result);
        t->joined = 1;
    }
    return t->result;
}

static void ind_task_retain(IndTask t) {
    if (t) __atomic_add_fetch(&t->rc, 1, __ATOMIC_RELAXED);
}

static void ind_task_release(IndTask t) {
    if (t && __atomic_sub_fetch(&t->rc, 1, __ATOMIC_ACQ_REL) == 0) {
        if (!t->joined) pthread_join(t->thread, NULL);
        free(t);
    }
}

typedef struct IndChanNode {
    void* data;
    struct IndChanNode* next;
} IndChanNode;

typedef struct {
    int64_t rc;
    pthread_mutex_t mu;
    pthread_cond_t cv;
    IndChanNode* head;
    IndChanNode* tail;
    size_t elem_size;
} IndChanObj;
typedef IndChanObj* IndChan;

static IndChan ind_chan_new(size_t elem_size) {
    IndChan ch = (IndChan)malloc(sizeof(IndChanObj));
    if (!ch) ind_panic("out of memory");
    ch->rc = 1;
    pthread_mutex_init(&ch->mu, NULL);
    pthread_cond_init(&ch->cv, NULL);
    ch->head = NULL;
    ch->tail = NULL;
    ch->elem_size = elem_size > 0 ? elem_size : 1;
    return ch;
}

static void ind_chan_send(IndChan ch, const void* val) {
    IndChanNode* node = (IndChanNode*)malloc(sizeof(IndChanNode));
    if (!node) ind_panic("out of memory");
    node->data = malloc(ch->elem_size);
    if (!node->data) ind_panic("out of memory");
    memcpy(node->data, val, ch->elem_size);
    node->next = NULL;
    pthread_mutex_lock(&ch->mu);
    if (ch->tail) {
        ch->tail->next = node;
        ch->tail = node;
    } else {
        ch->head = node;
        ch->tail = node;
    }
    pthread_cond_signal(&ch->cv);
    pthread_mutex_unlock(&ch->mu);
}

static void ind_chan_recv(IndChan ch, void* out) {
    pthread_mutex_lock(&ch->mu);
    while (!ch->head) {
        pthread_cond_wait(&ch->cv, &ch->mu);
    }
    IndChanNode* node = ch->head;
    ch->head = node->next;
    if (!ch->head) ch->tail = NULL;
    pthread_mutex_unlock(&ch->mu);
    memcpy(out, node->data, ch->elem_size);
    free(node->data);
    free(node);
}

static void ind_chan_retain(IndChan ch) {
    if (ch) __atomic_add_fetch(&ch->rc, 1, __ATOMIC_RELAXED);
}

static void ind_chan_release(IndChan ch) {
    if (ch && __atomic_sub_fetch(&ch->rc, 1, __ATOMIC_ACQ_REL) == 0) {
        IndChanNode* cur = ch->head;
        while (cur) {
            IndChanNode* nxt = cur->next;
            free(cur->data);
            free(cur);
            cur = nxt;
        }
        pthread_mutex_destroy(&ch->mu);
        pthread_cond_destroy(&ch->cv);
        free(ch);
    }
}

typedef struct {
    int64_t rc;
    int fd;
    uint16_t port;
} IndSocketObj;
typedef IndSocketObj* IndSocket;

static IndSocket ind_socket_new(int fd, uint16_t port) {
    IndSocket s = (IndSocket)malloc(sizeof(IndSocketObj));
    if (!s) ind_panic("out of memory");
    s->rc = 1;
    s->fd = fd;
    s->port = port;
    return s;
}

static void ind_socket_retain(IndSocket s) {
    if (s) __atomic_add_fetch(&s->rc, 1, __ATOMIC_RELAXED);
}

static void ind_socket_close(IndSocket s) {
    if (s && s->fd >= 0) {
        close(s->fd);
        s->fd = -1;
    }
}

static void ind_socket_release(IndSocket s) {
    if (s && __atomic_sub_fetch(&s->rc, 1, __ATOMIC_ACQ_REL) == 0) {
        if (s->fd >= 0) close(s->fd);
        free(s);
    }
}

static bool ind_parse_sockaddr(const char* addr, struct sockaddr_in* out) {
    const char* colon = strrchr(addr, ':');
    if (!colon) return false;
    size_t ip_len = (size_t)(colon - addr);
    if (ip_len == 0 || ip_len >= 64) return false;
    char ip[64];
    memcpy(ip, addr, ip_len);
    ip[ip_len] = '\0';
    int port = atoi(colon + 1);
    if (port < 0 || port > 65535) return false;
    memset(out, 0, sizeof(*out));
    out->sin_family = AF_INET;
    out->sin_port = htons((uint16_t)port);
    return inet_pton(AF_INET, ip, &out->sin_addr) == 1;
}

static IndSocket ind_tcp_listen(IndStr addr, IndStr* out_err) {
    struct sockaddr_in sa;
    if (!ind_parse_sockaddr(addr->data, &sa)) {
        *out_err = ind_str_lit("invalid socket address");
        return NULL;
    }
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    if (fd < 0) {
        *out_err = ind_str_lit("socket failed");
        return NULL;
    }
    int opt = 1;
    setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &opt, sizeof(opt));
    if (bind(fd, (struct sockaddr*)&sa, sizeof(sa)) < 0) {
        close(fd);
        *out_err = ind_str_lit("bind failed");
        return NULL;
    }
    if (listen(fd, 64) < 0) {
        close(fd);
        *out_err = ind_str_lit("listen failed");
        return NULL;
    }
    struct sockaddr_in bound;
    socklen_t len = sizeof(bound);
    uint16_t port = 0;
    if (getsockname(fd, (struct sockaddr*)&bound, &len) == 0) {
        port = ntohs(bound.sin_port);
    }
    return ind_socket_new(fd, port);
}

static IndSocket ind_tcp_accept(IndSocket l, IndStr* out_err) {
    if (!l || l->fd < 0) {
        *out_err = ind_str_lit("listener closed");
        return NULL;
    }
    int cfd = accept(l->fd, NULL, NULL);
    if (cfd < 0) {
        *out_err = ind_str_lit("accept failed");
        return NULL;
    }
    return ind_socket_new(cfd, 0);
}

static IndSocket ind_tcp_connect(IndStr addr, IndStr* out_err) {
    struct sockaddr_in sa;
    if (!ind_parse_sockaddr(addr->data, &sa)) {
        *out_err = ind_str_lit("invalid socket address");
        return NULL;
    }
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    if (fd < 0) {
        *out_err = ind_str_lit("socket failed");
        return NULL;
    }
    if (connect(fd, (struct sockaddr*)&sa, sizeof(sa)) < 0) {
        close(fd);
        *out_err = ind_str_lit("connect failed");
        return NULL;
    }
    return ind_socket_new(fd, 0);
}

static bool ind_tcp_write(IndSocket s, IndStr data, IndStr* out_err) {
    if (!s || s->fd < 0) {
        *out_err = ind_str_lit("stream closed");
        return false;
    }
    size_t sent = 0;
    while (sent < data->len) {
        ssize_t n = send(s->fd, data->data + sent, data->len - sent, 0);
        if (n <= 0) {
            *out_err = ind_str_lit("send failed");
            return false;
        }
        sent += (size_t)n;
    }
    return true;
}

static IndStr ind_tcp_read(IndSocket s, IndStr* out_err) {
    if (!s || s->fd < 0) {
        *out_err = ind_str_lit("stream closed");
        return NULL;
    }
    char buf[4096];
    ssize_t n = recv(s->fd, buf, sizeof(buf), 0);
    if (n < 0) {
        *out_err = ind_str_lit("recv failed");
        return NULL;
    }
    return ind_str_slice(buf, (size_t)n);
}

"#;
