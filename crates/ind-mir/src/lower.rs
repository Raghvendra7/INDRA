//! Lowering from IND-RA AST to MIR.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use ind_syntax::ast::*;
use ind_types::Type;

use crate::ir::*;

pub fn lower(program: &Program) -> Result<MirProgram, String> {
    let mut lowerer = ProgramLowerer::new();
    lowerer.collect_items(program);
    let mut functions = Vec::new();
    for item in &program.items {
        match item {
            Item::Fn(f) if f.type_params.is_empty() => {
                functions.push(lowerer.lower_fn(f)?);
            }
            Item::Impl(imp) => {
                for m in &imp.methods {
                    let (mangled, params, ret) = lowerer
                        .methods
                        .get(&(imp.target.clone(), m.name.clone()))
                        .cloned()
                        .unwrap_or_else(|| {
                            (
                                format!("{}__{}", imp.target, m.name),
                                Vec::new(),
                                Type::Unit,
                            )
                        });
                    functions.push(lowerer.lower_fn_inner(m, mangled, params, ret)?);
                }
            }
            _ => {}
        }
    }
    functions.extend(lowerer.extra_fns.into_inner());
    Ok(MirProgram {
        structs: lowerer.structs.into_inner(),
        enums: lowerer.enums.into_inner(),
        functions,
    })
}

type StructFields = Vec<(String, Type)>;
type GenericStructDef = (Vec<String>, StructFields);
type EnumVariants = Vec<(String, Vec<Type>)>;
type GenericEnumDef = (Vec<String>, EnumVariants);
type GenericFnDef = (FnDef, Vec<Type>, Type);

struct ProgramLowerer {
    structs: RefCell<HashMap<String, StructFields>>,
    generic_structs: HashMap<String, GenericStructDef>,
    struct_inst_args: RefCell<HashMap<String, (String, Vec<Type>)>>,
    enums: RefCell<HashMap<String, EnumVariants>>,
    generic_enums: HashMap<String, GenericEnumDef>,
    enum_inst_args: RefCell<HashMap<String, (String, Vec<Type>)>>,
    type_param_scope: HashSet<String>,
    current_self: Option<Type>,
    fn_sigs: HashMap<String, (Vec<Type>, Type)>,
    fn_params: HashMap<String, Vec<(String, Option<Expr>)>>,
    methods: HashMap<(String, String), (String, Vec<Type>, Type)>,
    generic_fns: HashMap<String, GenericFnDef>,
    instantiated_fn_names: RefCell<HashSet<String>>,
    extra_fns: RefCell<Vec<MirFn>>,
    next_closure_id: RefCell<usize>,
}

impl ProgramLowerer {
    fn new() -> Self {
        Self {
            structs: RefCell::new(HashMap::new()),
            generic_structs: HashMap::new(),
            struct_inst_args: RefCell::new(HashMap::new()),
            enums: RefCell::new(HashMap::new()),
            generic_enums: HashMap::new(),
            enum_inst_args: RefCell::new(HashMap::new()),
            type_param_scope: HashSet::new(),
            current_self: None,
            fn_sigs: HashMap::new(),
            fn_params: HashMap::new(),
            methods: HashMap::new(),
            generic_fns: HashMap::new(),
            instantiated_fn_names: RefCell::new(HashSet::new()),
            extra_fns: RefCell::new(Vec::new()),
            next_closure_id: RefCell::new(0),
        }
    }

    fn instantiate_struct(&self, name: &str, args: &[Type]) -> String {
        let mangled = mangle_inst(name, args);
        if !self.structs.borrow().contains_key(&mangled) {
            self.struct_inst_args
                .borrow_mut()
                .insert(mangled.clone(), (name.to_string(), args.to_vec()));
            if let Some((tparams, fields)) = self.generic_structs.get(name) {
                let subst: HashMap<String, Type> =
                    tparams.iter().cloned().zip(args.iter().cloned()).collect();
                let concrete: Vec<(String, Type)> = fields
                    .iter()
                    .map(|(fnm, fty)| (fnm.clone(), subst_type(fty, &subst)))
                    .collect();
                self.structs.borrow_mut().insert(mangled.clone(), concrete);
            }
        }
        mangled
    }

    fn instantiate_enum(&self, name: &str, args: &[Type]) -> String {
        let mangled = mangle_inst(name, args);
        if !self.enums.borrow().contains_key(&mangled) {
            self.enum_inst_args
                .borrow_mut()
                .insert(mangled.clone(), (name.to_string(), args.to_vec()));
            if let Some((tparams, variants)) = self.generic_enums.get(name) {
                let subst: HashMap<String, Type> =
                    tparams.iter().cloned().zip(args.iter().cloned()).collect();
                let concrete: Vec<(String, Vec<Type>)> = variants
                    .iter()
                    .map(|(vnm, ps)| {
                        (
                            vnm.clone(),
                            ps.iter().map(|t| subst_type(t, &subst)).collect(),
                        )
                    })
                    .collect();
                self.enums.borrow_mut().insert(mangled.clone(), concrete);
            }
        }
        mangled
    }

    fn resolve_type(&self, te: &TypeExpr) -> Type {
        match te {
            TypeExpr::Unit(_) => Type::Unit,
            TypeExpr::Fn { params, ret, .. } => Type::Fn(
                params.iter().map(|p| self.resolve_type(p)).collect(),
                Box::new(self.resolve_type(ret)),
            ),
            TypeExpr::Named { name, args, .. } => match name.as_str() {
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
                _ if self.generic_structs.contains_key(name) => {
                    let resolved: Vec<Type> = args.iter().map(|a| self.resolve_type(a)).collect();
                    if resolved.iter().any(has_type_param) {
                        Type::GenericStruct(name.clone(), resolved)
                    } else {
                        Type::Struct(self.instantiate_struct(name, &resolved))
                    }
                }
                _ if self.generic_enums.contains_key(name) => {
                    let resolved: Vec<Type> = args.iter().map(|a| self.resolve_type(a)).collect();
                    if resolved.iter().any(has_type_param) {
                        Type::GenericEnum(name.clone(), resolved)
                    } else {
                        Type::Enum(self.instantiate_enum(name, &resolved))
                    }
                }
                _ if self.structs.borrow().contains_key(name) => Type::Struct(name.clone()),
                _ if self.enums.borrow().contains_key(name) => Type::Enum(name.clone()),
                _ => Type::Unknown,
            },
        }
    }

    fn collect_items(&mut self, program: &Program) {
        for item in &program.items {
            match item {
                Item::Struct(s) => {
                    if s.type_params.is_empty() {
                        self.structs.borrow_mut().insert(s.name.clone(), Vec::new());
                    } else {
                        self.generic_structs
                            .insert(s.name.clone(), (s.type_params.clone(), Vec::new()));
                    }
                }
                Item::Enum(e) => {
                    if e.type_params.is_empty() {
                        self.enums.borrow_mut().insert(e.name.clone(), Vec::new());
                    } else {
                        self.generic_enums
                            .insert(e.name.clone(), (e.type_params.clone(), Vec::new()));
                    }
                }
                Item::Fn(_) | Item::Import(_) | Item::Impl(_) | Item::Trait(_) => {}
            }
        }
        for item in &program.items {
            match item {
                Item::Struct(s) => {
                    self.type_param_scope = s.type_params.iter().cloned().collect();
                    let fields = s
                        .fields
                        .iter()
                        .map(|f| (f.name.clone(), self.resolve_type(&f.ty)))
                        .collect();
                    self.type_param_scope.clear();
                    if s.type_params.is_empty() {
                        self.structs.borrow_mut().insert(s.name.clone(), fields);
                    } else {
                        self.generic_structs
                            .insert(s.name.clone(), (s.type_params.clone(), fields));
                    }
                }
                Item::Enum(e) => {
                    self.type_param_scope = e.type_params.iter().cloned().collect();
                    let variants = e
                        .variants
                        .iter()
                        .map(|v| {
                            let ps = v.payload.iter().map(|t| self.resolve_type(t)).collect();
                            (v.name.clone(), ps)
                        })
                        .collect();
                    self.type_param_scope.clear();
                    if e.type_params.is_empty() {
                        self.enums.borrow_mut().insert(e.name.clone(), variants);
                    } else {
                        self.generic_enums
                            .insert(e.name.clone(), (e.type_params.clone(), variants));
                    }
                }
                Item::Fn(f) => {
                    self.type_param_scope = f.type_params.iter().cloned().collect();
                    let params: Vec<Type> =
                        f.params.iter().map(|p| self.resolve_type(&p.ty)).collect();
                    let ret = f
                        .ret_type
                        .as_ref()
                        .map(|t| self.resolve_type(t))
                        .unwrap_or(Type::Unit);
                    self.type_param_scope.clear();
                    if f.type_params.is_empty() {
                        self.fn_sigs.insert(f.name.clone(), (params, ret));
                        self.fn_params.insert(
                            f.name.clone(),
                            f.params
                                .iter()
                                .map(|p| (p.name.clone(), p.default.clone()))
                                .collect(),
                        );
                    } else {
                        self.generic_fns
                            .insert(f.name.clone(), (f.clone(), params, ret));
                    }
                }
                Item::Import(_) | Item::Trait(_) => {}
                Item::Impl(imp) => {
                    let self_ty = if self.structs.borrow().contains_key(&imp.target) {
                        Type::Struct(imp.target.clone())
                    } else if self.enums.borrow().contains_key(&imp.target) {
                        Type::Enum(imp.target.clone())
                    } else {
                        Type::Unknown
                    };
                    self.current_self = Some(self_ty);
                    for m in &imp.methods {
                        let params: Vec<Type> =
                            m.params.iter().map(|p| self.resolve_type(&p.ty)).collect();
                        let ret = m
                            .ret_type
                            .as_ref()
                            .map(|t| self.resolve_type(t))
                            .unwrap_or(Type::Unit);
                        let mangled = format!("{}__{}", imp.target, m.name);
                        self.methods
                            .insert((imp.target.clone(), m.name.clone()), (mangled, params, ret));
                    }
                    self.current_self = None;
                }
            }
        }
    }

    fn instantiate_fn(
        &self,
        name: &str,
        mangled: &str,
        subst: &HashMap<String, Type>,
    ) -> Result<(), String> {
        if !self
            .instantiated_fn_names
            .borrow_mut()
            .insert(mangled.to_string())
        {
            return Ok(());
        }
        let (fdef, raw_params, raw_ret) = self
            .generic_fns
            .get(name)
            .cloned()
            .ok_or_else(|| format!("unknown generic function `{name}`"))?;
        let param_tys: Vec<Type> = raw_params
            .iter()
            .map(|t| self.subst_and_inst(t, subst))
            .collect();
        let ret_ty = self.subst_and_inst(&raw_ret, subst);
        let mir_fn = self.lower_fn_inner(&fdef, mangled.to_string(), param_tys, ret_ty)?;
        self.extra_fns.borrow_mut().push(mir_fn);
        Ok(())
    }

    fn subst_and_inst(&self, ty: &Type, subst: &HashMap<String, Type>) -> Type {
        match ty {
            Type::Param(p) => subst.get(p).cloned().unwrap_or(Type::Unknown),
            Type::List(t) => Type::List(Box::new(self.subst_and_inst(t, subst))),
            Type::Map(k, v) => Type::Map(
                Box::new(self.subst_and_inst(k, subst)),
                Box::new(self.subst_and_inst(v, subst)),
            ),
            Type::Option(t) => Type::Option(Box::new(self.subst_and_inst(t, subst))),
            Type::Result(o, e) => Type::Result(
                Box::new(self.subst_and_inst(o, subst)),
                Box::new(self.subst_and_inst(e, subst)),
            ),
            Type::GenericStruct(n, args) => {
                let resolved: Vec<Type> =
                    args.iter().map(|a| self.subst_and_inst(a, subst)).collect();
                Type::Struct(self.instantiate_struct(n, &resolved))
            }
            Type::GenericEnum(n, args) => {
                let resolved: Vec<Type> =
                    args.iter().map(|a| self.subst_and_inst(a, subst)).collect();
                Type::Enum(self.instantiate_enum(n, &resolved))
            }
            other => other.clone(),
        }
    }

    fn lower_fn(&self, f: &FnDef) -> Result<MirFn, String> {
        let (param_tys, ret_ty) = self
            .fn_sigs
            .get(&f.name)
            .cloned()
            .unwrap_or_else(|| (Vec::new(), Type::Unit));
        self.lower_fn_inner(f, f.name.clone(), param_tys, ret_ty)
    }

    fn lower_fn_inner(
        &self,
        f: &FnDef,
        fn_name: String,
        param_tys: Vec<Type>,
        ret_ty: Type,
    ) -> Result<MirFn, String> {
        let mut fl = FnLowerer::new(self, ret_ty.clone());

        let mut params = Vec::with_capacity(f.params.len());
        for (p, ty) in f.params.iter().zip(param_tys.iter()) {
            let id = fl.alloc_local(Some(p.name.clone()), ty.clone());
            fl.define_var(p.name.clone(), id, ty.clone(), false);
            params.push((id, ty.clone()));
        }

        let expected = if ret_ty == Type::Unit {
            None
        } else {
            Some(&ret_ty)
        };
        let (tail_op, _) = fl.lower_block(&f.body, expected)?;
        if !fl.terminated {
            if ret_ty == Type::Unit {
                fl.emit_release_all_scopes(None);
                fl.terminate(Terminator::Return(None));
            } else {
                let ret_op = tail_op.unwrap_or(Operand::Unit);
                if let Operand::Copy(id) = &ret_op {
                    if is_refcounted(&ret_ty) {
                        fl.push_stmt(MirStmt::Retain(*id));
                    }
                }
                fl.emit_release_all_scopes(None);
                fl.terminate(Terminator::Return(Some(ret_op)));
            }
        }

        Ok(MirFn {
            name: fn_name,
            params,
            capture_count: 0,
            ret: ret_ty,
            locals: fl.locals,
            blocks: fl.blocks,
        })
    }
}

struct FnLowerer<'a> {
    prog: &'a ProgramLowerer,
    ret_ty: Type,
    locals: Vec<MirLocal>,
    blocks: Vec<BasicBlock>,
    current_bb: BlockId,
    terminated: bool,
    scopes: Vec<HashMap<String, (LocalId, Type)>>,
    rc_scopes: Vec<Vec<LocalId>>,
    defer_scopes: Vec<Vec<Expr>>,
    loop_stack: Vec<(BlockId, BlockId)>,
    current_line: usize,
}

impl<'a> FnLowerer<'a> {
    fn new(prog: &'a ProgramLowerer, ret_ty: Type) -> Self {
        let mut fl = Self {
            prog,
            ret_ty,
            locals: Vec::new(),
            blocks: Vec::new(),
            current_bb: BlockId(0),
            terminated: false,
            scopes: vec![HashMap::new()],
            rc_scopes: vec![Vec::new()],
            defer_scopes: vec![Vec::new()],
            loop_stack: Vec::new(),
            current_line: 0,
        };
        let entry = fl.new_block();
        fl.current_bb = entry;
        fl
    }

    fn new_block(&mut self) -> BlockId {
        let id = BlockId(self.blocks.len());
        self.blocks.push(BasicBlock {
            id,
            stmts: Vec::new(),
            stmt_lines: Vec::new(),
            term: Terminator::Unreachable,
        });
        id
    }

    fn switch_to(&mut self, bb: BlockId) {
        self.current_bb = bb;
        self.terminated = false;
    }

    fn push_stmt(&mut self, stmt: MirStmt) {
        if !self.terminated {
            let bb = &mut self.blocks[self.current_bb.0];
            bb.stmts.push(stmt);
            bb.stmt_lines.push(self.current_line);
        }
    }

    fn terminate(&mut self, term: Terminator) {
        if !self.terminated {
            self.blocks[self.current_bb.0].term = term;
            self.terminated = true;
        }
    }

    fn alloc_local(&mut self, name: Option<String>, ty: Type) -> LocalId {
        let id = LocalId(self.locals.len());
        self.locals.push(MirLocal { id, name, ty });
        id
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
        self.rc_scopes.push(Vec::new());
        self.defer_scopes.push(Vec::new());
    }

    fn pop_scope(&mut self) -> Result<(), String> {
        if let Some(defers) = self.defer_scopes.pop() {
            for expr in defers.into_iter().rev() {
                let _ = self.lower_expr(&expr, None)?;
            }
        }
        if let Some(rc_locals) = self.rc_scopes.pop() {
            for id in rc_locals.into_iter().rev() {
                self.push_stmt(MirStmt::Release(id));
            }
        }
        self.scopes.pop();
        Ok(())
    }

    fn emit_all_defers(&mut self) -> Result<(), String> {
        let all: Vec<Expr> = self
            .defer_scopes
            .iter()
            .rev()
            .flat_map(|s| s.iter().rev().cloned())
            .collect();
        for expr in all {
            let _ = self.lower_expr(&expr, None)?;
        }
        Ok(())
    }

    fn emit_release_all_scopes(&mut self, skip: Option<LocalId>) {
        let all: Vec<LocalId> = self
            .rc_scopes
            .iter()
            .rev()
            .flat_map(|s| s.iter().rev().copied())
            .filter(|id| Some(*id) != skip)
            .collect();
        for id in all {
            self.push_stmt(MirStmt::Release(id));
        }
    }

    fn update_set_elem_ty(&mut self, set_id: LocalId, elem_ty: Type) {
        let new_ty = Type::Set(Box::new(elem_ty.clone()));
        let mut orig_id = set_id;
        let mut changed = true;
        while changed {
            changed = false;
            for bb in &self.blocks {
                for stmt in &bb.stmts {
                    if let MirStmt::Assign(id, Rvalue::Use(Operand::Copy(src))) = stmt {
                        if *id == orig_id && *src != orig_id {
                            orig_id = *src;
                            changed = true;
                        }
                    }
                }
            }
        }
        self.locals[set_id.0].ty = new_ty.clone();
        self.locals[orig_id.0].ty = new_ty.clone();
        for scope in &mut self.scopes {
            for (id, ty) in scope.values_mut() {
                if *id == set_id || *id == orig_id {
                    *ty = new_ty.clone();
                }
            }
        }
        for bb in &mut self.blocks {
            for stmt in &mut bb.stmts {
                if let MirStmt::Assign(id, Rvalue::SetNew(et)) = stmt {
                    if (*id == set_id || *id == orig_id) && *et == Type::Unknown {
                        *et = elem_ty.clone();
                    }
                }
            }
        }
    }

    fn update_channel_elem_ty(&mut self, ch_id: LocalId, elem_ty: Type) {
        let new_ty = Type::Channel(Box::new(elem_ty.clone()));
        self.locals[ch_id.0].ty = new_ty.clone();
        for scope in &mut self.scopes {
            for (id, ty) in scope.values_mut() {
                if *id == ch_id {
                    *ty = new_ty.clone();
                }
            }
        }
        for bb in &mut self.blocks {
            for stmt in &mut bb.stmts {
                if let MirStmt::Assign(id, Rvalue::ChannelNew(et)) = stmt {
                    if *id == ch_id && *et == Type::Unknown {
                        *et = elem_ty.clone();
                    }
                }
            }
        }
    }

    fn define_var(&mut self, name: String, id: LocalId, ty: Type, owned_rc: bool) {
        if let Some(top) = self.scopes.last_mut() {
            top.insert(name, (id, ty.clone()));
        }
        if owned_rc && is_refcounted(&ty) {
            if let Some(rc_top) = self.rc_scopes.last_mut() {
                rc_top.push(id);
            }
        }
    }

    fn lookup_var(&self, name: &str) -> Option<(LocalId, Type)> {
        for s in self.scopes.iter().rev() {
            if let Some(entry) = s.get(name) {
                return Some(entry.clone());
            }
        }
        None
    }

    fn assign_to_new_local(&mut self, rval: Rvalue, ty: Type) -> LocalId {
        let id = self.alloc_local(None, ty.clone());
        if let Rvalue::Use(Operand::Copy(src)) = &rval {
            if is_refcounted(&ty) {
                self.push_stmt(MirStmt::Retain(*src));
            }
        }
        self.push_stmt(MirStmt::Assign(id, rval));
        if is_refcounted(&ty) {
            if let Some(rc_top) = self.rc_scopes.last_mut() {
                rc_top.push(id);
            }
        }
        id
    }

    fn lower_block(
        &mut self,
        block: &Block,
        expected: Option<&Type>,
    ) -> Result<(Option<Operand>, Type), String> {
        self.push_scope();
        for stmt in &block.stmts {
            self.lower_stmt(stmt)?;
            if self.terminated {
                break;
            }
        }
        let res = if !self.terminated {
            if let Some(tail) = &block.tail {
                let (op, ty) = self.lower_expr(tail, expected)?;
                if !self.terminated {
                    if let Operand::Copy(id) = &op {
                        if is_refcounted(&ty) {
                            self.push_stmt(MirStmt::Retain(*id));
                        }
                    }
                }
                (Some(op), ty)
            } else {
                (None, Type::Unit)
            }
        } else {
            (None, Type::Unit)
        };
        if !self.terminated {
            self.pop_scope()?;
        } else {
            self.defer_scopes.pop();
            self.rc_scopes.pop();
            self.scopes.pop();
        }
        Ok(res)
    }

    fn lower_stmt(&mut self, stmt: &Stmt) -> Result<(), String> {
        let prev_line = self.current_line;
        self.current_line = match stmt {
            Stmt::Let { span, .. }
            | Stmt::LetStruct { span, .. }
            | Stmt::Assign { span, .. }
            | Stmt::Return { span, .. }
            | Stmt::While { span, .. }
            | Stmt::For { span, .. }
            | Stmt::Loop { span, .. } => span.start.line,
            Stmt::Break(sp) | Stmt::Continue(sp) => sp.start.line,
            Stmt::Expr(_) | Stmt::Defer(_) => prev_line,
        };
        let res = self.lower_stmt_inner(stmt);
        self.current_line = prev_line;
        res
    }

    fn lower_stmt_inner(&mut self, stmt: &Stmt) -> Result<(), String> {
        match stmt {
            Stmt::Let {
                name, ty, value, ..
            } => {
                let ann_ty = ty.as_ref().map(|t| self.prog.resolve_type(t));
                let (op, val_ty) = self.lower_expr(value, ann_ty.as_ref())?;
                if self.terminated {
                    return Ok(());
                }
                let final_ty = ann_ty.unwrap_or(val_ty);
                let id = self.alloc_local(Some(name.clone()), final_ty.clone());
                if let Operand::Copy(src) = &op {
                    if is_refcounted(&final_ty) {
                        self.push_stmt(MirStmt::Retain(*src));
                    }
                }
                self.push_stmt(MirStmt::Assign(id, Rvalue::Use(op)));
                self.define_var(name.clone(), id, final_ty, true);
            }
            Stmt::LetStruct {
                struct_name,
                fields,
                value,
                ..
            } => {
                let (val_op, _) = self.lower_expr(value, None)?;
                if self.terminated {
                    return Ok(());
                }
                let sfields = self
                    .prog
                    .structs
                    .borrow()
                    .get(struct_name)
                    .cloned()
                    .unwrap_or_default();
                for fname in fields {
                    let fty = sfields
                        .iter()
                        .find(|(n, _)| n == fname)
                        .map(|(_, t)| t.clone())
                        .unwrap_or(Type::Unknown);
                    let id = self.assign_to_new_local(
                        Rvalue::Field {
                            base: val_op.clone(),
                            struct_name: struct_name.clone(),
                            field: fname.clone(),
                        },
                        fty.clone(),
                    );
                    self.define_var(fname.clone(), id, fty, false);
                }
            }
            Stmt::Assign { name, value, .. } => {
                let (id, ty) = self
                    .lookup_var(name)
                    .ok_or_else(|| format!("unknown variable `{name}`"))?;
                let (op, _) = self.lower_expr(value, Some(&ty))?;
                if self.terminated {
                    return Ok(());
                }
                if is_refcounted(&ty) {
                    if let Operand::Copy(src) = &op {
                        self.push_stmt(MirStmt::Retain(*src));
                    }
                    self.push_stmt(MirStmt::Release(id));
                }
                self.push_stmt(MirStmt::Assign(id, Rvalue::Use(op)));
            }
            Stmt::Return { value, .. } => {
                if let Some(expr) = value {
                    let ret_ty = self.ret_ty.clone();
                    let (op, _) = self.lower_expr(expr, Some(&ret_ty))?;
                    if self.terminated {
                        return Ok(());
                    }
                    if let Operand::Copy(id) = &op {
                        if is_refcounted(&ret_ty) {
                            self.push_stmt(MirStmt::Retain(*id));
                        }
                    }
                    self.emit_all_defers()?;
                    self.emit_release_all_scopes(None);
                    self.terminate(Terminator::Return(Some(op)));
                } else {
                    self.emit_all_defers()?;
                    self.emit_release_all_scopes(None);
                    self.terminate(Terminator::Return(None));
                }
            }
            Stmt::Defer(expr) => {
                if let Some(top) = self.defer_scopes.last_mut() {
                    top.push(expr.clone());
                }
            }
            Stmt::Break(_) => {
                let (_, exit_bb) = *self
                    .loop_stack
                    .last()
                    .ok_or_else(|| "`break` outside of loop".to_string())?;
                self.terminate(Terminator::Goto(exit_bb));
            }
            Stmt::Continue(_) => {
                let (cont_bb, _) = *self
                    .loop_stack
                    .last()
                    .ok_or_else(|| "`continue` outside of loop".to_string())?;
                self.terminate(Terminator::Goto(cont_bb));
            }
            Stmt::While { cond, body, .. } => {
                let head_bb = self.new_block();
                let body_bb = self.new_block();
                let exit_bb = self.new_block();
                self.terminate(Terminator::Goto(head_bb));

                self.switch_to(head_bb);
                let (c_op, _) = self.lower_expr(cond, Some(&Type::Bool))?;
                self.terminate(Terminator::Branch {
                    cond: c_op,
                    then_bb: body_bb,
                    else_bb: exit_bb,
                });

                self.switch_to(body_bb);
                self.loop_stack.push((head_bb, exit_bb));
                let _ = self.lower_block(body, None)?;
                self.loop_stack.pop();
                if !self.terminated {
                    self.terminate(Terminator::Goto(head_bb));
                }

                self.switch_to(exit_bb);
            }
            Stmt::Loop { body, .. } => {
                let head_bb = self.new_block();
                let exit_bb = self.new_block();
                self.terminate(Terminator::Goto(head_bb));

                self.switch_to(head_bb);
                self.loop_stack.push((head_bb, exit_bb));
                let _ = self.lower_block(body, None)?;
                self.loop_stack.pop();
                if !self.terminated {
                    self.terminate(Terminator::Goto(head_bb));
                }

                self.switch_to(exit_bb);
            }
            Stmt::For {
                var, iter, body, ..
            } => {
                let head_bb = self.new_block();
                let body_bb = self.new_block();
                let step_bb = self.new_block();
                let exit_bb = self.new_block();

                match iter {
                    ForIter::Range { start, end } => {
                        let (s_op, _) = self.lower_expr(start, Some(&Type::Int))?;
                        let (e_op, _) = self.lower_expr(end, Some(&Type::Int))?;
                        let idx_id = self.alloc_local(Some(var.clone()), Type::Int);
                        let end_id = self.alloc_local(None, Type::Int);
                        self.push_stmt(MirStmt::Assign(idx_id, Rvalue::Use(s_op)));
                        self.push_stmt(MirStmt::Assign(end_id, Rvalue::Use(e_op)));
                        self.terminate(Terminator::Goto(head_bb));

                        self.switch_to(head_bb);
                        let cond_id = self.assign_to_new_local(
                            Rvalue::Binary {
                                op: BinaryOp::Lt,
                                left: Operand::Copy(idx_id),
                                right: Operand::Copy(end_id),
                                ty: Type::Bool,
                            },
                            Type::Bool,
                        );
                        self.terminate(Terminator::Branch {
                            cond: Operand::Copy(cond_id),
                            then_bb: body_bb,
                            else_bb: exit_bb,
                        });

                        self.switch_to(body_bb);
                        self.push_scope();
                        self.define_var(var.clone(), idx_id, Type::Int, false);
                        self.loop_stack.push((step_bb, exit_bb));
                        let _ = self.lower_block(body, None)?;
                        self.loop_stack.pop();
                        if !self.terminated {
                            self.pop_scope()?;
                            self.terminate(Terminator::Goto(step_bb));
                        } else {
                            self.defer_scopes.pop();
                            self.rc_scopes.pop();
                            self.scopes.pop();
                        }

                        self.switch_to(step_bb);
                        let next_id = self.assign_to_new_local(
                            Rvalue::Binary {
                                op: BinaryOp::Add,
                                left: Operand::Copy(idx_id),
                                right: Operand::Int(1),
                                ty: Type::Int,
                            },
                            Type::Int,
                        );
                        self.push_stmt(MirStmt::Assign(
                            idx_id,
                            Rvalue::Use(Operand::Copy(next_id)),
                        ));
                        self.terminate(Terminator::Goto(head_bb));

                        self.switch_to(exit_bb);
                    }
                    ForIter::Expr(expr) => {
                        let (l_op, l_ty) = self.lower_expr(expr, None)?;
                        let elem_ty = match l_ty {
                            Type::List(inner) => *inner,
                            _ => Type::Int,
                        };
                        let len_id =
                            self.assign_to_new_local(Rvalue::ListLen(l_op.clone()), Type::Int);
                        let idx_id = self.alloc_local(None, Type::Int);
                        self.push_stmt(MirStmt::Assign(idx_id, Rvalue::Use(Operand::Int(0))));
                        self.terminate(Terminator::Goto(head_bb));

                        self.switch_to(head_bb);
                        let cond_id = self.assign_to_new_local(
                            Rvalue::Binary {
                                op: BinaryOp::Lt,
                                left: Operand::Copy(idx_id),
                                right: Operand::Copy(len_id),
                                ty: Type::Bool,
                            },
                            Type::Bool,
                        );
                        self.terminate(Terminator::Branch {
                            cond: Operand::Copy(cond_id),
                            then_bb: body_bb,
                            else_bb: exit_bb,
                        });

                        self.switch_to(body_bb);
                        self.push_scope();
                        let item_id = self.assign_to_new_local(
                            Rvalue::ListIndex {
                                base: l_op,
                                index: Operand::Copy(idx_id),
                            },
                            elem_ty.clone(),
                        );
                        self.define_var(var.clone(), item_id, elem_ty, false);
                        self.loop_stack.push((step_bb, exit_bb));
                        let _ = self.lower_block(body, None)?;
                        self.loop_stack.pop();
                        if !self.terminated {
                            self.pop_scope()?;
                            self.terminate(Terminator::Goto(step_bb));
                        } else {
                            self.defer_scopes.pop();
                            self.rc_scopes.pop();
                            self.scopes.pop();
                        }

                        self.switch_to(step_bb);
                        let next_id = self.assign_to_new_local(
                            Rvalue::Binary {
                                op: BinaryOp::Add,
                                left: Operand::Copy(idx_id),
                                right: Operand::Int(1),
                                ty: Type::Int,
                            },
                            Type::Int,
                        );
                        self.push_stmt(MirStmt::Assign(
                            idx_id,
                            Rvalue::Use(Operand::Copy(next_id)),
                        ));
                        self.terminate(Terminator::Goto(head_bb));

                        self.switch_to(exit_bb);
                    }
                }
            }
            Stmt::Expr(e) => {
                let _ = self.lower_expr(e, None)?;
            }
        }
        Ok(())
    }

    fn lower_expr(
        &mut self,
        expr: &Expr,
        expected: Option<&Type>,
    ) -> Result<(Operand, Type), String> {
        match expr {
            Expr::Int(n, _) => Ok((Operand::Int(*n), Type::Int)),
            Expr::Float(x, _) => Ok((Operand::Float(*x), Type::Float)),
            Expr::Bool(b, _) => Ok((Operand::Bool(*b), Type::Bool)),
            Expr::Ident(name, _) => {
                if let Some((id, ty)) = self.lookup_var(name) {
                    return Ok((Operand::Copy(id), ty));
                }
                if name == "None" {
                    let opt_ty = expected
                        .cloned()
                        .unwrap_or_else(|| Type::Option(Box::new(Type::Int)));
                    let id = self
                        .assign_to_new_local(Rvalue::OptionNone(opt_ty.clone()), opt_ty.clone());
                    return Ok((Operand::Copy(id), opt_ty));
                }
                if let Some((param_tys, ret_ty)) = self.prog.fn_sigs.get(name).cloned() {
                    return self.wrap_fn_as_closure(name, &param_tys, &ret_ty);
                }
                Err(format!("unknown identifier `{name}` in MIR lowering"))
            }
            Expr::String(parts, _) => {
                if parts.len() == 1 {
                    if let ExprStringPart::Text(t) = &parts[0] {
                        return Ok((Operand::Str(t.clone()), Type::String));
                    }
                }
                let mut mir_parts = Vec::with_capacity(parts.len());
                for part in parts {
                    match part {
                        ExprStringPart::Text(t) => mir_parts.push(MirStrPart::Text(t.clone())),
                        ExprStringPart::Expr(e) => {
                            let (op, ty) = self.lower_expr(e, None)?;
                            mir_parts.push(MirStrPart::Val(op, ty));
                        }
                    }
                }
                let id = self.assign_to_new_local(Rvalue::StringInterp(mir_parts), Type::String);
                Ok((Operand::Copy(id), Type::String))
            }
            Expr::List(items, _) => {
                let mut elem_ty = match expected {
                    Some(Type::List(inner)) => (**inner).clone(),
                    _ => Type::Unknown,
                };
                let mut ops = Vec::with_capacity(items.len());
                for item in items {
                    let hint = if elem_ty == Type::Unknown {
                        None
                    } else {
                        Some(&elem_ty)
                    };
                    let (op, ty) = self.lower_expr(item, hint)?;
                    if elem_ty == Type::Unknown {
                        elem_ty = ty;
                    }
                    ops.push(op);
                }
                if elem_ty == Type::Unknown {
                    elem_ty = Type::Int;
                }
                let list_ty = Type::List(Box::new(elem_ty.clone()));
                let id = self.assign_to_new_local(
                    Rvalue::ListNew {
                        elem_ty,
                        items: ops,
                    },
                    list_ty.clone(),
                );
                Ok((Operand::Copy(id), list_ty))
            }
            Expr::StructLit { name, fields, .. } => {
                if let Some((tparams, gfields)) = self.prog.generic_structs.get(name) {
                    let mut subst = HashMap::new();
                    let mut fops = Vec::with_capacity(fields.len());
                    for (fname, fexpr) in fields {
                        let (op, fty) = self.lower_expr(fexpr, None)?;
                        if let Some((_, pty)) = gfields.iter().find(|(n, _)| n == fname) {
                            infer_subst_mir(pty, &fty, &mut subst);
                        }
                        fops.push((fname.clone(), op));
                    }
                    let args: Vec<Type> = tparams
                        .iter()
                        .map(|tp| subst.get(tp).cloned().unwrap_or(Type::Int))
                        .collect();
                    let mangled = self.prog.instantiate_struct(name, &args);
                    let ty = Type::Struct(mangled.clone());
                    let id = self.assign_to_new_local(
                        Rvalue::StructLit {
                            name: mangled,
                            fields: fops,
                        },
                        ty.clone(),
                    );
                    return Ok((Operand::Copy(id), ty));
                }
                let sfields = self
                    .prog
                    .structs
                    .borrow()
                    .get(name)
                    .cloned()
                    .unwrap_or_default();
                let mut fops = Vec::with_capacity(fields.len());
                for (fname, fexpr) in fields {
                    let fty = sfields
                        .iter()
                        .find(|(n, _)| n == fname)
                        .map(|(_, t)| t.clone());
                    let (op, _) = self.lower_expr(fexpr, fty.as_ref())?;
                    fops.push((fname.clone(), op));
                }
                let ty = Type::Struct(name.clone());
                let id = self.assign_to_new_local(
                    Rvalue::StructLit {
                        name: name.clone(),
                        fields: fops,
                    },
                    ty.clone(),
                );
                Ok((Operand::Copy(id), ty))
            }
            Expr::Field { base, name, .. } => {
                if let Expr::Ident(enum_name, _) = base.as_ref() {
                    if enum_name == "Map" && name == "new" {
                        let (key_ty, val_ty) = match expected {
                            Some(Type::Map(k, v)) => ((**k).clone(), (**v).clone()),
                            _ => (Type::Unknown, Type::Unknown),
                        };
                        let ty = Type::Map(Box::new(key_ty.clone()), Box::new(val_ty.clone()));
                        let id =
                            self.assign_to_new_local(Rvalue::MapNew { key_ty, val_ty }, ty.clone());
                        return Ok((Operand::Copy(id), ty));
                    }
                    if enum_name == "Set" && name == "new" {
                        let elem_ty = match expected {
                            Some(Type::Set(inner)) => (**inner).clone(),
                            _ => Type::Unknown,
                        };
                        let ty = Type::Set(Box::new(elem_ty.clone()));
                        let id = self.assign_to_new_local(Rvalue::SetNew(elem_ty), ty.clone());
                        return Ok((Operand::Copy(id), ty));
                    }
                    if enum_name == "Channel" && name == "new" {
                        let elem_ty = match expected {
                            Some(Type::Channel(inner)) => (**inner).clone(),
                            _ => Type::Unknown,
                        };
                        let ty = Type::Channel(Box::new(elem_ty.clone()));
                        let id = self.assign_to_new_local(Rvalue::ChannelNew(elem_ty), ty.clone());
                        return Ok((Operand::Copy(id), ty));
                    }
                    if self.prog.generic_enums.contains_key(enum_name) {
                        let mangled = match expected {
                            Some(Type::Enum(m)) => m.clone(),
                            _ => enum_name.clone(),
                        };
                        let ty = Type::Enum(mangled.clone());
                        let id = self.assign_to_new_local(
                            Rvalue::EnumVariant {
                                enum_name: mangled,
                                variant: name.clone(),
                                payload: Vec::new(),
                            },
                            ty.clone(),
                        );
                        return Ok((Operand::Copy(id), ty));
                    }
                    if self.prog.enums.borrow().contains_key(enum_name) {
                        let ty = Type::Enum(enum_name.clone());
                        let id = self.assign_to_new_local(
                            Rvalue::EnumVariant {
                                enum_name: enum_name.clone(),
                                variant: name.clone(),
                                payload: Vec::new(),
                            },
                            ty.clone(),
                        );
                        return Ok((Operand::Copy(id), ty));
                    }
                }
                let (b_op, b_ty) = self.lower_expr(base, None)?;
                let Type::Struct(sname) = b_ty else {
                    return Err("field access on non-struct".to_string());
                };
                let fty = self
                    .prog
                    .structs
                    .borrow()
                    .get(&sname)
                    .and_then(|fs| fs.iter().find(|(n, _)| n == name))
                    .map(|(_, t)| t.clone())
                    .unwrap_or(Type::Unknown);
                let id = self.assign_to_new_local(
                    Rvalue::Field {
                        base: b_op,
                        struct_name: sname,
                        field: name.clone(),
                    },
                    fty.clone(),
                );
                Ok((Operand::Copy(id), fty))
            }
            Expr::Index { base, index, .. } => {
                let (b_op, b_ty) = self.lower_expr(base, None)?;
                let (i_op, _) = self.lower_expr(index, Some(&Type::Int))?;
                let elem_ty = match b_ty {
                    Type::List(inner) => *inner,
                    _ => Type::Int,
                };
                let id = self.assign_to_new_local(
                    Rvalue::ListIndex {
                        base: b_op,
                        index: i_op,
                    },
                    elem_ty.clone(),
                );
                Ok((Operand::Copy(id), elem_ty))
            }
            Expr::Try { expr, .. } => {
                let ret_ty = self.ret_ty.clone();
                let (val_op, val_ty) = self.lower_expr(expr, Some(&ret_ty))?;
                let ok_ty = match &val_ty {
                    Type::Result(ok, _) => (**ok).clone(),
                    _ => Type::Unknown,
                };
                let tag_id = self.assign_to_new_local(Rvalue::EnumTag(val_op.clone()), Type::Int);
                let is_ok = self.assign_to_new_local(
                    Rvalue::Binary {
                        op: BinaryOp::Eq,
                        left: Operand::Copy(tag_id),
                        right: Operand::Int(0),
                        ty: Type::Bool,
                    },
                    Type::Bool,
                );
                let ok_bb = self.new_block();
                let err_bb = self.new_block();
                self.terminate(Terminator::Branch {
                    cond: Operand::Copy(is_ok),
                    then_bb: ok_bb,
                    else_bb: err_bb,
                });

                self.switch_to(err_bb);
                let err_ty = match &ret_ty {
                    Type::Result(_, e) => (**e).clone(),
                    _ => Type::String,
                };
                let err_val =
                    self.assign_to_new_local(Rvalue::ResultErrVal(val_op.clone()), err_ty.clone());
                if is_refcounted(&err_ty) {
                    self.push_stmt(MirStmt::Retain(err_val));
                }
                let wrapped = self.assign_to_new_local(
                    Rvalue::ResultErr {
                        val: Operand::Copy(err_val),
                        res_ty: ret_ty,
                    },
                    self.ret_ty.clone(),
                );
                self.emit_release_all_scopes(Some(wrapped));
                self.terminate(Terminator::Return(Some(Operand::Copy(wrapped))));

                self.switch_to(ok_bb);
                let ok_val = self.assign_to_new_local(Rvalue::ResultOkVal(val_op), ok_ty.clone());
                Ok((Operand::Copy(ok_val), ok_ty))
            }
            Expr::Unary { op, expr, .. } => {
                let (opnd, ty) = self.lower_expr(expr, expected)?;
                let res_ty = match op {
                    UnaryOp::Neg => ty,
                    UnaryOp::Not => Type::Bool,
                };
                let id = self
                    .assign_to_new_local(Rvalue::Unary(*op, opnd, res_ty.clone()), res_ty.clone());
                Ok((Operand::Copy(id), res_ty))
            }
            Expr::Binary {
                op, left, right, ..
            } => {
                if *op == BinaryOp::And || *op == BinaryOp::Or {
                    let res_id = self.alloc_local(None, Type::Bool);
                    let (l_op, _) = self.lower_expr(left, Some(&Type::Bool))?;
                    self.push_stmt(MirStmt::Assign(res_id, Rvalue::Use(l_op)));
                    let rhs_bb = self.new_block();
                    let merge_bb = self.new_block();
                    if *op == BinaryOp::And {
                        self.terminate(Terminator::Branch {
                            cond: Operand::Copy(res_id),
                            then_bb: rhs_bb,
                            else_bb: merge_bb,
                        });
                    } else {
                        self.terminate(Terminator::Branch {
                            cond: Operand::Copy(res_id),
                            then_bb: merge_bb,
                            else_bb: rhs_bb,
                        });
                    }
                    self.switch_to(rhs_bb);
                    let (r_op, _) = self.lower_expr(right, Some(&Type::Bool))?;
                    if !self.terminated {
                        self.push_stmt(MirStmt::Assign(res_id, Rvalue::Use(r_op)));
                        self.terminate(Terminator::Goto(merge_bb));
                    }
                    self.switch_to(merge_bb);
                    return Ok((Operand::Copy(res_id), Type::Bool));
                }

                let (l_op, l_ty) = self.lower_expr(left, None)?;
                let (r_op, _) = self.lower_expr(right, Some(&l_ty))?;
                let res_ty = match op {
                    BinaryOp::Add
                    | BinaryOp::Sub
                    | BinaryOp::Mul
                    | BinaryOp::Div
                    | BinaryOp::Rem => l_ty,
                    _ => Type::Bool,
                };
                let id = self.assign_to_new_local(
                    Rvalue::Binary {
                        op: *op,
                        left: l_op,
                        right: r_op,
                        ty: res_ty.clone(),
                    },
                    res_ty.clone(),
                );
                Ok((Operand::Copy(id), res_ty))
            }
            Expr::Call {
                callee,
                args,
                arg_names,
                ..
            } => self.lower_call(callee, args, arg_names, expected),
            Expr::Block(b) => {
                let (op, ty) = self.lower_block(b, expected)?;
                Ok((op.unwrap_or(Operand::Unit), ty))
            }
            Expr::If {
                cond,
                then_branch,
                else_branch,
                ..
            } => {
                let (c_op, _) = self.lower_expr(cond, Some(&Type::Bool))?;
                let then_bb = self.new_block();
                let else_bb = self.new_block();
                let merge_bb = self.new_block();
                self.terminate(Terminator::Branch {
                    cond: c_op,
                    then_bb,
                    else_bb,
                });

                self.switch_to(then_bb);
                let (t_op, t_ty) = self.lower_block(then_branch, expected)?;
                let then_end_bb = self.current_bb;
                let then_term = self.terminated;

                let res_ty = expected.cloned().unwrap_or(t_ty);
                let res_id = if res_ty == Type::Unit {
                    None
                } else {
                    Some(self.alloc_local(None, res_ty.clone()))
                };
                if !then_term {
                    if let (Some(rid), Some(top)) = (res_id, t_op) {
                        self.push_stmt(MirStmt::Assign(rid, Rvalue::Use(top)));
                    }
                    self.terminate(Terminator::Goto(merge_bb));
                }

                self.switch_to(else_bb);
                if let Some(eb) = else_branch {
                    let (e_op, _) = self.lower_expr(eb, Some(&res_ty))?;
                    if !self.terminated {
                        if let Some(rid) = res_id {
                            self.push_stmt(MirStmt::Assign(rid, Rvalue::Use(e_op)));
                        }
                        self.terminate(Terminator::Goto(merge_bb));
                    }
                } else {
                    self.terminate(Terminator::Goto(merge_bb));
                }

                self.switch_to(merge_bb);
                let _ = then_end_bb;
                Ok((res_id.map(Operand::Copy).unwrap_or(Operand::Unit), res_ty))
            }
            Expr::Match {
                scrutinee, arms, ..
            } => self.lower_match(scrutinee, arms, expected),
            Expr::Lambda { params, body, .. } => self.lower_lambda(params, body),
        }
    }

    fn lower_lambda(&mut self, params: &[Param], body: &Expr) -> Result<(Operand, Type), String> {
        let mut bound: HashSet<String> = params.iter().map(|p| p.name.clone()).collect();
        let mut free_names = Vec::new();
        let mut seen = HashSet::new();
        collect_free_vars_expr(body, &mut bound, &mut seen, &mut free_names);

        let mut captures: Vec<(String, LocalId, Type)> = Vec::new();
        for fname in free_names {
            if let Some((id, ty)) = self.lookup_var(&fname) {
                captures.push((fname, id, ty));
            }
        }

        let cid = {
            let mut c = self.prog.next_closure_id.borrow_mut();
            let id = *c;
            *c += 1;
            id
        };
        let cname = format!("__closure_{cid}");

        let mut cl = FnLowerer::new(self.prog, Type::Unknown);
        let mut cl_params = Vec::with_capacity(captures.len() + params.len());
        for (cap_name, _, cap_ty) in &captures {
            let pid = cl.alloc_local(Some(cap_name.clone()), cap_ty.clone());
            cl.define_var(cap_name.clone(), pid, cap_ty.clone(), false);
            cl_params.push((pid, cap_ty.clone()));
        }
        let mut user_param_tys = Vec::with_capacity(params.len());
        for p in params {
            let pty = self.prog.resolve_type(&p.ty);
            let pid = cl.alloc_local(Some(p.name.clone()), pty.clone());
            cl.define_var(p.name.clone(), pid, pty.clone(), false);
            cl_params.push((pid, pty.clone()));
            user_param_tys.push(pty);
        }

        let (ret_op, ret_ty) = cl.lower_expr(body, None)?;
        cl.ret_ty = ret_ty.clone();
        if !cl.terminated {
            if ret_ty == Type::Unit {
                cl.emit_release_all_scopes(None);
                cl.terminate(Terminator::Return(None));
            } else {
                if let Operand::Copy(id) = &ret_op {
                    if is_refcounted(&ret_ty) {
                        cl.push_stmt(MirStmt::Retain(*id));
                    }
                }
                cl.emit_release_all_scopes(None);
                cl.terminate(Terminator::Return(Some(ret_op)));
            }
        }

        self.prog.extra_fns.borrow_mut().push(MirFn {
            name: cname.clone(),
            params: cl_params,
            capture_count: captures.len(),
            ret: ret_ty.clone(),
            locals: cl.locals,
            blocks: cl.blocks,
        });

        let fn_ty = Type::Fn(user_param_tys, Box::new(ret_ty));
        let cap_ops: Vec<(Operand, Type)> = captures
            .into_iter()
            .map(|(_, id, ty)| (Operand::Copy(id), ty))
            .collect();
        let id = self.assign_to_new_local(
            Rvalue::MakeClosure {
                func: cname,
                captures: cap_ops,
            },
            fn_ty.clone(),
        );
        Ok((Operand::Copy(id), fn_ty))
    }

    fn wrap_fn_as_closure(
        &mut self,
        fn_name: &str,
        param_tys: &[Type],
        ret_ty: &Type,
    ) -> Result<(Operand, Type), String> {
        let cid = {
            let mut c = self.prog.next_closure_id.borrow_mut();
            let id = *c;
            *c += 1;
            id
        };
        let cname = format!("__closure_{cid}");
        let mut cl = FnLowerer::new(self.prog, ret_ty.clone());
        let mut cl_params = Vec::with_capacity(param_tys.len());
        let mut arg_ops = Vec::with_capacity(param_tys.len());
        for (i, pty) in param_tys.iter().enumerate() {
            let pid = cl.alloc_local(Some(format!("_p{i}")), pty.clone());
            cl_params.push((pid, pty.clone()));
            arg_ops.push(Operand::Copy(pid));
        }
        if *ret_ty == Type::Unit {
            cl.push_stmt(MirStmt::Call {
                dst: None,
                callee: fn_name.to_string(),
                args: arg_ops,
            });
            cl.terminate(Terminator::Return(None));
        } else {
            let res_id = cl.alloc_local(None, ret_ty.clone());
            cl.push_stmt(MirStmt::Call {
                dst: Some(res_id),
                callee: fn_name.to_string(),
                args: arg_ops,
            });
            cl.terminate(Terminator::Return(Some(Operand::Copy(res_id))));
        }
        self.prog.extra_fns.borrow_mut().push(MirFn {
            name: cname.clone(),
            params: cl_params,
            capture_count: 0,
            ret: ret_ty.clone(),
            locals: cl.locals,
            blocks: cl.blocks,
        });
        let fn_ty = Type::Fn(param_tys.to_vec(), Box::new(ret_ty.clone()));
        let id = self.assign_to_new_local(
            Rvalue::MakeClosure {
                func: cname,
                captures: Vec::new(),
            },
            fn_ty.clone(),
        );
        Ok((Operand::Copy(id), fn_ty))
    }

    fn lower_call(
        &mut self,
        callee: &Expr,
        args: &[Expr],
        arg_names: &[Option<String>],
        expected: Option<&Type>,
    ) -> Result<(Operand, Type), String> {
        match callee {
            Expr::Ident(name, _) => match name.as_str() {
                "print" => {
                    let (op, ty) = self.lower_expr(&args[0], None)?;
                    self.push_stmt(MirStmt::Print(op, ty));
                    Ok((Operand::Unit, Type::Unit))
                }
                "panic" => {
                    let (op, _) = self.lower_expr(&args[0], Some(&Type::String))?;
                    self.push_stmt(MirStmt::Panic(op));
                    self.terminate(Terminator::Unreachable);
                    Ok((Operand::Unit, Type::Unknown))
                }
                "assert" => {
                    let (cond_op, _) = self.lower_expr(&args[0], Some(&Type::Bool))?;
                    let msg_op = if let Some(m) = args.get(1) {
                        self.lower_expr(m, Some(&Type::String))?.0
                    } else {
                        Operand::Str("assertion failed".to_string())
                    };
                    let ok_bb = self.new_block();
                    let fail_bb = self.new_block();
                    self.terminate(Terminator::Branch {
                        cond: cond_op,
                        then_bb: ok_bb,
                        else_bb: fail_bb,
                    });
                    self.switch_to(fail_bb);
                    self.push_stmt(MirStmt::Panic(msg_op));
                    self.terminate(Terminator::Unreachable);
                    self.switch_to(ok_bb);
                    Ok((Operand::Unit, Type::Unit))
                }
                "Some" => {
                    let inner_hint = match expected {
                        Some(Type::Option(inner)) => Some((**inner).clone()),
                        _ => None,
                    };
                    let (op, ty) = self.lower_expr(&args[0], inner_hint.as_ref())?;
                    let opt_ty = Type::Option(Box::new(ty));
                    let id = self.assign_to_new_local(
                        Rvalue::OptionSome(op, opt_ty.clone()),
                        opt_ty.clone(),
                    );
                    Ok((Operand::Copy(id), opt_ty))
                }
                "Ok" => {
                    let (ok_hint, err_hint) = match expected {
                        Some(Type::Result(ok, err)) => (Some((**ok).clone()), (**err).clone()),
                        _ => (None, Type::String),
                    };
                    let (op, ok_ty) = self.lower_expr(&args[0], ok_hint.as_ref())?;
                    if let Operand::Copy(src) = &op {
                        if is_refcounted(&ok_ty) {
                            self.push_stmt(MirStmt::Retain(*src));
                        }
                    }
                    let res_ty = Type::Result(Box::new(ok_ty), Box::new(err_hint));
                    let id = self.assign_to_new_local(
                        Rvalue::ResultOk {
                            val: op,
                            res_ty: res_ty.clone(),
                        },
                        res_ty.clone(),
                    );
                    Ok((Operand::Copy(id), res_ty))
                }
                "Err" => {
                    let (ok_hint, err_hint) = match expected {
                        Some(Type::Result(ok, err)) => ((**ok).clone(), Some((**err).clone())),
                        _ => (Type::Int, None),
                    };
                    let (op, err_ty) = self.lower_expr(&args[0], err_hint.as_ref())?;
                    if let Operand::Copy(src) = &op {
                        if is_refcounted(&err_ty) {
                            self.push_stmt(MirStmt::Retain(*src));
                        }
                    }
                    let res_ty = Type::Result(Box::new(ok_hint), Box::new(err_ty));
                    let id = self.assign_to_new_local(
                        Rvalue::ResultErr {
                            val: op,
                            res_ty: res_ty.clone(),
                        },
                        res_ty.clone(),
                    );
                    Ok((Operand::Copy(id), res_ty))
                }
                "args" => {
                    let ty = Type::List(Box::new(Type::String));
                    let id = self.alloc_local(None, ty.clone());
                    self.push_stmt(MirStmt::Call {
                        dst: Some(id),
                        callee: "args".to_string(),
                        args: Vec::new(),
                    });
                    if let Some(rc_top) = self.rc_scopes.last_mut() {
                        rc_top.push(id);
                    }
                    Ok((Operand::Copy(id), ty))
                }
                "read_stdin" | "read_file" => {
                    let mut arg_ops = Vec::with_capacity(args.len());
                    for arg in args {
                        let (op, _) = self.lower_expr(arg, Some(&Type::String))?;
                        arg_ops.push(op);
                    }
                    let ty = Type::Result(Box::new(Type::String), Box::new(Type::String));
                    let id = self.alloc_local(None, ty.clone());
                    self.push_stmt(MirStmt::Call {
                        dst: Some(id),
                        callee: name.clone(),
                        args: arg_ops,
                    });
                    Ok((Operand::Copy(id), ty))
                }
                "write_file" => {
                    let mut arg_ops = Vec::with_capacity(args.len());
                    for arg in args {
                        let (op, _) = self.lower_expr(arg, Some(&Type::String))?;
                        arg_ops.push(op);
                    }
                    let ty = Type::Result(Box::new(Type::Unit), Box::new(Type::String));
                    let id = self.alloc_local(None, ty.clone());
                    self.push_stmt(MirStmt::Call {
                        dst: Some(id),
                        callee: name.clone(),
                        args: arg_ops,
                    });
                    Ok((Operand::Copy(id), ty))
                }
                "env_var" => {
                    let (op, _) = self.lower_expr(&args[0], Some(&Type::String))?;
                    let ty = Type::Option(Box::new(Type::String));
                    let id = self.alloc_local(None, ty.clone());
                    self.push_stmt(MirStmt::Call {
                        dst: Some(id),
                        callee: "env_var".to_string(),
                        args: vec![op],
                    });
                    Ok((Operand::Copy(id), ty))
                }
                "json_get" => {
                    let (j_op, _) = self.lower_expr(&args[0], Some(&Type::String))?;
                    let (k_op, _) = self.lower_expr(&args[1], Some(&Type::String))?;
                    let ty = Type::Result(Box::new(Type::String), Box::new(Type::String));
                    let id = self.alloc_local(None, ty.clone());
                    self.push_stmt(MirStmt::Call {
                        dst: Some(id),
                        callee: "json_get".to_string(),
                        args: vec![j_op, k_op],
                    });
                    Ok((Operand::Copy(id), ty))
                }
                "parse_int" => {
                    let (op, _) = self.lower_expr(&args[0], Some(&Type::String))?;
                    let ty = Type::Result(Box::new(Type::Int), Box::new(Type::String));
                    let id = self.alloc_local(None, ty.clone());
                    self.push_stmt(MirStmt::Call {
                        dst: Some(id),
                        callee: "parse_int".to_string(),
                        args: vec![op],
                    });
                    Ok((Operand::Copy(id), ty))
                }
                "file_exists" => {
                    let (p_op, _) = self.lower_expr(&args[0], Some(&Type::String))?;
                    let id = self.alloc_local(None, Type::Bool);
                    self.push_stmt(MirStmt::Call {
                        dst: Some(id),
                        callee: "file_exists".to_string(),
                        args: vec![p_op],
                    });
                    Ok((Operand::Copy(id), Type::Bool))
                }
                "list_dir" => {
                    let (p_op, _) = self.lower_expr(&args[0], Some(&Type::String))?;
                    let res_ty = Type::Result(
                        Box::new(Type::List(Box::new(Type::String))),
                        Box::new(Type::String),
                    );
                    let id = self.alloc_local(None, res_ty.clone());
                    self.push_stmt(MirStmt::Call {
                        dst: Some(id),
                        callee: "list_dir".to_string(),
                        args: vec![p_op],
                    });
                    Ok((Operand::Copy(id), res_ty))
                }
                "exec" => {
                    let (c_op, _) = self.lower_expr(&args[0], Some(&Type::String))?;
                    let res_ty = Type::Result(Box::new(Type::String), Box::new(Type::String));
                    let id = self.alloc_local(None, res_ty.clone());
                    self.push_stmt(MirStmt::Call {
                        dst: Some(id),
                        callee: "exec".to_string(),
                        args: vec![c_op],
                    });
                    Ok((Operand::Copy(id), res_ty))
                }
                "exit" => {
                    let (code_op, _) = self.lower_expr(&args[0], Some(&Type::Int))?;
                    self.push_stmt(MirStmt::Call {
                        dst: None,
                        callee: "exit".to_string(),
                        args: vec![code_op],
                    });
                    Ok((Operand::Unit, Type::Unit))
                }
                "now_ms" => {
                    let id = self.alloc_local(None, Type::Int);
                    self.push_stmt(MirStmt::Call {
                        dst: Some(id),
                        callee: "now_ms".to_string(),
                        args: Vec::new(),
                    });
                    Ok((Operand::Copy(id), Type::Int))
                }
                "sleep_ms" => {
                    let (ms_op, _) = self.lower_expr(&args[0], Some(&Type::Int))?;
                    self.push_stmt(MirStmt::Call {
                        dst: None,
                        callee: "sleep_ms".to_string(),
                        args: vec![ms_op],
                    });
                    Ok((Operand::Unit, Type::Unit))
                }
                "abs" => {
                    let (x_op, _) = self.lower_expr(&args[0], Some(&Type::Int))?;
                    let id = self.alloc_local(None, Type::Int);
                    self.push_stmt(MirStmt::Call {
                        dst: Some(id),
                        callee: "abs".to_string(),
                        args: vec![x_op],
                    });
                    Ok((Operand::Copy(id), Type::Int))
                }
                "min" => {
                    let (a_op, _) = self.lower_expr(&args[0], Some(&Type::Int))?;
                    let (b_op, _) = self.lower_expr(&args[1], Some(&Type::Int))?;
                    let id = self.alloc_local(None, Type::Int);
                    self.push_stmt(MirStmt::Call {
                        dst: Some(id),
                        callee: "min".to_string(),
                        args: vec![a_op, b_op],
                    });
                    Ok((Operand::Copy(id), Type::Int))
                }
                "max" => {
                    let (a_op, _) = self.lower_expr(&args[0], Some(&Type::Int))?;
                    let (b_op, _) = self.lower_expr(&args[1], Some(&Type::Int))?;
                    let id = self.alloc_local(None, Type::Int);
                    self.push_stmt(MirStmt::Call {
                        dst: Some(id),
                        callee: "max".to_string(),
                        args: vec![a_op, b_op],
                    });
                    Ok((Operand::Copy(id), Type::Int))
                }
                "parse_float" => {
                    let (s_op, _) = self.lower_expr(&args[0], Some(&Type::String))?;
                    let res_ty = Type::Result(Box::new(Type::Float), Box::new(Type::String));
                    let id = self.alloc_local(None, res_ty.clone());
                    self.push_stmt(MirStmt::Call {
                        dst: Some(id),
                        callee: "parse_float".to_string(),
                        args: vec![s_op],
                    });
                    Ok((Operand::Copy(id), res_ty))
                }
                "int_to_float" => {
                    let (n_op, _) = self.lower_expr(&args[0], Some(&Type::Int))?;
                    let id = self.alloc_local(None, Type::Float);
                    self.push_stmt(MirStmt::Call {
                        dst: Some(id),
                        callee: "int_to_float".to_string(),
                        args: vec![n_op],
                    });
                    Ok((Operand::Copy(id), Type::Float))
                }
                "float_to_int" => {
                    let (x_op, _) = self.lower_expr(&args[0], Some(&Type::Float))?;
                    let id = self.alloc_local(None, Type::Int);
                    self.push_stmt(MirStmt::Call {
                        dst: Some(id),
                        callee: "float_to_int".to_string(),
                        args: vec![x_op],
                    });
                    Ok((Operand::Copy(id), Type::Int))
                }
                "append_file" => {
                    let (p_op, _) = self.lower_expr(&args[0], Some(&Type::String))?;
                    let (c_op, _) = self.lower_expr(&args[1], Some(&Type::String))?;
                    let res_ty = Type::Result(Box::new(Type::Unit), Box::new(Type::String));
                    let id = self.alloc_local(None, res_ty.clone());
                    self.push_stmt(MirStmt::Call {
                        dst: Some(id),
                        callee: "append_file".to_string(),
                        args: vec![p_op, c_op],
                    });
                    Ok((Operand::Copy(id), res_ty))
                }
                "remove_file" => {
                    let (p_op, _) = self.lower_expr(&args[0], Some(&Type::String))?;
                    let res_ty = Type::Result(Box::new(Type::Unit), Box::new(Type::String));
                    let id = self.alloc_local(None, res_ty.clone());
                    self.push_stmt(MirStmt::Call {
                        dst: Some(id),
                        callee: "remove_file".to_string(),
                        args: vec![p_op],
                    });
                    Ok((Operand::Copy(id), res_ty))
                }
                "create_dir" => {
                    let (p_op, _) = self.lower_expr(&args[0], Some(&Type::String))?;
                    let res_ty = Type::Result(Box::new(Type::Unit), Box::new(Type::String));
                    let id = self.alloc_local(None, res_ty.clone());
                    self.push_stmt(MirStmt::Call {
                        dst: Some(id),
                        callee: "create_dir".to_string(),
                        args: vec![p_op],
                    });
                    Ok((Operand::Copy(id), res_ty))
                }
                "tcp_listen" => {
                    let (a_op, _) = self.lower_expr(&args[0], Some(&Type::String))?;
                    let res_ty = Type::Result(Box::new(Type::TcpListener), Box::new(Type::String));
                    let id = self.alloc_local(None, res_ty.clone());
                    self.push_stmt(MirStmt::Call {
                        dst: Some(id),
                        callee: "tcp_listen".to_string(),
                        args: vec![a_op],
                    });
                    Ok((Operand::Copy(id), res_ty))
                }
                "tcp_connect" => {
                    let (a_op, _) = self.lower_expr(&args[0], Some(&Type::String))?;
                    let res_ty = Type::Result(Box::new(Type::TcpStream), Box::new(Type::String));
                    let id = self.alloc_local(None, res_ty.clone());
                    self.push_stmt(MirStmt::Call {
                        dst: Some(id),
                        callee: "tcp_connect".to_string(),
                        args: vec![a_op],
                    });
                    Ok((Operand::Copy(id), res_ty))
                }
                "map_new" => {
                    let (key_ty, val_ty) = match expected {
                        Some(Type::Map(k, v)) => ((**k).clone(), (**v).clone()),
                        _ => (Type::Unknown, Type::Unknown),
                    };
                    let ty = Type::Map(Box::new(key_ty.clone()), Box::new(val_ty.clone()));
                    let id =
                        self.assign_to_new_local(Rvalue::MapNew { key_ty, val_ty }, ty.clone());
                    Ok((Operand::Copy(id), ty))
                }
                "set_new" => {
                    let elem_ty = match expected {
                        Some(Type::Set(inner)) => (**inner).clone(),
                        _ => Type::Unknown,
                    };
                    let ty = Type::Set(Box::new(elem_ty.clone()));
                    let id = self.assign_to_new_local(Rvalue::SetNew(elem_ty), ty.clone());
                    Ok((Operand::Copy(id), ty))
                }
                "channel_new" => {
                    let elem_ty = match expected {
                        Some(Type::Channel(inner)) => (**inner).clone(),
                        _ => Type::Unknown,
                    };
                    let ty = Type::Channel(Box::new(elem_ty.clone()));
                    let id = self.assign_to_new_local(Rvalue::ChannelNew(elem_ty), ty.clone());
                    Ok((Operand::Copy(id), ty))
                }
                "spawn" => {
                    let (fn_op, fn_ty) = self.lower_expr(&args[0], None)?;
                    let ret_ty = match fn_ty {
                        Type::Fn(_, r) => *r,
                        _ => Type::Unit,
                    };
                    let task_ty = Type::Task(Box::new(ret_ty.clone()));
                    let id = self.assign_to_new_local(
                        Rvalue::Spawn {
                            func: fn_op,
                            ret_ty,
                        },
                        task_ty.clone(),
                    );
                    Ok((Operand::Copy(id), task_ty))
                }
                _ => {
                    if let Some((callee_id, Type::Fn(param_tys, ret_ty))) = self.lookup_var(name) {
                        let mut typed_args = Vec::with_capacity(args.len());
                        for (i, arg) in args.iter().enumerate() {
                            let (op, aty) = self.lower_expr(arg, param_tys.get(i))?;
                            typed_args.push((op, param_tys.get(i).cloned().unwrap_or(aty)));
                        }
                        return self.emit_closure_call(
                            Operand::Copy(callee_id),
                            typed_args,
                            *ret_ty,
                        );
                    }
                    if let Some((fdef, raw_params, raw_ret)) =
                        self.prog.generic_fns.get(name).cloned()
                    {
                        let mut arg_ops = Vec::with_capacity(args.len());
                        let mut arg_tys = Vec::with_capacity(args.len());
                        for arg in args {
                            let (op, ty) = self.lower_expr(arg, None)?;
                            arg_ops.push(op);
                            arg_tys.push(ty);
                        }
                        let mut subst = HashMap::new();
                        for (pty, aty) in raw_params.iter().zip(arg_tys.iter()) {
                            self.infer_call_subst(pty, aty, &mut subst);
                        }
                        let type_args: Vec<Type> = fdef
                            .type_params
                            .iter()
                            .map(|tp| subst.get(tp).cloned().unwrap_or(Type::Int))
                            .collect();
                        let mangled = mangle_inst(name, &type_args);
                        let ret_ty = self.prog.subst_and_inst(&raw_ret, &subst);
                        self.prog.instantiate_fn(name, &mangled, &subst)?;
                        if ret_ty == Type::Unit {
                            self.push_stmt(MirStmt::Call {
                                dst: None,
                                callee: mangled,
                                args: arg_ops,
                            });
                            return Ok((Operand::Unit, Type::Unit));
                        } else {
                            let id = self.alloc_local(None, ret_ty.clone());
                            self.push_stmt(MirStmt::Call {
                                dst: Some(id),
                                callee: mangled,
                                args: arg_ops,
                            });
                            if is_refcounted(&ret_ty) {
                                if let Some(rc_top) = self.rc_scopes.last_mut() {
                                    rc_top.push(id);
                                }
                            }
                            return Ok((Operand::Copy(id), ret_ty));
                        }
                    }
                    let (param_tys, ret_ty) = self
                        .prog
                        .fn_sigs
                        .get(name)
                        .cloned()
                        .ok_or_else(|| format!("unknown function `{name}`"))?;
                    let param_meta = self.prog.fn_params.get(name).cloned().unwrap_or_default();
                    let mut arg_ops = Vec::with_capacity(param_tys.len());
                    if arg_names.iter().any(|n| n.is_some()) || args.len() < param_tys.len() {
                        let mut slots: Vec<Option<Expr>> = vec![None; param_tys.len()];
                        let mut pos = 0usize;
                        for (i, arg) in args.iter().enumerate() {
                            if let Some(Some(aname)) = arg_names.get(i) {
                                if let Some(idx) = param_meta.iter().position(|(pn, _)| pn == aname)
                                {
                                    slots[idx] = Some(arg.clone());
                                }
                            } else {
                                if pos < param_tys.len() {
                                    slots[pos] = Some(arg.clone());
                                }
                                pos += 1;
                            }
                        }
                        for (i, (_, def)) in param_meta.iter().enumerate() {
                            if slots[i].is_none() {
                                slots[i] = def.clone();
                            }
                        }
                        for (i, slot) in slots.into_iter().enumerate() {
                            let expr = slot.ok_or_else(|| {
                                format!("missing argument {} in call to `{name}`", i + 1)
                            })?;
                            let (op, _) = self.lower_expr(&expr, param_tys.get(i))?;
                            arg_ops.push(op);
                        }
                    } else {
                        for (i, arg) in args.iter().enumerate() {
                            let (op, _) = self.lower_expr(arg, param_tys.get(i))?;
                            arg_ops.push(op);
                        }
                    }
                    if ret_ty == Type::Unit {
                        self.push_stmt(MirStmt::Call {
                            dst: None,
                            callee: name.clone(),
                            args: arg_ops,
                        });
                        Ok((Operand::Unit, Type::Unit))
                    } else {
                        let id = self.alloc_local(None, ret_ty.clone());
                        self.push_stmt(MirStmt::Call {
                            dst: Some(id),
                            callee: name.clone(),
                            args: arg_ops,
                        });
                        if is_refcounted(&ret_ty) {
                            if let Some(rc_top) = self.rc_scopes.last_mut() {
                                rc_top.push(id);
                            }
                        }
                        Ok((Operand::Copy(id), ret_ty))
                    }
                }
            },
            Expr::Field { base, name, .. } => {
                if let Expr::Ident(enum_name, _) = base.as_ref() {
                    if enum_name == "Map" && name == "new" {
                        let (key_ty, val_ty) = match expected {
                            Some(Type::Map(k, v)) => ((**k).clone(), (**v).clone()),
                            _ => (Type::Unknown, Type::Unknown),
                        };
                        let ty = Type::Map(Box::new(key_ty.clone()), Box::new(val_ty.clone()));
                        let id =
                            self.assign_to_new_local(Rvalue::MapNew { key_ty, val_ty }, ty.clone());
                        return Ok((Operand::Copy(id), ty));
                    }
                    if enum_name == "Set" && name == "new" {
                        let elem_ty = match expected {
                            Some(Type::Set(inner)) => (**inner).clone(),
                            _ => Type::Unknown,
                        };
                        let ty = Type::Set(Box::new(elem_ty.clone()));
                        let id = self.assign_to_new_local(Rvalue::SetNew(elem_ty), ty.clone());
                        return Ok((Operand::Copy(id), ty));
                    }
                    if enum_name == "Channel" && name == "new" {
                        let elem_ty = match expected {
                            Some(Type::Channel(inner)) => (**inner).clone(),
                            _ => Type::Unknown,
                        };
                        let ty = Type::Channel(Box::new(elem_ty.clone()));
                        let id = self.assign_to_new_local(Rvalue::ChannelNew(elem_ty), ty.clone());
                        return Ok((Operand::Copy(id), ty));
                    }
                    if self.prog.generic_enums.contains_key(enum_name) {
                        let mangled = match expected {
                            Some(Type::Enum(m)) => m.clone(),
                            _ => enum_name.clone(),
                        };
                        let variants = self
                            .prog
                            .enums
                            .borrow()
                            .get(&mangled)
                            .cloned()
                            .unwrap_or_default();
                        let ps = variants
                            .iter()
                            .find(|(vn, _)| vn == name)
                            .map(|(_, ps)| ps.clone())
                            .unwrap_or_default();
                        let mut arg_ops = Vec::with_capacity(args.len());
                        for (i, arg) in args.iter().enumerate() {
                            let (op, _) = self.lower_expr(arg, ps.get(i))?;
                            arg_ops.push(op);
                        }
                        let ty = Type::Enum(mangled.clone());
                        let id = self.assign_to_new_local(
                            Rvalue::EnumVariant {
                                enum_name: mangled,
                                variant: name.clone(),
                                payload: arg_ops,
                            },
                            ty.clone(),
                        );
                        return Ok((Operand::Copy(id), ty));
                    }
                    if let Some(variants) = self.prog.enums.borrow().get(enum_name).cloned() {
                        let ps = variants
                            .iter()
                            .find(|(vn, _)| vn == name)
                            .map(|(_, ps)| ps.clone())
                            .unwrap_or_default();
                        let mut arg_ops = Vec::with_capacity(args.len());
                        for (i, arg) in args.iter().enumerate() {
                            let (op, _) = self.lower_expr(arg, ps.get(i))?;
                            arg_ops.push(op);
                        }
                        let ty = Type::Enum(enum_name.clone());
                        let id = self.assign_to_new_local(
                            Rvalue::EnumVariant {
                                enum_name: enum_name.clone(),
                                variant: name.clone(),
                                payload: arg_ops,
                            },
                            ty.clone(),
                        );
                        return Ok((Operand::Copy(id), ty));
                    }
                }
                let (b_op, b_ty) = self.lower_expr(base, None)?;
                match (b_ty, name.as_str()) {
                    (Type::Task(inner), "join") => {
                        let ret_ty = *inner;
                        let id = self.assign_to_new_local(
                            Rvalue::TaskJoin {
                                task: b_op,
                                ret_ty: ret_ty.clone(),
                            },
                            ret_ty.clone(),
                        );
                        Ok((Operand::Copy(id), ret_ty))
                    }
                    (Type::Channel(inner), "send") => {
                        let hint = if *inner == Type::Unknown {
                            None
                        } else {
                            Some((*inner).clone())
                        };
                        let (val_op, val_ty) = self.lower_expr(&args[0], hint.as_ref())?;
                        let elem_ty = if *inner == Type::Unknown {
                            if let Operand::Copy(ch_id) = &b_op {
                                self.update_channel_elem_ty(*ch_id, val_ty.clone());
                            }
                            val_ty
                        } else {
                            *inner
                        };
                        self.push_stmt(MirStmt::ChannelSend {
                            ch: b_op,
                            val: val_op,
                            elem_ty,
                        });
                        Ok((Operand::Unit, Type::Unit))
                    }
                    (Type::Channel(inner), "recv") => {
                        let is_unk = *inner == Type::Unknown;
                        let elem_ty = if is_unk {
                            expected.cloned().unwrap_or(Type::Int)
                        } else {
                            *inner
                        };
                        if is_unk {
                            if let Operand::Copy(ch_id) = &b_op {
                                self.update_channel_elem_ty(*ch_id, elem_ty.clone());
                            }
                        }
                        let id = self.assign_to_new_local(
                            Rvalue::ChannelRecv {
                                ch: b_op,
                                elem_ty: elem_ty.clone(),
                            },
                            elem_ty.clone(),
                        );
                        Ok((Operand::Copy(id), elem_ty))
                    }
                    (Type::TcpListener, "port") => {
                        let id = self.alloc_local(None, Type::Int);
                        self.push_stmt(MirStmt::Call {
                            dst: Some(id),
                            callee: "__tcp_listener_port".to_string(),
                            args: vec![b_op],
                        });
                        Ok((Operand::Copy(id), Type::Int))
                    }
                    (Type::TcpListener, "accept") => {
                        let res_ty =
                            Type::Result(Box::new(Type::TcpStream), Box::new(Type::String));
                        let id = self.alloc_local(None, res_ty.clone());
                        self.push_stmt(MirStmt::Call {
                            dst: Some(id),
                            callee: "__tcp_listener_accept".to_string(),
                            args: vec![b_op],
                        });
                        Ok((Operand::Copy(id), res_ty))
                    }
                    (Type::TcpListener, "close") => {
                        self.push_stmt(MirStmt::Call {
                            dst: None,
                            callee: "__tcp_listener_close".to_string(),
                            args: vec![b_op],
                        });
                        Ok((Operand::Unit, Type::Unit))
                    }
                    (Type::TcpStream, "write") => {
                        let (data_op, _) = self.lower_expr(&args[0], Some(&Type::String))?;
                        let res_ty = Type::Result(Box::new(Type::Unit), Box::new(Type::String));
                        let id = self.alloc_local(None, res_ty.clone());
                        self.push_stmt(MirStmt::Call {
                            dst: Some(id),
                            callee: "__tcp_stream_write".to_string(),
                            args: vec![b_op, data_op],
                        });
                        Ok((Operand::Copy(id), res_ty))
                    }
                    (Type::TcpStream, "read") => {
                        let res_ty = Type::Result(Box::new(Type::String), Box::new(Type::String));
                        let id = self.alloc_local(None, res_ty.clone());
                        self.push_stmt(MirStmt::Call {
                            dst: Some(id),
                            callee: "__tcp_stream_read".to_string(),
                            args: vec![b_op],
                        });
                        Ok((Operand::Copy(id), res_ty))
                    }
                    (Type::TcpStream, "close") => {
                        self.push_stmt(MirStmt::Call {
                            dst: None,
                            callee: "__tcp_stream_close".to_string(),
                            args: vec![b_op],
                        });
                        Ok((Operand::Unit, Type::Unit))
                    }
                    (Type::Set(_), "len") => {
                        let id = self.assign_to_new_local(Rvalue::SetLen(b_op), Type::Int);
                        Ok((Operand::Copy(id), Type::Int))
                    }
                    (Type::Set(inner), "insert") => {
                        let hint = if *inner == Type::Unknown {
                            None
                        } else {
                            Some((*inner).clone())
                        };
                        let (item_op, item_ty) = self.lower_expr(&args[0], hint.as_ref())?;
                        if *inner == Type::Unknown {
                            if let Operand::Copy(set_id) = &b_op {
                                self.update_set_elem_ty(*set_id, item_ty);
                            }
                        }
                        self.push_stmt(MirStmt::SetInsert {
                            set: b_op,
                            item: item_op,
                        });
                        Ok((Operand::Unit, Type::Unit))
                    }
                    (Type::Set(inner), "contains") => {
                        let (item_op, _) = self.lower_expr(&args[0], Some(&inner))?;
                        let id = self.assign_to_new_local(
                            Rvalue::SetContains {
                                base: b_op,
                                item: item_op,
                            },
                            Type::Bool,
                        );
                        Ok((Operand::Copy(id), Type::Bool))
                    }
                    (Type::Set(inner), "remove") => {
                        let (item_op, _) = self.lower_expr(&args[0], Some(&inner))?;
                        let id = self.assign_to_new_local(
                            Rvalue::SetRemove {
                                base: b_op,
                                item: item_op,
                            },
                            Type::Bool,
                        );
                        Ok((Operand::Copy(id), Type::Bool))
                    }
                    (Type::Set(inner), "to_list") => {
                        let list_ty = Type::List(inner.clone());
                        let id = self.assign_to_new_local(
                            Rvalue::SetToList {
                                base: b_op,
                                elem_ty: *inner,
                            },
                            list_ty.clone(),
                        );
                        Ok((Operand::Copy(id), list_ty))
                    }
                    (Type::Option(_), "is_some") => {
                        let tag_id = self.assign_to_new_local(Rvalue::EnumTag(b_op), Type::Int);
                        let res_id = self.assign_to_new_local(
                            Rvalue::Binary {
                                op: BinaryOp::Eq,
                                left: Operand::Copy(tag_id),
                                right: Operand::Int(1),
                                ty: Type::Bool,
                            },
                            Type::Bool,
                        );
                        Ok((Operand::Copy(res_id), Type::Bool))
                    }
                    (Type::Option(_), "is_none") => {
                        let tag_id = self.assign_to_new_local(Rvalue::EnumTag(b_op), Type::Int);
                        let res_id = self.assign_to_new_local(
                            Rvalue::Binary {
                                op: BinaryOp::Eq,
                                left: Operand::Copy(tag_id),
                                right: Operand::Int(0),
                                ty: Type::Bool,
                            },
                            Type::Bool,
                        );
                        Ok((Operand::Copy(res_id), Type::Bool))
                    }
                    (Type::Option(inner), "unwrap_or") => {
                        let tag_id =
                            self.assign_to_new_local(Rvalue::EnumTag(b_op.clone()), Type::Int);
                        let is_some = self.assign_to_new_local(
                            Rvalue::Binary {
                                op: BinaryOp::Eq,
                                left: Operand::Copy(tag_id),
                                right: Operand::Int(1),
                                ty: Type::Bool,
                            },
                            Type::Bool,
                        );
                        let out_id = self.alloc_local(None, (*inner).clone());
                        let some_bb = self.new_block();
                        let none_bb = self.new_block();
                        let merge_bb = self.new_block();
                        self.terminate(Terminator::Branch {
                            cond: Operand::Copy(is_some),
                            then_bb: some_bb,
                            else_bb: none_bb,
                        });
                        self.switch_to(some_bb);
                        self.push_stmt(MirStmt::Assign(out_id, Rvalue::OptionVal(b_op)));
                        self.terminate(Terminator::Goto(merge_bb));
                        self.switch_to(none_bb);
                        let (def_op, _) = self.lower_expr(&args[0], Some(&inner))?;
                        self.push_stmt(MirStmt::Assign(out_id, Rvalue::Use(def_op)));
                        self.terminate(Terminator::Goto(merge_bb));
                        self.switch_to(merge_bb);
                        Ok((Operand::Copy(out_id), *inner))
                    }
                    (Type::Option(inner), "map") => {
                        let (fn_op, fn_ty) = self.lower_expr(&args[0], None)?;
                        let ret_ty = match fn_ty {
                            Type::Fn(_, r) => *r,
                            _ => Type::Unknown,
                        };
                        let out_opt_ty = Type::Option(Box::new(ret_ty.clone()));
                        let tag_id =
                            self.assign_to_new_local(Rvalue::EnumTag(b_op.clone()), Type::Int);
                        let is_some = self.assign_to_new_local(
                            Rvalue::Binary {
                                op: BinaryOp::Eq,
                                left: Operand::Copy(tag_id),
                                right: Operand::Int(1),
                                ty: Type::Bool,
                            },
                            Type::Bool,
                        );
                        let out_id = self.alloc_local(None, out_opt_ty.clone());
                        let some_bb = self.new_block();
                        let none_bb = self.new_block();
                        let merge_bb = self.new_block();
                        self.terminate(Terminator::Branch {
                            cond: Operand::Copy(is_some),
                            then_bb: some_bb,
                            else_bb: none_bb,
                        });
                        self.switch_to(some_bb);
                        let inner_id =
                            self.assign_to_new_local(Rvalue::OptionVal(b_op), (*inner).clone());
                        let (mapped_op, _) = self.emit_closure_call(
                            fn_op,
                            vec![(Operand::Copy(inner_id), *inner)],
                            ret_ty,
                        )?;
                        self.push_stmt(MirStmt::Assign(
                            out_id,
                            Rvalue::OptionSome(mapped_op, out_opt_ty.clone()),
                        ));
                        self.terminate(Terminator::Goto(merge_bb));
                        self.switch_to(none_bb);
                        self.push_stmt(MirStmt::Assign(
                            out_id,
                            Rvalue::OptionNone(out_opt_ty.clone()),
                        ));
                        self.terminate(Terminator::Goto(merge_bb));
                        self.switch_to(merge_bb);
                        Ok((Operand::Copy(out_id), out_opt_ty))
                    }
                    (Type::Option(inner), "and_then") => {
                        let (fn_op, fn_ty) = self.lower_expr(&args[0], None)?;
                        let out_opt_ty = match fn_ty {
                            Type::Fn(_, r) => *r,
                            _ => Type::Option(Box::new(Type::Unknown)),
                        };
                        let tag_id =
                            self.assign_to_new_local(Rvalue::EnumTag(b_op.clone()), Type::Int);
                        let is_some = self.assign_to_new_local(
                            Rvalue::Binary {
                                op: BinaryOp::Eq,
                                left: Operand::Copy(tag_id),
                                right: Operand::Int(1),
                                ty: Type::Bool,
                            },
                            Type::Bool,
                        );
                        let out_id = self.alloc_local(None, out_opt_ty.clone());
                        let some_bb = self.new_block();
                        let none_bb = self.new_block();
                        let merge_bb = self.new_block();
                        self.terminate(Terminator::Branch {
                            cond: Operand::Copy(is_some),
                            then_bb: some_bb,
                            else_bb: none_bb,
                        });
                        self.switch_to(some_bb);
                        let inner_id =
                            self.assign_to_new_local(Rvalue::OptionVal(b_op), (*inner).clone());
                        let (mapped_op, _) = self.emit_closure_call(
                            fn_op,
                            vec![(Operand::Copy(inner_id), *inner)],
                            out_opt_ty.clone(),
                        )?;
                        self.push_stmt(MirStmt::Assign(out_id, Rvalue::Use(mapped_op)));
                        self.terminate(Terminator::Goto(merge_bb));
                        self.switch_to(none_bb);
                        self.push_stmt(MirStmt::Assign(
                            out_id,
                            Rvalue::OptionNone(out_opt_ty.clone()),
                        ));
                        self.terminate(Terminator::Goto(merge_bb));
                        self.switch_to(merge_bb);
                        Ok((Operand::Copy(out_id), out_opt_ty))
                    }
                    (Type::Result(ok, err), "map") => {
                        let (fn_op, fn_ty) = self.lower_expr(&args[0], None)?;
                        let ret_ty = match fn_ty {
                            Type::Fn(_, r) => *r,
                            _ => Type::Unknown,
                        };
                        let out_res_ty = Type::Result(Box::new(ret_ty.clone()), err.clone());
                        let tag_id =
                            self.assign_to_new_local(Rvalue::EnumTag(b_op.clone()), Type::Int);
                        let is_ok = self.assign_to_new_local(
                            Rvalue::Binary {
                                op: BinaryOp::Eq,
                                left: Operand::Copy(tag_id),
                                right: Operand::Int(0),
                                ty: Type::Bool,
                            },
                            Type::Bool,
                        );
                        let out_id = self.alloc_local(None, out_res_ty.clone());
                        let ok_bb = self.new_block();
                        let err_bb = self.new_block();
                        let merge_bb = self.new_block();
                        self.terminate(Terminator::Branch {
                            cond: Operand::Copy(is_ok),
                            then_bb: ok_bb,
                            else_bb: err_bb,
                        });
                        self.switch_to(ok_bb);
                        let ok_id = self
                            .assign_to_new_local(Rvalue::ResultOkVal(b_op.clone()), (*ok).clone());
                        let (mapped_op, _) = self.emit_closure_call(
                            fn_op,
                            vec![(Operand::Copy(ok_id), *ok)],
                            ret_ty,
                        )?;
                        self.push_stmt(MirStmt::Assign(
                            out_id,
                            Rvalue::ResultOk {
                                val: mapped_op,
                                res_ty: out_res_ty.clone(),
                            },
                        ));
                        self.terminate(Terminator::Goto(merge_bb));
                        self.switch_to(err_bb);
                        let err_id = self.assign_to_new_local(Rvalue::ResultErrVal(b_op), *err);
                        self.push_stmt(MirStmt::Assign(
                            out_id,
                            Rvalue::ResultErr {
                                val: Operand::Copy(err_id),
                                res_ty: out_res_ty.clone(),
                            },
                        ));
                        self.terminate(Terminator::Goto(merge_bb));
                        self.switch_to(merge_bb);
                        Ok((Operand::Copy(out_id), out_res_ty))
                    }
                    (Type::Result(ok, err), "and_then") => {
                        let (fn_op, fn_ty) = self.lower_expr(&args[0], None)?;
                        let out_res_ty = match fn_ty {
                            Type::Fn(_, r) => *r,
                            _ => Type::Result(Box::new(Type::Unknown), err.clone()),
                        };
                        let tag_id =
                            self.assign_to_new_local(Rvalue::EnumTag(b_op.clone()), Type::Int);
                        let is_ok = self.assign_to_new_local(
                            Rvalue::Binary {
                                op: BinaryOp::Eq,
                                left: Operand::Copy(tag_id),
                                right: Operand::Int(0),
                                ty: Type::Bool,
                            },
                            Type::Bool,
                        );
                        let out_id = self.alloc_local(None, out_res_ty.clone());
                        let ok_bb = self.new_block();
                        let err_bb = self.new_block();
                        let merge_bb = self.new_block();
                        self.terminate(Terminator::Branch {
                            cond: Operand::Copy(is_ok),
                            then_bb: ok_bb,
                            else_bb: err_bb,
                        });
                        self.switch_to(ok_bb);
                        let ok_id = self
                            .assign_to_new_local(Rvalue::ResultOkVal(b_op.clone()), (*ok).clone());
                        let (mapped_op, _) = self.emit_closure_call(
                            fn_op,
                            vec![(Operand::Copy(ok_id), *ok)],
                            out_res_ty.clone(),
                        )?;
                        self.push_stmt(MirStmt::Assign(out_id, Rvalue::Use(mapped_op)));
                        self.terminate(Terminator::Goto(merge_bb));
                        self.switch_to(err_bb);
                        let err_id = self.assign_to_new_local(Rvalue::ResultErrVal(b_op), *err);
                        self.push_stmt(MirStmt::Assign(
                            out_id,
                            Rvalue::ResultErr {
                                val: Operand::Copy(err_id),
                                res_ty: out_res_ty.clone(),
                            },
                        ));
                        self.terminate(Terminator::Goto(merge_bb));
                        self.switch_to(merge_bb);
                        Ok((Operand::Copy(out_id), out_res_ty))
                    }
                    (Type::Result(_, _), "is_ok") => {
                        let tag_id = self.assign_to_new_local(Rvalue::EnumTag(b_op), Type::Int);
                        let res_id = self.assign_to_new_local(
                            Rvalue::Binary {
                                op: BinaryOp::Eq,
                                left: Operand::Copy(tag_id),
                                right: Operand::Int(0),
                                ty: Type::Bool,
                            },
                            Type::Bool,
                        );
                        Ok((Operand::Copy(res_id), Type::Bool))
                    }
                    (Type::Result(_, _), "is_err") => {
                        let tag_id = self.assign_to_new_local(Rvalue::EnumTag(b_op), Type::Int);
                        let res_id = self.assign_to_new_local(
                            Rvalue::Binary {
                                op: BinaryOp::Eq,
                                left: Operand::Copy(tag_id),
                                right: Operand::Int(1),
                                ty: Type::Bool,
                            },
                            Type::Bool,
                        );
                        Ok((Operand::Copy(res_id), Type::Bool))
                    }
                    (Type::Result(ok, _), "unwrap_or") => {
                        let tag_id =
                            self.assign_to_new_local(Rvalue::EnumTag(b_op.clone()), Type::Int);
                        let is_ok = self.assign_to_new_local(
                            Rvalue::Binary {
                                op: BinaryOp::Eq,
                                left: Operand::Copy(tag_id),
                                right: Operand::Int(0),
                                ty: Type::Bool,
                            },
                            Type::Bool,
                        );
                        let out_id = self.alloc_local(None, (*ok).clone());
                        let ok_bb = self.new_block();
                        let err_bb = self.new_block();
                        let merge_bb = self.new_block();
                        self.terminate(Terminator::Branch {
                            cond: Operand::Copy(is_ok),
                            then_bb: ok_bb,
                            else_bb: err_bb,
                        });
                        self.switch_to(ok_bb);
                        self.push_stmt(MirStmt::Assign(out_id, Rvalue::ResultOkVal(b_op)));
                        self.terminate(Terminator::Goto(merge_bb));
                        self.switch_to(err_bb);
                        let (def_op, _) = self.lower_expr(&args[0], Some(&ok))?;
                        self.push_stmt(MirStmt::Assign(out_id, Rvalue::Use(def_op)));
                        self.terminate(Terminator::Goto(merge_bb));
                        self.switch_to(merge_bb);
                        Ok((Operand::Copy(out_id), *ok))
                    }
                    (Type::String, "to_upper") => {
                        let id =
                            self.assign_to_new_local(Rvalue::StringToUpper(b_op), Type::String);
                        Ok((Operand::Copy(id), Type::String))
                    }
                    (Type::String, "to_lower") => {
                        let id =
                            self.assign_to_new_local(Rvalue::StringToLower(b_op), Type::String);
                        Ok((Operand::Copy(id), Type::String))
                    }
                    (Type::String, "chars") => {
                        let ty = Type::List(Box::new(Type::String));
                        let id = self.assign_to_new_local(Rvalue::StringChars(b_op), ty.clone());
                        Ok((Operand::Copy(id), ty))
                    }
                    (Type::String, "index_of") => {
                        let (sub_op, _) = self.lower_expr(&args[0], Some(&Type::String))?;
                        let ty = Type::Option(Box::new(Type::Int));
                        let id = self.assign_to_new_local(
                            Rvalue::StringIndexOf {
                                base: b_op,
                                sub: sub_op,
                            },
                            ty.clone(),
                        );
                        Ok((Operand::Copy(id), ty))
                    }
                    (Type::String, "repeat") => {
                        let (c_op, _) = self.lower_expr(&args[0], Some(&Type::Int))?;
                        let id = self.assign_to_new_local(
                            Rvalue::StringRepeat {
                                base: b_op,
                                count: c_op,
                            },
                            Type::String,
                        );
                        Ok((Operand::Copy(id), Type::String))
                    }
                    (Type::String, "substring") => {
                        let (s_op, _) = self.lower_expr(&args[0], Some(&Type::Int))?;
                        let (e_op, _) = self.lower_expr(&args[1], Some(&Type::Int))?;
                        let id = self.assign_to_new_local(
                            Rvalue::StringSubstring {
                                base: b_op,
                                start: s_op,
                                end: e_op,
                            },
                            Type::String,
                        );
                        Ok((Operand::Copy(id), Type::String))
                    }
                    (Type::List(_), "join") => {
                        let (sep_op, _) = self.lower_expr(&args[0], Some(&Type::String))?;
                        let id = self.assign_to_new_local(
                            Rvalue::ListJoin {
                                base: b_op,
                                sep: sep_op,
                            },
                            Type::String,
                        );
                        Ok((Operand::Copy(id), Type::String))
                    }
                    (Type::List(inner), "reverse") => {
                        let ty = Type::List(inner.clone());
                        let id = self.assign_to_new_local(
                            Rvalue::ListReverse {
                                base: b_op,
                                elem_ty: *inner,
                            },
                            ty.clone(),
                        );
                        Ok((Operand::Copy(id), ty))
                    }
                    (Type::List(inner), "sort") => {
                        let ty = Type::List(inner.clone());
                        let id = self.assign_to_new_local(
                            Rvalue::ListSort {
                                base: b_op,
                                elem_ty: *inner,
                            },
                            ty.clone(),
                        );
                        Ok((Operand::Copy(id), ty))
                    }
                    (Type::List(inner), "slice") => {
                        let (s_op, _) = self.lower_expr(&args[0], Some(&Type::Int))?;
                        let (e_op, _) = self.lower_expr(&args[1], Some(&Type::Int))?;
                        let ty = Type::List(inner.clone());
                        let id = self.assign_to_new_local(
                            Rvalue::ListSlice {
                                base: b_op,
                                start: s_op,
                                end: e_op,
                                elem_ty: *inner,
                            },
                            ty.clone(),
                        );
                        Ok((Operand::Copy(id), ty))
                    }
                    (Type::List(inner), "any") => {
                        let (fn_op, _) = self.lower_expr(&args[0], None)?;
                        let len_id =
                            self.assign_to_new_local(Rvalue::ListLen(b_op.clone()), Type::Int);
                        let idx_id = self.alloc_local(None, Type::Int);
                        self.push_stmt(MirStmt::Assign(idx_id, Rvalue::Use(Operand::Int(0))));
                        let res_id = self.alloc_local(None, Type::Bool);
                        self.push_stmt(MirStmt::Assign(res_id, Rvalue::Use(Operand::Bool(false))));
                        let head_bb = self.new_block();
                        let body_bb = self.new_block();
                        let found_bb = self.new_block();
                        let step_bb = self.new_block();
                        let exit_bb = self.new_block();
                        self.terminate(Terminator::Goto(head_bb));

                        self.switch_to(head_bb);
                        let cond_id = self.assign_to_new_local(
                            Rvalue::Binary {
                                op: BinaryOp::Lt,
                                left: Operand::Copy(idx_id),
                                right: Operand::Copy(len_id),
                                ty: Type::Bool,
                            },
                            Type::Bool,
                        );
                        self.terminate(Terminator::Branch {
                            cond: Operand::Copy(cond_id),
                            then_bb: body_bb,
                            else_bb: exit_bb,
                        });

                        self.switch_to(body_bb);
                        let item_id = self.assign_to_new_local(
                            Rvalue::ListIndex {
                                base: b_op,
                                index: Operand::Copy(idx_id),
                            },
                            (*inner).clone(),
                        );
                        let (pred_op, _) = self.emit_closure_call(
                            fn_op,
                            vec![(Operand::Copy(item_id), *inner)],
                            Type::Bool,
                        )?;
                        self.terminate(Terminator::Branch {
                            cond: pred_op,
                            then_bb: found_bb,
                            else_bb: step_bb,
                        });

                        self.switch_to(found_bb);
                        self.push_stmt(MirStmt::Assign(res_id, Rvalue::Use(Operand::Bool(true))));
                        self.terminate(Terminator::Goto(exit_bb));

                        self.switch_to(step_bb);
                        let next_id = self.assign_to_new_local(
                            Rvalue::Binary {
                                op: BinaryOp::Add,
                                left: Operand::Copy(idx_id),
                                right: Operand::Int(1),
                                ty: Type::Int,
                            },
                            Type::Int,
                        );
                        self.push_stmt(MirStmt::Assign(
                            idx_id,
                            Rvalue::Use(Operand::Copy(next_id)),
                        ));
                        self.terminate(Terminator::Goto(head_bb));

                        self.switch_to(exit_bb);
                        Ok((Operand::Copy(res_id), Type::Bool))
                    }
                    (Type::List(inner), "all") => {
                        let (fn_op, _) = self.lower_expr(&args[0], None)?;
                        let len_id =
                            self.assign_to_new_local(Rvalue::ListLen(b_op.clone()), Type::Int);
                        let idx_id = self.alloc_local(None, Type::Int);
                        self.push_stmt(MirStmt::Assign(idx_id, Rvalue::Use(Operand::Int(0))));
                        let res_id = self.alloc_local(None, Type::Bool);
                        self.push_stmt(MirStmt::Assign(res_id, Rvalue::Use(Operand::Bool(true))));
                        let head_bb = self.new_block();
                        let body_bb = self.new_block();
                        let fail_bb = self.new_block();
                        let step_bb = self.new_block();
                        let exit_bb = self.new_block();
                        self.terminate(Terminator::Goto(head_bb));

                        self.switch_to(head_bb);
                        let cond_id = self.assign_to_new_local(
                            Rvalue::Binary {
                                op: BinaryOp::Lt,
                                left: Operand::Copy(idx_id),
                                right: Operand::Copy(len_id),
                                ty: Type::Bool,
                            },
                            Type::Bool,
                        );
                        self.terminate(Terminator::Branch {
                            cond: Operand::Copy(cond_id),
                            then_bb: body_bb,
                            else_bb: exit_bb,
                        });

                        self.switch_to(body_bb);
                        let item_id = self.assign_to_new_local(
                            Rvalue::ListIndex {
                                base: b_op,
                                index: Operand::Copy(idx_id),
                            },
                            (*inner).clone(),
                        );
                        let (pred_op, _) = self.emit_closure_call(
                            fn_op,
                            vec![(Operand::Copy(item_id), *inner)],
                            Type::Bool,
                        )?;
                        self.terminate(Terminator::Branch {
                            cond: pred_op,
                            then_bb: step_bb,
                            else_bb: fail_bb,
                        });

                        self.switch_to(fail_bb);
                        self.push_stmt(MirStmt::Assign(res_id, Rvalue::Use(Operand::Bool(false))));
                        self.terminate(Terminator::Goto(exit_bb));

                        self.switch_to(step_bb);
                        let next_id = self.assign_to_new_local(
                            Rvalue::Binary {
                                op: BinaryOp::Add,
                                left: Operand::Copy(idx_id),
                                right: Operand::Int(1),
                                ty: Type::Int,
                            },
                            Type::Int,
                        );
                        self.push_stmt(MirStmt::Assign(
                            idx_id,
                            Rvalue::Use(Operand::Copy(next_id)),
                        ));
                        self.terminate(Terminator::Goto(head_bb));

                        self.switch_to(exit_bb);
                        Ok((Operand::Copy(res_id), Type::Bool))
                    }
                    (Type::List(inner), "find") => {
                        let (fn_op, _) = self.lower_expr(&args[0], None)?;
                        let opt_ty = Type::Option(inner.clone());
                        let len_id =
                            self.assign_to_new_local(Rvalue::ListLen(b_op.clone()), Type::Int);
                        let idx_id = self.alloc_local(None, Type::Int);
                        self.push_stmt(MirStmt::Assign(idx_id, Rvalue::Use(Operand::Int(0))));
                        let res_id = self.alloc_local(None, opt_ty.clone());
                        self.push_stmt(MirStmt::Assign(res_id, Rvalue::OptionNone(opt_ty.clone())));
                        let head_bb = self.new_block();
                        let body_bb = self.new_block();
                        let found_bb = self.new_block();
                        let step_bb = self.new_block();
                        let exit_bb = self.new_block();
                        self.terminate(Terminator::Goto(head_bb));

                        self.switch_to(head_bb);
                        let cond_id = self.assign_to_new_local(
                            Rvalue::Binary {
                                op: BinaryOp::Lt,
                                left: Operand::Copy(idx_id),
                                right: Operand::Copy(len_id),
                                ty: Type::Bool,
                            },
                            Type::Bool,
                        );
                        self.terminate(Terminator::Branch {
                            cond: Operand::Copy(cond_id),
                            then_bb: body_bb,
                            else_bb: exit_bb,
                        });

                        self.switch_to(body_bb);
                        let item_id = self.assign_to_new_local(
                            Rvalue::ListIndex {
                                base: b_op,
                                index: Operand::Copy(idx_id),
                            },
                            (*inner).clone(),
                        );
                        let (pred_op, _) = self.emit_closure_call(
                            fn_op,
                            vec![(Operand::Copy(item_id), *inner)],
                            Type::Bool,
                        )?;
                        self.terminate(Terminator::Branch {
                            cond: pred_op,
                            then_bb: found_bb,
                            else_bb: step_bb,
                        });

                        self.switch_to(found_bb);
                        self.push_stmt(MirStmt::Assign(
                            res_id,
                            Rvalue::OptionSome(Operand::Copy(item_id), opt_ty.clone()),
                        ));
                        self.terminate(Terminator::Goto(exit_bb));

                        self.switch_to(step_bb);
                        let next_id = self.assign_to_new_local(
                            Rvalue::Binary {
                                op: BinaryOp::Add,
                                left: Operand::Copy(idx_id),
                                right: Operand::Int(1),
                                ty: Type::Int,
                            },
                            Type::Int,
                        );
                        self.push_stmt(MirStmt::Assign(
                            idx_id,
                            Rvalue::Use(Operand::Copy(next_id)),
                        ));
                        self.terminate(Terminator::Goto(head_bb));

                        self.switch_to(exit_bb);
                        Ok((Operand::Copy(res_id), opt_ty))
                    }
                    (Type::List(_), "len") => {
                        let id = self.assign_to_new_local(Rvalue::ListLen(b_op), Type::Int);
                        Ok((Operand::Copy(id), Type::Int))
                    }
                    (Type::Map(_, _), "len") => {
                        let id = self.assign_to_new_local(Rvalue::MapLen(b_op), Type::Int);
                        Ok((Operand::Copy(id), Type::Int))
                    }
                    (Type::Map(k, v), "set") => {
                        let (k_op, _) = self.lower_expr(&args[0], Some(&k))?;
                        let (v_op, _) = self.lower_expr(&args[1], Some(&v))?;
                        self.push_stmt(MirStmt::MapSet {
                            map: b_op,
                            key: k_op,
                            val: v_op,
                        });
                        Ok((Operand::Unit, Type::Unit))
                    }
                    (Type::Map(k, v), "get") => {
                        let (k_op, _) = self.lower_expr(&args[0], Some(&k))?;
                        let ty = Type::Option(v.clone());
                        let id = self.assign_to_new_local(
                            Rvalue::MapGet {
                                base: b_op,
                                key: k_op,
                                val_ty: (*v).clone(),
                            },
                            ty.clone(),
                        );
                        Ok((Operand::Copy(id), ty))
                    }
                    (Type::Map(k, _), "contains") => {
                        let (k_op, _) = self.lower_expr(&args[0], Some(&k))?;
                        let id = self.assign_to_new_local(
                            Rvalue::MapContains {
                                base: b_op,
                                key: k_op,
                            },
                            Type::Bool,
                        );
                        Ok((Operand::Copy(id), Type::Bool))
                    }
                    (Type::Map(k, _), "keys") => {
                        let ty = Type::List(k.clone());
                        let id = self.assign_to_new_local(
                            Rvalue::MapKeys {
                                base: b_op,
                                key_ty: (*k).clone(),
                            },
                            ty.clone(),
                        );
                        Ok((Operand::Copy(id), ty))
                    }
                    (Type::String, "len") => {
                        let id = self.assign_to_new_local(Rvalue::StringLen(b_op), Type::Int);
                        Ok((Operand::Copy(id), Type::Int))
                    }
                    (Type::String, "lines") => {
                        let ty = Type::List(Box::new(Type::String));
                        let id = self.assign_to_new_local(Rvalue::StringLines(b_op), ty.clone());
                        Ok((Operand::Copy(id), ty))
                    }
                    (Type::String, "trim") => {
                        let id = self.assign_to_new_local(Rvalue::StringTrim(b_op), Type::String);
                        Ok((Operand::Copy(id), Type::String))
                    }
                    (Type::String, "split") => {
                        let (sep_op, _) = self.lower_expr(&args[0], Some(&Type::String))?;
                        let ty = Type::List(Box::new(Type::String));
                        let id = self.assign_to_new_local(
                            Rvalue::StringSplit {
                                base: b_op,
                                sep: sep_op,
                            },
                            ty.clone(),
                        );
                        Ok((Operand::Copy(id), ty))
                    }
                    (Type::String, "starts_with") => {
                        let (prefix_op, _) = self.lower_expr(&args[0], Some(&Type::String))?;
                        let id = self.assign_to_new_local(
                            Rvalue::StringStartsWith {
                                base: b_op,
                                prefix: prefix_op,
                            },
                            Type::Bool,
                        );
                        Ok((Operand::Copy(id), Type::Bool))
                    }
                    (Type::String, "ends_with") => {
                        let (suffix_op, _) = self.lower_expr(&args[0], Some(&Type::String))?;
                        let id = self.assign_to_new_local(
                            Rvalue::StringEndsWith {
                                base: b_op,
                                suffix: suffix_op,
                            },
                            Type::Bool,
                        );
                        Ok((Operand::Copy(id), Type::Bool))
                    }
                    (Type::String, "replace") => {
                        let (from_op, _) = self.lower_expr(&args[0], Some(&Type::String))?;
                        let (to_op, _) = self.lower_expr(&args[1], Some(&Type::String))?;
                        let id = self.assign_to_new_local(
                            Rvalue::StringReplace {
                                base: b_op,
                                from: from_op,
                                to: to_op,
                            },
                            Type::String,
                        );
                        Ok((Operand::Copy(id), Type::String))
                    }
                    (Type::String, "contains") => {
                        let (sub_op, _) = self.lower_expr(&args[0], Some(&Type::String))?;
                        let id = self.assign_to_new_local(
                            Rvalue::StringContains {
                                base: b_op,
                                sub: sub_op,
                            },
                            Type::Bool,
                        );
                        Ok((Operand::Copy(id), Type::Bool))
                    }
                    (Type::List(inner), "push") => {
                        let (item_op, _) = self.lower_expr(&args[0], Some(&inner))?;
                        self.push_stmt(MirStmt::ListPush {
                            list: b_op,
                            item: item_op,
                        });
                        Ok((Operand::Unit, Type::Unit))
                    }
                    (Type::List(inner), "map") => {
                        let closure_val = if let Expr::Lambda { .. } = &args[0] {
                            None
                        } else {
                            let (fn_op, fn_ty) = self.lower_expr(&args[0], None)?;
                            let Type::Fn(_, ret_ty) = fn_ty else {
                                return Err("`map` expects a function or lambda".to_string());
                            };
                            Some((fn_op, *ret_ty))
                        };
                        let param_name = if let Expr::Lambda { params, .. } = &args[0] {
                            params
                                .first()
                                .map(|p| p.name.clone())
                                .unwrap_or_else(|| "_".to_string())
                        } else {
                            "_".to_string()
                        };
                        let len_id =
                            self.assign_to_new_local(Rvalue::ListLen(b_op.clone()), Type::Int);
                        let idx_id = self.alloc_local(None, Type::Int);
                        self.push_stmt(MirStmt::Assign(idx_id, Rvalue::Use(Operand::Int(0))));
                        let out_id = self.alloc_local(None, Type::List(inner.clone()));
                        let init_bb = self.current_bb;
                        let init_stmt_idx = self.blocks[init_bb.0].stmts.len();
                        self.push_stmt(MirStmt::Assign(
                            out_id,
                            Rvalue::ListNew {
                                elem_ty: (*inner).clone(),
                                items: Vec::new(),
                            },
                        ));
                        if let Some(rc_top) = self.rc_scopes.last_mut() {
                            rc_top.push(out_id);
                        }
                        let head_bb = self.new_block();
                        let body_bb = self.new_block();
                        let exit_bb = self.new_block();
                        self.terminate(Terminator::Goto(head_bb));

                        self.switch_to(head_bb);
                        let cond_id = self.assign_to_new_local(
                            Rvalue::Binary {
                                op: BinaryOp::Lt,
                                left: Operand::Copy(idx_id),
                                right: Operand::Copy(len_id),
                                ty: Type::Bool,
                            },
                            Type::Bool,
                        );
                        self.terminate(Terminator::Branch {
                            cond: Operand::Copy(cond_id),
                            then_bb: body_bb,
                            else_bb: exit_bb,
                        });

                        self.switch_to(body_bb);
                        self.push_scope();
                        let item_id = self.assign_to_new_local(
                            Rvalue::ListIndex {
                                base: b_op,
                                index: Operand::Copy(idx_id),
                            },
                            (*inner).clone(),
                        );
                        self.define_var(param_name, item_id, (*inner).clone(), false);
                        let (mapped_op, mapped_ty) = if let Some((fn_op, ret_ty)) = closure_val {
                            self.emit_closure_call(
                                fn_op,
                                vec![(Operand::Copy(item_id), (*inner).clone())],
                                ret_ty,
                            )?
                        } else if let Expr::Lambda { body, .. } = &args[0] {
                            self.lower_expr(body, None)?
                        } else {
                            unreachable!()
                        };
                        let out_list_ty = Type::List(Box::new(mapped_ty.clone()));
                        self.locals[out_id.0].ty = out_list_ty.clone();
                        self.blocks[init_bb.0].stmts[init_stmt_idx] = MirStmt::Assign(
                            out_id,
                            Rvalue::ListNew {
                                elem_ty: mapped_ty,
                                items: Vec::new(),
                            },
                        );
                        self.push_stmt(MirStmt::ListPush {
                            list: Operand::Copy(out_id),
                            item: mapped_op,
                        });
                        self.pop_scope()?;
                        let next_id = self.assign_to_new_local(
                            Rvalue::Binary {
                                op: BinaryOp::Add,
                                left: Operand::Copy(idx_id),
                                right: Operand::Int(1),
                                ty: Type::Int,
                            },
                            Type::Int,
                        );
                        self.push_stmt(MirStmt::Assign(
                            idx_id,
                            Rvalue::Use(Operand::Copy(next_id)),
                        ));
                        self.terminate(Terminator::Goto(head_bb));

                        self.switch_to(exit_bb);
                        Ok((Operand::Copy(out_id), out_list_ty))
                    }
                    (Type::List(inner), "filter") => {
                        let closure_val = if let Expr::Lambda { .. } = &args[0] {
                            None
                        } else {
                            let (fn_op, fn_ty) = self.lower_expr(&args[0], None)?;
                            if !matches!(fn_ty, Type::Fn(_, _)) {
                                return Err("`filter` expects a function or lambda".to_string());
                            }
                            Some(fn_op)
                        };
                        let param_name = if let Expr::Lambda { params, .. } = &args[0] {
                            params
                                .first()
                                .map(|p| p.name.clone())
                                .unwrap_or_else(|| "_".to_string())
                        } else {
                            "_".to_string()
                        };
                        let len_id =
                            self.assign_to_new_local(Rvalue::ListLen(b_op.clone()), Type::Int);
                        let idx_id = self.alloc_local(None, Type::Int);
                        self.push_stmt(MirStmt::Assign(idx_id, Rvalue::Use(Operand::Int(0))));
                        let out_list_ty = Type::List(inner.clone());
                        let out_id = self.assign_to_new_local(
                            Rvalue::ListNew {
                                elem_ty: (*inner).clone(),
                                items: Vec::new(),
                            },
                            out_list_ty.clone(),
                        );
                        let head_bb = self.new_block();
                        let body_bb = self.new_block();
                        let push_bb = self.new_block();
                        let step_bb = self.new_block();
                        let exit_bb = self.new_block();
                        self.terminate(Terminator::Goto(head_bb));

                        self.switch_to(head_bb);
                        let cond_id = self.assign_to_new_local(
                            Rvalue::Binary {
                                op: BinaryOp::Lt,
                                left: Operand::Copy(idx_id),
                                right: Operand::Copy(len_id),
                                ty: Type::Bool,
                            },
                            Type::Bool,
                        );
                        self.terminate(Terminator::Branch {
                            cond: Operand::Copy(cond_id),
                            then_bb: body_bb,
                            else_bb: exit_bb,
                        });

                        self.switch_to(body_bb);
                        self.push_scope();
                        let item_id = self.assign_to_new_local(
                            Rvalue::ListIndex {
                                base: b_op,
                                index: Operand::Copy(idx_id),
                            },
                            (*inner).clone(),
                        );
                        self.define_var(param_name, item_id, (*inner).clone(), false);
                        let (pred_op, _) = if let Some(fn_op) = closure_val {
                            self.emit_closure_call(
                                fn_op,
                                vec![(Operand::Copy(item_id), (*inner).clone())],
                                Type::Bool,
                            )?
                        } else if let Expr::Lambda { body, .. } = &args[0] {
                            self.lower_expr(body, Some(&Type::Bool))?
                        } else {
                            unreachable!()
                        };
                        self.pop_scope()?;
                        self.terminate(Terminator::Branch {
                            cond: pred_op,
                            then_bb: push_bb,
                            else_bb: step_bb,
                        });

                        self.switch_to(push_bb);
                        self.push_stmt(MirStmt::ListPush {
                            list: Operand::Copy(out_id),
                            item: Operand::Copy(item_id),
                        });
                        self.terminate(Terminator::Goto(step_bb));

                        self.switch_to(step_bb);
                        let next_id = self.assign_to_new_local(
                            Rvalue::Binary {
                                op: BinaryOp::Add,
                                left: Operand::Copy(idx_id),
                                right: Operand::Int(1),
                                ty: Type::Int,
                            },
                            Type::Int,
                        );
                        self.push_stmt(MirStmt::Assign(
                            idx_id,
                            Rvalue::Use(Operand::Copy(next_id)),
                        ));
                        self.terminate(Terminator::Goto(head_bb));

                        self.switch_to(exit_bb);
                        Ok((Operand::Copy(out_id), out_list_ty))
                    }
                    (Type::List(inner), "fold") => {
                        let (init_op, acc_ty) = self.lower_expr(&args[0], None)?;
                        let closure_val = if let Expr::Lambda { .. } = &args[1] {
                            None
                        } else {
                            let (fn_op, fn_ty) = self.lower_expr(&args[1], None)?;
                            if !matches!(fn_ty, Type::Fn(_, _)) {
                                return Err("`fold` expects (init, fn or lambda)".to_string());
                            }
                            Some(fn_op)
                        };
                        let (acc_name, elem_name) = if let Expr::Lambda { params, .. } = &args[1] {
                            (
                                params
                                    .first()
                                    .map(|p| p.name.clone())
                                    .unwrap_or_else(|| "acc".to_string()),
                                params
                                    .get(1)
                                    .map(|p| p.name.clone())
                                    .unwrap_or_else(|| "x".to_string()),
                            )
                        } else {
                            ("acc".to_string(), "x".to_string())
                        };
                        let len_id =
                            self.assign_to_new_local(Rvalue::ListLen(b_op.clone()), Type::Int);
                        let idx_id = self.alloc_local(None, Type::Int);
                        self.push_stmt(MirStmt::Assign(idx_id, Rvalue::Use(Operand::Int(0))));
                        let acc_id = self.alloc_local(None, acc_ty.clone());
                        self.push_stmt(MirStmt::Assign(acc_id, Rvalue::Use(init_op)));
                        if is_refcounted(&acc_ty) {
                            if let Some(rc_top) = self.rc_scopes.last_mut() {
                                rc_top.push(acc_id);
                            }
                        }
                        let head_bb = self.new_block();
                        let body_bb = self.new_block();
                        let exit_bb = self.new_block();
                        self.terminate(Terminator::Goto(head_bb));

                        self.switch_to(head_bb);
                        let cond_id = self.assign_to_new_local(
                            Rvalue::Binary {
                                op: BinaryOp::Lt,
                                left: Operand::Copy(idx_id),
                                right: Operand::Copy(len_id),
                                ty: Type::Bool,
                            },
                            Type::Bool,
                        );
                        self.terminate(Terminator::Branch {
                            cond: Operand::Copy(cond_id),
                            then_bb: body_bb,
                            else_bb: exit_bb,
                        });

                        self.switch_to(body_bb);
                        self.push_scope();
                        let item_id = self.assign_to_new_local(
                            Rvalue::ListIndex {
                                base: b_op,
                                index: Operand::Copy(idx_id),
                            },
                            (*inner).clone(),
                        );
                        self.define_var(acc_name, acc_id, acc_ty.clone(), false);
                        self.define_var(elem_name, item_id, (*inner).clone(), false);
                        let (next_acc_op, _) = if let Some(fn_op) = closure_val {
                            self.emit_closure_call(
                                fn_op,
                                vec![
                                    (Operand::Copy(acc_id), acc_ty.clone()),
                                    (Operand::Copy(item_id), (*inner).clone()),
                                ],
                                acc_ty.clone(),
                            )?
                        } else if let Expr::Lambda { body, .. } = &args[1] {
                            self.lower_expr(body, Some(&acc_ty))?
                        } else {
                            unreachable!()
                        };
                        self.push_stmt(MirStmt::Assign(acc_id, Rvalue::Use(next_acc_op)));
                        self.pop_scope()?;
                        let next_id = self.assign_to_new_local(
                            Rvalue::Binary {
                                op: BinaryOp::Add,
                                left: Operand::Copy(idx_id),
                                right: Operand::Int(1),
                                ty: Type::Int,
                            },
                            Type::Int,
                        );
                        self.push_stmt(MirStmt::Assign(
                            idx_id,
                            Rvalue::Use(Operand::Copy(next_id)),
                        ));
                        self.terminate(Terminator::Goto(head_bb));

                        self.switch_to(exit_bb);
                        Ok((Operand::Copy(acc_id), acc_ty))
                    }
                    (Type::Struct(tname), _) | (Type::Enum(tname), _) => {
                        let Some((mangled, param_tys, ret_ty)) = self
                            .prog
                            .methods
                            .get(&(tname.clone(), name.clone()))
                            .cloned()
                        else {
                            return Err(format!("unknown method `{name}` on `{tname}`"));
                        };
                        let mut arg_ops = Vec::with_capacity(args.len() + 1);
                        arg_ops.push(b_op);
                        for (i, arg) in args.iter().enumerate() {
                            let (op, _) = self.lower_expr(arg, param_tys.get(i + 1))?;
                            arg_ops.push(op);
                        }
                        if ret_ty == Type::Unit {
                            self.push_stmt(MirStmt::Call {
                                dst: None,
                                callee: mangled,
                                args: arg_ops,
                            });
                            Ok((Operand::Unit, Type::Unit))
                        } else {
                            let id = self.alloc_local(None, ret_ty.clone());
                            self.push_stmt(MirStmt::Call {
                                dst: Some(id),
                                callee: mangled,
                                args: arg_ops,
                            });
                            if is_refcounted(&ret_ty) {
                                if let Some(rc_top) = self.rc_scopes.last_mut() {
                                    rc_top.push(id);
                                }
                            }
                            Ok((Operand::Copy(id), ret_ty))
                        }
                    }
                    _ => Err(format!("unknown method `{name}` in MIR lowering")),
                }
            }
            _ => {
                let (callee_op, callee_ty) = self.lower_expr(callee, None)?;
                let Type::Fn(param_tys, ret_ty) = callee_ty else {
                    return Err("unsupported call target in MIR lowering".to_string());
                };
                let mut typed_args = Vec::with_capacity(args.len());
                for (i, arg) in args.iter().enumerate() {
                    let (op, aty) = self.lower_expr(arg, param_tys.get(i))?;
                    typed_args.push((op, param_tys.get(i).cloned().unwrap_or(aty)));
                }
                self.emit_closure_call(callee_op, typed_args, *ret_ty)
            }
        }
    }

    fn emit_closure_call(
        &mut self,
        callee: Operand,
        args: Vec<(Operand, Type)>,
        ret_ty: Type,
    ) -> Result<(Operand, Type), String> {
        if ret_ty == Type::Unit {
            self.push_stmt(MirStmt::CallClosure {
                dst: None,
                callee,
                args,
                ret_ty: Type::Unit,
            });
            Ok((Operand::Unit, Type::Unit))
        } else {
            let id = self.alloc_local(None, ret_ty.clone());
            self.push_stmt(MirStmt::CallClosure {
                dst: Some(id),
                callee,
                args,
                ret_ty: ret_ty.clone(),
            });
            if is_refcounted(&ret_ty) {
                if let Some(rc_top) = self.rc_scopes.last_mut() {
                    rc_top.push(id);
                }
            }
            Ok((Operand::Copy(id), ret_ty))
        }
    }

    fn lower_match(
        &mut self,
        scrutinee: &Expr,
        arms: &[MatchArm],
        expected: Option<&Type>,
    ) -> Result<(Operand, Type), String> {
        let (s_op, s_ty) = self.lower_expr(scrutinee, None)?;
        let merge_bb = self.new_block();
        let mut res_ty = expected.cloned().unwrap_or(Type::Unknown);
        let mut res_id: Option<LocalId> = if res_ty == Type::Unit {
            None
        } else if res_ty != Type::Unknown {
            Some(self.alloc_local(None, res_ty.clone()))
        } else {
            None
        };

        for arm in arms {
            let arm_bb = self.new_block();
            let next_bb = self.new_block();

            let cond_op = self.lower_pattern_cond(&s_op, &s_ty, &arm.pattern);
            self.terminate(Terminator::Branch {
                cond: cond_op,
                then_bb: arm_bb,
                else_bb: next_bb,
            });

            self.switch_to(arm_bb);
            self.push_scope();
            self.lower_pattern_bindings(&s_op, &s_ty, &arm.pattern);
            if let Some(guard) = &arm.guard {
                let (g_op, _) = self.lower_expr(guard, Some(&Type::Bool))?;
                let pass_bb = self.new_block();
                self.terminate(Terminator::Branch {
                    cond: g_op,
                    then_bb: pass_bb,
                    else_bb: next_bb,
                });
                self.switch_to(pass_bb);
            }
            let hint = if res_ty == Type::Unknown {
                None
            } else {
                Some(&res_ty)
            };
            let (body_op, body_ty) = self.lower_expr(&arm.body, hint)?;
            if res_ty == Type::Unknown {
                res_ty = body_ty;
                if res_ty != Type::Unit {
                    let rid = self.alloc_local(None, res_ty.clone());
                    if is_refcounted(&res_ty) {
                        // Track `rid` in the enclosing scope (before this arm's scope).
                        let len = self.rc_scopes.len();
                        if len >= 2 {
                            self.rc_scopes[len - 2].push(rid);
                        }
                    }
                    res_id = Some(rid);
                }
            }
            if !self.terminated {
                if let Some(rid) = res_id {
                    if let Operand::Copy(src) = &body_op {
                        if is_refcounted(&res_ty) {
                            self.push_stmt(MirStmt::Retain(*src));
                        }
                    }
                    self.push_stmt(MirStmt::Assign(rid, Rvalue::Use(body_op)));
                }
                self.pop_scope()?;
                self.terminate(Terminator::Goto(merge_bb));
            } else {
                self.defer_scopes.pop();
                self.rc_scopes.pop();
                self.scopes.pop();
            }

            self.switch_to(next_bb);
        }

        // Fallthrough if no arm matched (unreachable for exhaustive matches)
        self.terminate(Terminator::Goto(merge_bb));
        self.switch_to(merge_bb);
        if res_ty == Type::Unknown {
            res_ty = Type::Unit;
        }
        Ok((res_id.map(Operand::Copy).unwrap_or(Operand::Unit), res_ty))
    }

    fn lower_pattern_cond(&mut self, s_op: &Operand, sty: &Type, pat: &Pattern) -> Operand {
        match pat {
            Pattern::Wildcard(_) => Operand::Bool(true),
            Pattern::Int(n, _) => {
                let id = self.assign_to_new_local(
                    Rvalue::Binary {
                        op: BinaryOp::Eq,
                        left: s_op.clone(),
                        right: Operand::Int(*n),
                        ty: Type::Bool,
                    },
                    Type::Bool,
                );
                Operand::Copy(id)
            }
            Pattern::Bool(b, _) => {
                let id = self.assign_to_new_local(
                    Rvalue::Binary {
                        op: BinaryOp::Eq,
                        left: s_op.clone(),
                        right: Operand::Bool(*b),
                        ty: Type::Bool,
                    },
                    Type::Bool,
                );
                Operand::Copy(id)
            }
            Pattern::String(s, _) => {
                let id = self.assign_to_new_local(
                    Rvalue::Binary {
                        op: BinaryOp::Eq,
                        left: s_op.clone(),
                        right: Operand::Str(s.clone()),
                        ty: Type::Bool,
                    },
                    Type::Bool,
                );
                Operand::Copy(id)
            }
            Pattern::Ident(name, _) => {
                let target_tag = match sty {
                    Type::Option(_) if name == "None" => Some(0),
                    Type::Enum(ename) => self.prog.enums.borrow().get(ename).and_then(|vs| {
                        vs.iter()
                            .position(|(vn, ps)| vn == name && ps.is_empty())
                            .map(|i| i as i64)
                    }),
                    _ => None,
                };
                if let Some(tag) = target_tag {
                    let tid = self.assign_to_new_local(Rvalue::EnumTag(s_op.clone()), Type::Int);
                    let cid = self.assign_to_new_local(
                        Rvalue::Binary {
                            op: BinaryOp::Eq,
                            left: Operand::Copy(tid),
                            right: Operand::Int(tag),
                            ty: Type::Bool,
                        },
                        Type::Bool,
                    );
                    Operand::Copy(cid)
                } else {
                    Operand::Bool(true)
                }
            }
            Pattern::Variant { name, .. } => {
                let target_tag = match sty {
                    Type::Option(_) if name == "Some" => 1,
                    Type::Result(_, _) if name == "Ok" => 0,
                    Type::Result(_, _) if name == "Err" => 1,
                    Type::Enum(ename) => self
                        .prog
                        .enums
                        .borrow()
                        .get(ename)
                        .and_then(|vs| vs.iter().position(|(vn, _)| vn == name))
                        .unwrap_or(0) as i64,
                    _ => -1,
                };
                let tid = self.assign_to_new_local(Rvalue::EnumTag(s_op.clone()), Type::Int);
                let cid = self.assign_to_new_local(
                    Rvalue::Binary {
                        op: BinaryOp::Eq,
                        left: Operand::Copy(tid),
                        right: Operand::Int(target_tag),
                        ty: Type::Bool,
                    },
                    Type::Bool,
                );
                Operand::Copy(cid)
            }
        }
    }

    fn lower_pattern_bindings(&mut self, s_op: &Operand, sty: &Type, pat: &Pattern) {
        match pat {
            Pattern::Ident(name, _) => {
                let is_unit = match sty {
                    Type::Option(_) => name == "None",
                    Type::Enum(ename) => self
                        .prog
                        .enums
                        .borrow()
                        .get(ename)
                        .is_some_and(|vs| vs.iter().any(|(vn, ps)| vn == name && ps.is_empty())),
                    _ => false,
                };
                if !is_unit {
                    let id = self.alloc_local(Some(name.clone()), sty.clone());
                    self.push_stmt(MirStmt::Assign(id, Rvalue::Use(s_op.clone())));
                    self.define_var(name.clone(), id, sty.clone(), false);
                }
            }
            Pattern::Variant { name, args, .. } => match sty {
                Type::Option(inner) if name == "Some" => {
                    if let Some(Pattern::Ident(bname, _)) = args.first() {
                        let id = self.assign_to_new_local(
                            Rvalue::OptionVal(s_op.clone()),
                            (**inner).clone(),
                        );
                        self.define_var(bname.clone(), id, (**inner).clone(), false);
                    }
                }
                Type::Result(ok, _) if name == "Ok" => {
                    if let Some(Pattern::Ident(bname, _)) = args.first() {
                        let id = self
                            .assign_to_new_local(Rvalue::ResultOkVal(s_op.clone()), (**ok).clone());
                        self.define_var(bname.clone(), id, (**ok).clone(), false);
                    }
                }
                Type::Result(_, err) if name == "Err" => {
                    if let Some(Pattern::Ident(bname, _)) = args.first() {
                        let id = self.assign_to_new_local(
                            Rvalue::ResultErrVal(s_op.clone()),
                            (**err).clone(),
                        );
                        self.define_var(bname.clone(), id, (**err).clone(), false);
                    }
                }
                Type::Enum(ename) => {
                    if let Some(ps) = self
                        .prog
                        .enums
                        .borrow()
                        .get(ename)
                        .and_then(|vs| vs.iter().find(|(vn, _)| vn == name))
                        .map(|(_, ps)| ps.clone())
                    {
                        for (i, (sub_pat, pty)) in args.iter().zip(ps.iter()).enumerate() {
                            if let Pattern::Ident(bname, _) = sub_pat {
                                let id = self.assign_to_new_local(
                                    Rvalue::VariantPayload {
                                        base: s_op.clone(),
                                        enum_name: ename.clone(),
                                        variant: name.clone(),
                                        index: i,
                                    },
                                    pty.clone(),
                                );
                                self.define_var(bname.clone(), id, pty.clone(), false);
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

fn has_type_param(ty: &Type) -> bool {
    match ty {
        Type::Param(_) => true,
        Type::List(t) | Type::Option(t) => has_type_param(t),
        Type::Result(o, e) | Type::Map(o, e) => has_type_param(o) || has_type_param(e),
        Type::GenericStruct(_, a) | Type::GenericEnum(_, a) => a.iter().any(has_type_param),
        _ => false,
    }
}

impl<'a> FnLowerer<'a> {
    fn infer_call_subst(&self, pat: &Type, actual: &Type, subst: &mut HashMap<String, Type>) {
        match (pat, actual) {
            (Type::Param(p), _) => {
                subst.entry(p.clone()).or_insert_with(|| actual.clone());
            }
            (Type::List(p), Type::List(a)) | (Type::Option(p), Type::Option(a)) => {
                self.infer_call_subst(p, a, subst);
            }
            (Type::Result(po, pe), Type::Result(ao, ae))
            | (Type::Map(po, pe), Type::Map(ao, ae)) => {
                self.infer_call_subst(po, ao, subst);
                self.infer_call_subst(pe, ae, subst);
            }
            (Type::GenericStruct(gn, pa), Type::Struct(mangled)) => {
                if let Some((orig, aa)) = self.prog.struct_inst_args.borrow().get(mangled) {
                    if orig == gn {
                        for (p, a) in pa.iter().zip(aa.iter()) {
                            self.infer_call_subst(p, a, subst);
                        }
                    }
                }
            }
            (Type::GenericEnum(gn, pa), Type::Enum(mangled)) => {
                if let Some((orig, aa)) = self.prog.enum_inst_args.borrow().get(mangled) {
                    if orig == gn {
                        for (p, a) in pa.iter().zip(aa.iter()) {
                            self.infer_call_subst(p, a, subst);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn mangle_type_arg(ty: &Type) -> String {
    match ty {
        Type::Int => "Int".to_string(),
        Type::Float => "Float".to_string(),
        Type::Bool => "Bool".to_string(),
        Type::String => "String".to_string(),
        Type::Unit => "Unit".to_string(),
        Type::List(t) => format!("List_{}", mangle_type_arg(t)),
        Type::Map(k, v) => format!("Map_{}_{}", mangle_type_arg(k), mangle_type_arg(v)),
        Type::Set(t) => format!("Set_{}", mangle_type_arg(t)),
        Type::Task(t) => format!("Task_{}", mangle_type_arg(t)),
        Type::Channel(t) => format!("Channel_{}", mangle_type_arg(t)),
        Type::TcpListener => "TcpListener".to_string(),
        Type::TcpStream => "TcpStream".to_string(),
        Type::Option(t) => format!("Option_{}", mangle_type_arg(t)),
        Type::Result(o, e) => format!("Result_{}_{}", mangle_type_arg(o), mangle_type_arg(e)),
        Type::Struct(n) | Type::Enum(n) | Type::Param(n) => n.clone(),
        Type::GenericStruct(n, a) | Type::GenericEnum(n, a) => mangle_inst(n, a),
        Type::Unknown | Type::Fn(_, _) => "Unknown".to_string(),
    }
}

fn mangle_inst(name: &str, args: &[Type]) -> String {
    let parts: Vec<String> = args.iter().map(mangle_type_arg).collect();
    format!("{name}__{}", parts.join("_"))
}

fn subst_type(ty: &Type, subst: &HashMap<String, Type>) -> Type {
    match ty {
        Type::Param(p) => subst.get(p).cloned().unwrap_or(Type::Unknown),
        Type::List(t) => Type::List(Box::new(subst_type(t, subst))),
        Type::Map(k, v) => Type::Map(
            Box::new(subst_type(k, subst)),
            Box::new(subst_type(v, subst)),
        ),
        Type::Option(t) => Type::Option(Box::new(subst_type(t, subst))),
        Type::Result(o, e) => Type::Result(
            Box::new(subst_type(o, subst)),
            Box::new(subst_type(e, subst)),
        ),
        other => other.clone(),
    }
}

fn infer_subst_mir(pat: &Type, actual: &Type, subst: &mut HashMap<String, Type>) {
    match (pat, actual) {
        (Type::Param(p), _) => {
            subst.entry(p.clone()).or_insert_with(|| actual.clone());
        }
        (Type::List(p), Type::List(a)) | (Type::Option(p), Type::Option(a)) => {
            infer_subst_mir(p, a, subst);
        }
        (Type::Result(po, pe), Type::Result(ao, ae)) | (Type::Map(po, pe), Type::Map(ao, ae)) => {
            infer_subst_mir(po, ao, subst);
            infer_subst_mir(pe, ae, subst);
        }
        (Type::Fn(pp, pr), Type::Fn(ap, ar)) => {
            for (p, a) in pp.iter().zip(ap.iter()) {
                infer_subst_mir(p, a, subst);
            }
            infer_subst_mir(pr, ar, subst);
        }
        _ => {}
    }
}

fn collect_free_vars_expr(
    expr: &Expr,
    bound: &mut HashSet<String>,
    seen: &mut HashSet<String>,
    out: &mut Vec<String>,
) {
    match expr {
        Expr::Int(_, _) | Expr::Float(_, _) | Expr::Bool(_, _) => {}
        Expr::Ident(name, _) => {
            if !bound.contains(name) && seen.insert(name.clone()) {
                out.push(name.clone());
            }
        }
        Expr::String(parts, _) => {
            for p in parts {
                if let ExprStringPart::Expr(e) = p {
                    collect_free_vars_expr(e, bound, seen, out);
                }
            }
        }
        Expr::List(items, _) => {
            for item in items {
                collect_free_vars_expr(item, bound, seen, out);
            }
        }
        Expr::Unary { expr, .. } | Expr::Try { expr, .. } | Expr::Field { base: expr, .. } => {
            collect_free_vars_expr(expr, bound, seen, out);
        }
        Expr::Binary { left, right, .. }
        | Expr::Index {
            base: left,
            index: right,
            ..
        } => {
            collect_free_vars_expr(left, bound, seen, out);
            collect_free_vars_expr(right, bound, seen, out);
        }
        Expr::Call { callee, args, .. } => {
            collect_free_vars_expr(callee, bound, seen, out);
            for a in args {
                collect_free_vars_expr(a, bound, seen, out);
            }
        }
        Expr::If {
            cond,
            then_branch,
            else_branch,
            ..
        } => {
            collect_free_vars_expr(cond, bound, seen, out);
            collect_free_vars_block(then_branch, bound, seen, out);
            if let Some(eb) = else_branch {
                collect_free_vars_expr(eb, bound, seen, out);
            }
        }
        Expr::Block(b) => collect_free_vars_block(b, bound, seen, out),
        Expr::StructLit { fields, .. } => {
            for (_, v) in fields {
                collect_free_vars_expr(v, bound, seen, out);
            }
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            collect_free_vars_expr(scrutinee, bound, seen, out);
            for arm in arms {
                let mut inner_bound = bound.clone();
                collect_pat_bindings(&arm.pattern, &mut inner_bound);
                if let Some(g) = &arm.guard {
                    collect_free_vars_expr(g, &mut inner_bound, seen, out);
                }
                collect_free_vars_expr(&arm.body, &mut inner_bound, seen, out);
            }
        }
        Expr::Lambda { params, body, .. } => {
            let mut inner_bound = bound.clone();
            for p in params {
                inner_bound.insert(p.name.clone());
            }
            collect_free_vars_expr(body, &mut inner_bound, seen, out);
        }
    }
}

fn collect_free_vars_block(
    block: &Block,
    bound: &HashSet<String>,
    seen: &mut HashSet<String>,
    out: &mut Vec<String>,
) {
    let mut inner_bound = bound.clone();
    for s in &block.stmts {
        collect_free_vars_stmt(s, &mut inner_bound, seen, out);
    }
    if let Some(t) = &block.tail {
        collect_free_vars_expr(t, &mut inner_bound, seen, out);
    }
}

fn collect_free_vars_stmt(
    stmt: &Stmt,
    bound: &mut HashSet<String>,
    seen: &mut HashSet<String>,
    out: &mut Vec<String>,
) {
    match stmt {
        Stmt::Let { name, value, .. } => {
            collect_free_vars_expr(value, bound, seen, out);
            bound.insert(name.clone());
        }
        Stmt::LetStruct { fields, value, .. } => {
            collect_free_vars_expr(value, bound, seen, out);
            for f in fields {
                bound.insert(f.clone());
            }
        }
        Stmt::Assign { name, value, .. } => {
            if !bound.contains(name) && seen.insert(name.clone()) {
                out.push(name.clone());
            }
            collect_free_vars_expr(value, bound, seen, out);
        }
        Stmt::Return { value: Some(e), .. } | Stmt::Defer(e) | Stmt::Expr(e) => {
            collect_free_vars_expr(e, bound, seen, out);
        }
        Stmt::Return { value: None, .. } | Stmt::Break(_) | Stmt::Continue(_) => {}
        Stmt::While { cond, body, .. } => {
            collect_free_vars_expr(cond, bound, seen, out);
            collect_free_vars_block(body, bound, seen, out);
        }
        Stmt::Loop { body, .. } => collect_free_vars_block(body, bound, seen, out),
        Stmt::For {
            var, iter, body, ..
        } => {
            match iter {
                ForIter::Range { start, end } => {
                    collect_free_vars_expr(start, bound, seen, out);
                    collect_free_vars_expr(end, bound, seen, out);
                }
                ForIter::Expr(it) => {
                    collect_free_vars_expr(it, bound, seen, out);
                }
            }
            let mut inner_bound = bound.clone();
            inner_bound.insert(var.clone());
            collect_free_vars_block(body, &inner_bound, seen, out);
        }
    }
}

fn collect_pat_bindings(pat: &Pattern, bound: &mut HashSet<String>) {
    match pat {
        Pattern::Ident(n, _) => {
            bound.insert(n.clone());
        }
        Pattern::Variant { args, .. } => {
            for a in args {
                collect_pat_bindings(a, bound);
            }
        }
        Pattern::Wildcard(_) | Pattern::Int(_, _) | Pattern::Bool(_, _) | Pattern::String(_, _) => {
        }
    }
}
