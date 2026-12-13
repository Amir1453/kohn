use crate::Symbol;
use crate::span::{Span, Spanned};
use crate::types::{Promise, Ty};

use thin_vec::ThinVec;

/// Represents the overall program structure for one compilation unit.
pub struct Program(pub Vec<Declaration>);

/// In general, at the high level we basically only have declarations.
pub enum Declaration {
    /// This represents a global variable declaration.
    Variable(Box<Variable>),
    // /// This represents a structure declaration.
    // Structure(Box<Variable>),
    /// This represents a procedure declaration.
    Proc(Box<ProcDecl>),
}

pub struct Variable {
    pub names: ThinVec<Ident>,
    pub values: ThinVec<Box<Expression>>,
    pub ty: Spanned<Ty>,
    pub span: Span,
}

/// Represents a structure declaration..
pub struct Structure {
    /// The name of the structure.
    pub name: Ident,
    /// The span of the structure declaration.
    pub span: Span,
    /// The fields of the declaration.
    /// An empty vector represents no fields.
    pub fields: ThinVec<FieldDef>,
}

/// Represents a field of a struct.
pub struct FieldDef {
    pub name: Ident,
    pub span: Span,
    pub ty: Spanned<Ty>,
}

pub struct ProcDecl {
    pub proc_name: Ident,
    pub proc_args: Option<ThinVec<(Ident, Spanned<Ty>)>>,
    pub return_type: Option<Spanned<Ty>>,
    pub block: Box<Block>,
    pub span: Span,
}

/// An interned name and the span of this occurrence in the source.
#[derive(Clone, Copy, Debug)]
pub struct Ident {
    pub name: Symbol,
    pub span: Span,
}

pub struct Block {
    pub statements: ThinVec<Statement>,
    pub span: Span,
}

pub struct Statement {
    pub kind: StatementKind,
    pub span: Span,
}

pub enum StatementKind {
    Variable(Box<Variable>),

    Block(Box<Block>),

    Assignment {
        target: Box<Expression>,
        value: Box<Expression>,
    },

    Eval(Box<Expression>),

    Return(Option<Box<Expression>>),

    If {
        condition: Box<Expression>,
        then_block: Box<Block>,
        else_branch: Option<Box<Statement>>,
    },

    While {
        condition: Box<Expression>,
        block: Box<Block>,
    },

    Jump(JumpState),
}

pub struct Expression {
    pub kind: ExpressionKind,
    pub span: Span,
    pub ty: Promise<Ty>,
}

pub enum ExpressionKind {
    Variable(Ident),
    Number(i64),
    Bool(bool),

    BinaryOperation {
        lhs: Box<Expression>,
        operator: BinOp,
        rhs: Box<Expression>,
    },

    UnaryOperation {
        operator: UnOp,
        value: Box<Expression>,
    },

    ProcCall {
        proc_name: Ident,
        proc_args: Option<ThinVec<Box<Expression>>>,
    },
}

impl Expression {
    /// Gets the [`Ty`] of the Expression.
    pub fn get_type(&self) -> Ty {
        self.ty.unwrap_or(Ty::PROMISED)
    }

    /// Whether we are in *T, where T is shared.
    /// For example, &mut *T is not allowed, since T is behind a shared reference.
    /// Similarly, *r = x is not allowed, where r is shared as well.
    pub fn is_shared_deref(&self) -> bool {
        matches!(
            &self.kind,
            ExpressionKind::UnaryOperation {
                operator: UnOp::Deref,
                value,
            } if !value.get_type().is_mut()
        )
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
#[allow(clippy::upper_case_acronyms)]
pub enum BinOp {
    Plus,
    Minus,
    Star,
    Slash,
    Mod,

    Pipe,
    Caret,
    Ampersand,
    LShift,
    RShift,

    Equal,
    NEqual,
    L,
    LTE,
    G,
    GTE,
    LAnd,
    LOr,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum UnOp {
    Neg,
    Tilde,
    LNot,
    Ref,
    MutRef,
    Deref,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum JumpState {
    Break,
    Continue,
}
