use thin_vec::ThinVec;

use crate::frontend::ast::Ident;
use crate::span::Span;
use crate::types::Ty;

crate::index::index_type!(DefId);

/// A global definition, such as a Constant, Function, or a Struct.
/// We call this definition and not declaration, since it is literally that.
pub struct GlobalDef {
    /// The identifier of the definition.
    pub ident: Ident,
    /// The kind of the definition.
    pub kind: GlobalDefKind,
    /// Span of the whole definition.
    pub span: Span,
}

/// The global definition kind.
pub enum GlobalDefKind {
    /// A global definition of the constant form.
    Const {
        /// Type of the constant.
        ty: Ty,
        /// Span of the type of the constant.
        ty_span: Span,
    },

    /// A global definition of the function form.
    Fn {
        /// The list of the parameters of the function.
        params: ThinVec<TypedBinding>,
        /// The return type of the function.
        return_ty: Ty,
        /// The span of the return type of the function.
        return_span: Option<Span>,
    },

    /// A global definition of the struct form.
    Struct {
        /// The list of the fields of the struct.
        fields: ThinVec<TypedBinding>,
    },
}

/// A parameter of the form ident: Ty.
/// Stores the individual spans of ident and ty.
/// Total span is computed on demand.
pub struct TypedBinding {
    /// Identifier of the parameter.
    pub ident: Ident,
    /// Type of the parameter.
    pub ty: Ty,
    /// Span of the type of the parameter.
    pub ty_span: Span,
}
