#![allow(clippy::upper_case_acronyms)]

use std::fmt;
use std::ops::{Add, Deref, DerefMut};

use typed_index_collections::TiVec as IndexVec;

use crate::Symbol;
use crate::frontend::ast::{self, Ident};
use crate::ir::BasicBlocks;
use crate::span::Span;
use crate::types::Ty;

/// Kohnard Intermediate Representation Interim Edition
/// Represents an entire compilation unit.
#[derive(Clone)]
pub struct Kirie(pub Vec<Declaration>);

/// Represents top level declarations in a compilation unit.
#[derive(Clone)]
pub struct Declaration {
    /// The declaration kind.
    pub kind: DeclKind,
    /// Span of the whole declaration.
    pub span: Span,
}

/// Represents the possible declarations.
#[derive(Clone)]
pub enum DeclKind {
    /// A const variable declaration.
    Const(ConstDecl),

    /// A function declaration.
    Fn(FnDecl),
}

/// Const variables have no memory, and are instead inlined at each access.
#[derive(Clone, Hash, PartialEq)]
pub struct ConstDecl {
    /// Name of the const variable.
    pub name: Symbol,
    /// The constant value, for now only i64.
    pub value: i64,
}

/// Represents function declarations.
#[derive(Clone)]
pub struct FnDecl {
    /// Name of the function.
    pub name: Symbol,
    /// Number of arguments the function has.
    pub arg_count: u32,
    /// The locals used in the function body.
    pub locals: IndexVec<LocalId, LocalDecl>,
    /// CFG of the instructions.
    pub instructions: BasicBlocks,
}

crate::index::index_type!(LocalId);

impl LocalId {
    /// Local ID for the return value.
    pub const RET: Self = Self::new(0);
    /// Local ID for first argument.
    pub const ARG_1: Self = Self::new(1);
    /// Local ID for second argument.
    pub const ARG_2: Self = Self::new(2);
    /// Local ID for third argument.
    pub const ARG_3: Self = Self::new(3);
    /// Local ID for fourth argument.
    pub const ARG_4: Self = Self::new(4);
    /// Local ID for fifth argument.
    pub const ARG_5: Self = Self::new(5);
    /// Local ID for sixth argument.
    pub const ARG_6: Self = Self::new(6);
}

/// Represents local declarations.
/// 0 => Function return value
/// 1..arg_count => Function arguments
/// The rest are either user variables or temporaries.
// #[derive(Clone, Hash, PartialEq)]
#[derive(Clone)]
pub struct LocalDecl {
    /// Temporaries are nameless, while user variables have identifiers.
    pub ident: Option<Ident>,
    /// Type of the declaration.
    pub ty: Ty,
}

/// Represents a "place" in memory.
/// In our case, it would be the stack.
#[derive(Copy, Clone, Hash, PartialEq)]
pub enum Place {
    /// Storage of a local varible.
    Local(LocalId),
    /// Storage reached via a pointer.
    Deref(LocalId),
}

crate::index::index_type!(InstIdx);

/// Represents a sequence of instructions.
pub type InstBlock = IndexVec<InstIdx, Inst>;

#[derive(Copy, Clone, Default)]
pub struct Inst {
    pub kind: InstKind,
    pub span: Span,
}

/// Represents instruction kinds in kirie.
#[derive(Copy, Clone, Hash, PartialEq, Default)]
pub enum InstKind {
    /// Represents initializing a local with a constant.
    Const {
        /// Local to initialize.
        destination: LocalId,
        /// The constant.
        constant: i64,
    },

    // Actually, in the context of Kirie, there is no 'move' semantics,
    // so it does not make much sense to seperate Copy, Load and Store,
    // since they all actually copy when Place is directly a Local.
    //
    // A cleaner unification would be Copy(Place, Place).
    // This would not change much, and is probably not good since for now
    // Kirie is basically a TAC IR.
    /// Copies from one local to another.
    /// TODO: Should be deprecated in favor of Store.
    Copi {
        /// Local that gets copied to.
        destination: LocalId,
        /// Local that gets copied from.
        source: LocalId,
    },

    /// Loads from a place in memory to a local.
    Load { destination: LocalId, source: Place },

    /// Stores from a local to a place in memory.
    Store { destination: Place, source: LocalId },

    /// Represents a mutable or shared borrow.
    Borrow {
        /// The kind of borrow, Mutable or Shared.
        kind: BorrowKind,
        /// Local that stores the borrow.
        destination: LocalId,
        /// The place to borrow from.
        source: Place,
    },

    /// Denotes that the local's storage is live.
    /// It does not mean however that it is initialized.
    StorageLive(LocalId),

    /// Denotes that the local's store is dead.
    StorageDead(LocalId),

    /// Represents a label declaration.
    LabelDecl(Label),

    /// Represents a direct jump, i.e. goto.
    UnconditionalJump(Label),

    /// Represents a jump that is conditioned.
    ConditionalJump {
        /// Represents the jump kind.
        opcode: JumpOpcode,
        /// The local that stores the condition.
        condition: LocalId,
        /// The label we are going to jump to.
        destination: Label,
    },

    /// A unary operation on a single local.
    UnaryOperation {
        /// The operation opcode.
        opcode: UnOp,
        /// What the operation operates on.
        operand: LocalId,
        /// Local to store the result in.
        result: LocalId,
    },

    /// A binary operation on two locals.
    BinaryOperation {
        /// The operation opcode.
        opcode: BinOp,
        /// Left hand side local.
        lhs: LocalId,
        /// Right hand side local.
        rhs: LocalId,
        /// Local to store the result in.
        result: LocalId,
    },

    /// Represents pinning a local to a function parameter.
    Parameter {
        /// Which parameter to pass the local to.
        nth_param: usize,
        /// Which local is being passed.
        source_temp: LocalId,
    },

    /// Represents a call to a function.
    ProcCall {
        /// Name of the function that is being called.
        proc_name: Symbol,
        /// Number of arguments that the function is taking.
        arg_count: usize,
        /// The local that stores the return value of the function.
        result: LocalId,
    },

    /// Represents a return from a function.
    /// Could return a local variable.
    Return(Option<LocalId>),

    /// Represents a no op instruction.
    /// Should have no effect on anything.
    #[default]
    Nop,
}

#[derive(Copy, Clone, PartialEq, Hash, Eq)]
pub struct Label(pub u32);

impl Label {
    pub fn add(self, v: u32) -> Self {
        Self(self.0.add(v))
    }
}

#[derive(Copy, Clone, PartialEq, Hash, Eq)]
pub enum BorrowKind {
    Mutable,
    Shared,
}

impl BorrowKind {
    pub const fn description(self) -> &'static str {
        match self {
            BorrowKind::Mutable => "mutable",
            BorrowKind::Shared => "immutable",
        }
    }
}

#[derive(Copy, Clone, Hash, PartialEq)]
pub enum JumpOpcode {
    JZ,
    JNZ,
    JL,
    JNL,
    JLE,
    JNLE,
}

#[derive(Copy, Clone, Hash, PartialEq)]
pub enum UnOp {
    NEG,
    NOT,
}

#[derive(Copy, Clone, Hash, PartialEq)]
pub enum BinOp {
    ADD,
    SUB,
    MUL,
    DIV,
    MOD,

    AND,
    OR,
    XOR,
    SHL,
    SHR,
}

impl Kirie {
    #[must_use]
    #[inline(always)]
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    pub fn extend(&mut self, other: Self) {
        self.0.extend(other.0);
    }
}

impl Deref for Kirie {
    type Target = Vec<Declaration>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for Kirie {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl fmt::Display for Kirie {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for decl in &self.0 {
            write!(f, "{}", decl)?;
        }
        write!(f, "")
    }
}

impl fmt::Display for Declaration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.kind {
            DeclKind::Const(decl) => write!(f, "{}", decl),
            DeclKind::Fn(decl) => write!(f, "{}", decl),
        }
    }
}

impl ConstDecl {
    #[must_use]
    #[inline(always)]
    pub const fn new(name: Symbol, value: i64) -> Self {
        Self { name, value }
    }
}

impl fmt::Display for ConstDecl {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        writeln!(f, "const @{} = {};", self.name, self.value)
    }
}

impl FnDecl {
    #[must_use]
    #[inline(always)]
    pub const fn new(
        name: Symbol,
        arg_count: u32,
        locals: IndexVec<LocalId, LocalDecl>,
        instructions: BasicBlocks,
    ) -> Self {
        Self {
            name,
            arg_count,
            locals,
            instructions,
        }
    }
}

impl fmt::Display for FnDecl {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self.arg_count {
            count if count > 0 => {
                let names: Vec<String> = (1..=count)
                    .map(|local| LocalId::new(local).to_string())
                    .collect();
                writeln!(f, "define @{}({}):", self.name, names.join(", "))?;
            }
            _ => writeln!(f, "define @{}():", self.name)?,
        }

        for (id, decl) in self.locals.iter().enumerate() {
            writeln!(f, "   _{}: {}", id, decl.ty)?;
        }

        write!(f, "{}", self.instructions)
    }
}

impl InstKind {
    pub fn modifies_temp(&self, temp: &LocalId) -> bool {
        use InstKind::*;

        match &self {
            Const { destination, .. }
            | Copi { destination, .. }
            | Borrow { destination, .. }
            | Load { destination, .. }
            | Store {
                destination: Place::Local(destination),
                ..
            }
            | ProcCall {
                result: destination,
                ..
            } => destination == temp,

            UnaryOperation { result, .. } | BinaryOperation { result, .. } => result == temp,

            _ => false,
        }
    }

    /// Should this return Option<Terminator> instead ?
    /// But it cannot, since it Terminator is via BlockIdx.
    /// How about Option<Inst> then ?
    pub const fn is_terminator(&self) -> bool {
        use InstKind::*;

        matches!(
            self,
            UnconditionalJump(_) | ConditionalJump { .. } | Return(_)
        )
    }

    /// Returns the source local of an instruction that directly
    /// transfers a value between locals.
    pub const fn direct_copy_source(&self) -> Option<LocalId> {
        match *self {
            InstKind::Copi { source, .. }
            | InstKind::Load {
                source: Place::Local(source),
                ..
            }
            | InstKind::Store {
                destination: Place::Local(_),
                source,
            } => Some(source),

            _ => None,
        }
    }
}

impl fmt::Debug for Inst {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self)
    }
}

impl fmt::Display for Inst {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.kind)
    }
}

impl fmt::Debug for InstKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self)
    }
}

impl fmt::Display for InstKind {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        use InstKind::*;

        match &self {
            Const {
                destination,
                constant,
            } => write!(f, "{} = const {}", destination, constant),

            Copi {
                destination,
                source,
            } => write!(f, "{} = copy {}", destination, source),

            Borrow {
                kind,
                destination,
                source,
            } => match kind {
                BorrowKind::Shared => write!(f, "{} = &{}", destination, source),
                BorrowKind::Mutable => write!(f, "{} = &mut {}", destination, source),
            },

            Load {
                destination,
                source,
            } => write!(f, "{} = load {}", destination, source),

            Store {
                destination,
                source,
            } => write!(f, "store {} <- {}", destination, source),

            StorageLive(local) => write!(f, "StorageLive({})", local),

            StorageDead(local) => write!(f, "StorageDead({})", local),

            LabelDecl(label) => write!(f, "{}:", label),

            UnconditionalJump(label) => write!(f, "br label {}", label),

            ConditionalJump {
                opcode,
                condition,
                destination,
            } => write!(f, "{} {}, {}", opcode, condition, destination),

            UnaryOperation {
                opcode,
                operand,
                result,
            } => write!(f, "{} = {} {}", result, opcode, operand),

            BinaryOperation {
                opcode,
                lhs,
                rhs,
                result,
            } => write!(f, "{} = {} {}, {}", result, opcode, lhs, rhs),

            Parameter {
                nth_param,
                source_temp,
            } => write!(f, "param {}, {}", nth_param, source_temp),

            ProcCall {
                proc_name,
                arg_count,
                result,
            } => write!(f, "{} = call @{}, {}", result, proc_name, arg_count),

            Return(tactemp) => match tactemp {
                Some(temp) => write!(f, "ret {}", temp),
                None => write!(f, "ret void"),
            },

            Nop => write!(f, "nop;"),
        }
    }
}

impl fmt::Display for LocalId {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "_{}", u32::from(*self))
    }
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Local(local) => write!(f, "{}", local),
            Self::Deref(pointer) => write!(f, "*{}", pointer),
        }
    }
}

impl fmt::Display for Label {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, ".L{}", self.0)
    }
}

impl From<ast::BinOp> for JumpOpcode {
    fn from(value: ast::BinOp) -> Self {
        use JumpOpcode::*;
        use ast::BinOp::*;
        match value {
            Equal => JZ,
            NEqual => JNZ,
            L => JL,
            LTE => JLE,
            G => JNLE,
            GTE => JNL,
            _ => unreachable!(),
        }
    }
}

impl From<ast::UnOp> for UnOp {
    fn from(value: ast::UnOp) -> Self {
        use UnOp::*;
        use ast::UnOp::*;
        match value {
            Neg => NEG,
            Tilde => NOT,
            _ => unreachable!(),
        }
    }
}

impl From<ast::BinOp> for BinOp {
    fn from(value: ast::BinOp) -> Self {
        use BinOp::*;
        use ast::BinOp::*;
        match value {
            Plus => ADD,
            Minus => SUB,
            Star => MUL,
            Slash => DIV,
            Mod => MOD,
            Ampersand => AND,
            Pipe => OR,
            Caret => XOR,
            LShift => SHL,
            RShift => SHR,
            _ => unreachable!(),
        }
    }
}

impl fmt::Display for JumpOpcode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match self {
            Self::JZ => "jz",
            Self::JNZ => "jnz",
            Self::JL => "jl",
            Self::JNL => "jnl",
            Self::JLE => "jle",
            Self::JNLE => "jnle",
        };
        write!(f, "{}", s)
    }
}

impl fmt::Display for UnOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::NEG => "neg",
            Self::NOT => "not",
        };

        write!(f, "{}", s)
    }
}

impl fmt::Display for BinOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::ADD => "add",
            Self::SUB => "sub",
            Self::MUL => "mul",
            Self::DIV => "div",
            Self::MOD => "mod",
            Self::AND => "and",
            Self::OR => "or",
            Self::XOR => "xor",
            Self::SHL => "shl",
            Self::SHR => "shr",
        };

        write!(f, "{}", s)
    }
}
