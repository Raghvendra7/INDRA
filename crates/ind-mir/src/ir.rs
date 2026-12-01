//! Mid-level IR (MIR) definitions for IND-RA Core 0.

use std::collections::HashMap;

use ind_syntax::ast::{BinaryOp, UnaryOp};
use ind_types::Type;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LocalId(pub usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BlockId(pub usize);

#[derive(Debug, Clone)]
pub struct MirLocal {
    pub id: LocalId,
    pub name: Option<String>,
    pub ty: Type,
}

#[derive(Debug, Clone)]
pub enum Operand {
    Copy(LocalId),
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(String),
    Unit,
}

#[derive(Debug, Clone)]
pub enum MirStrPart {
    Text(String),
    Val(Operand, Type),
}

#[derive(Debug, Clone)]
pub enum Rvalue {
    Use(Operand),
    Unary(UnaryOp, Operand, Type),
    Binary {
        op: BinaryOp,
        left: Operand,
        right: Operand,
        ty: Type,
    },
    StructLit {
        name: String,
        fields: Vec<(String, Operand)>,
    },
    Field {
        base: Operand,
        struct_name: String,
        field: String,
    },
    EnumVariant {
        enum_name: String,
        variant: String,
        payload: Vec<Operand>,
    },
    OptionSome(Operand, Type),
    OptionNone(Type),
    ResultOk {
        val: Operand,
        res_ty: Type,
    },
    ResultErr {
        val: Operand,
        res_ty: Type,
    },
    ListNew {
        elem_ty: Type,
        items: Vec<Operand>,
    },
    ListIndex {
        base: Operand,
        index: Operand,
    },
    ListLen(Operand),
    MapNew {
        key_ty: Type,
        val_ty: Type,
    },
    MapGet {
        base: Operand,
        key: Operand,
        val_ty: Type,
    },
    MapContains {
        base: Operand,
        key: Operand,
    },
    MapLen(Operand),
    MapKeys {
        base: Operand,
        key_ty: Type,
    },
    StringLen(Operand),
    StringLines(Operand),
    StringTrim(Operand),
    StringSplit {
        base: Operand,
        sep: Operand,
    },
    StringStartsWith {
        base: Operand,
        prefix: Operand,
    },
    StringEndsWith {
        base: Operand,
        suffix: Operand,
    },
    StringReplace {
        base: Operand,
        from: Operand,
        to: Operand,
    },
    StringContains {
        base: Operand,
        sub: Operand,
    },
    StringToUpper(Operand),
    StringToLower(Operand),
    StringChars(Operand),
    StringSubstring {
        base: Operand,
        start: Operand,
        end: Operand,
    },
    StringIndexOf {
        base: Operand,
        sub: Operand,
    },
    StringRepeat {
        base: Operand,
        count: Operand,
    },
    ListJoin {
        base: Operand,
        sep: Operand,
    },
    ListReverse {
        base: Operand,
        elem_ty: Type,
    },
    ListSort {
        base: Operand,
        elem_ty: Type,
    },
    ListSlice {
        base: Operand,
        start: Operand,
        end: Operand,
        elem_ty: Type,
    },
    StringInterp(Vec<MirStrPart>),
    EnumTag(Operand),
    VariantPayload {
        base: Operand,
        enum_name: String,
        variant: String,
        index: usize,
    },
    OptionVal(Operand),
    ResultOkVal(Operand),
    ResultErrVal(Operand),
    MakeClosure {
        func: String,
        captures: Vec<(Operand, Type)>,
    },
    Spawn {
        func: Operand,
        ret_ty: Type,
    },
    TaskJoin {
        task: Operand,
        ret_ty: Type,
    },
    ChannelNew(Type),
    ChannelRecv {
        ch: Operand,
        elem_ty: Type,
    },
    SetNew(Type),
    SetContains {
        base: Operand,
        item: Operand,
    },
    SetRemove {
        base: Operand,
        item: Operand,
    },
    SetLen(Operand),
    SetToList {
        base: Operand,
        elem_ty: Type,
    },
}

#[derive(Debug, Clone)]
pub enum MirStmt {
    Assign(LocalId, Rvalue),
    Call {
        dst: Option<LocalId>,
        callee: String,
        args: Vec<Operand>,
    },
    CallClosure {
        dst: Option<LocalId>,
        callee: Operand,
        args: Vec<(Operand, Type)>,
        ret_ty: Type,
    },
    ListPush {
        list: Operand,
        item: Operand,
    },
    MapSet {
        map: Operand,
        key: Operand,
        val: Operand,
    },
    ChannelSend {
        ch: Operand,
        val: Operand,
        elem_ty: Type,
    },
    SetInsert {
        set: Operand,
        item: Operand,
    },
    Print(Operand, Type),
    Panic(Operand),
    Retain(LocalId),
    Release(LocalId),
}

#[derive(Debug, Clone)]
pub enum Terminator {
    Goto(BlockId),
    Branch {
        cond: Operand,
        then_bb: BlockId,
        else_bb: BlockId,
    },
    Return(Option<Operand>),
    Unreachable,
}

#[derive(Debug, Clone)]
pub struct BasicBlock {
    pub id: BlockId,
    pub stmts: Vec<MirStmt>,
    pub stmt_lines: Vec<usize>,
    pub term: Terminator,
}

#[derive(Debug, Clone)]
pub struct MirFn {
    pub name: String,
    pub params: Vec<(LocalId, Type)>,
    pub capture_count: usize,
    pub ret: Type,
    pub locals: Vec<MirLocal>,
    pub blocks: Vec<BasicBlock>,
}

#[derive(Debug, Clone)]
pub struct MirProgram {
    pub structs: HashMap<String, Vec<(String, Type)>>,
    pub enums: HashMap<String, Vec<(String, Vec<Type>)>>,
    pub functions: Vec<MirFn>,
}

pub fn is_refcounted(ty: &Type) -> bool {
    matches!(
        ty,
        Type::String
            | Type::List(_)
            | Type::Map(_, _)
            | Type::Set(_)
            | Type::Fn(_, _)
            | Type::Task(_)
            | Type::Channel(_)
            | Type::TcpListener
            | Type::TcpStream
    )
}
