use hashbrown::{HashMap, hash_map::Entry};
use thin_vec::ThinVec;
use typed_index_collections::TiVec as IndexVec;

use crate::frontend::ast::{self, ExpressionKind, Ident};
use crate::span::Span;
use crate::symbol::Symbol;
use crate::types::Ty;

crate::index::index_type!(DefId);

/// Global definitions in insertion order, indexed by name and definition ID.
#[derive(Default)]
pub struct GlobalDefs {
    defs: IndexVec<DefId, GlobalDef>,
    names: HashMap<Symbol, DefId>,
}

impl GlobalDefs {
    #[inline]
    pub fn new() -> Self {
        Self::default()
    }

    /// Walk through the AST to collect variable and function declarations.
    pub fn walk_program(&mut self, program: &ast::Program) -> Result<(), DuplicateDefinition> {
        for decl in &program.0 {
            let def = match decl {
                ast::Declaration::Variable(var) => GlobalDef::from_variable(var),
                ast::Declaration::Proc(proc) => GlobalDef::from_proc(proc),
            };

            self.insert(def)?;
        }

        Ok(())
    }

    /// Assigns a fresh ID on success. A duplicate leaves the table unchanged.
    pub fn insert(&mut self, def: GlobalDef) -> Result<DefId, DuplicateDefinition> {
        match self.names.entry(def.ident.name) {
            Entry::Vacant(entry) => {
                let id = self.defs.push_and_get_key(def);
                entry.insert(id);
                Ok(id)
            }

            Entry::Occupied(entry) => Err(DuplicateDefinition {
                original: self.defs[*entry.get()].ident,
                duplicate: def.ident,
            }),
        }
    }

    #[inline]
    pub fn resolve(&self, name: Symbol) -> Option<DefId> {
        self.names.get(&name).copied()
    }

    #[inline]
    pub fn get(&self, id: DefId) -> Option<&GlobalDef> {
        self.defs.get(id)
    }

    #[inline]
    pub fn lookup(&self, name: Symbol) -> Option<&GlobalDef> {
        self.resolve(name).map(|id| &self.defs[id])
    }

    #[inline]
    pub fn contains(&self, name: Symbol) -> bool {
        self.names.contains_key(&name)
    }

    pub fn const_ty(&self, name: Symbol) -> Option<Ty> {
        match self.lookup(name)?.kind {
            GlobalDefKind::Const { ty, .. } => Some(ty),
            _ => None,
        }
    }

    pub fn fn_sig(&self, name: Symbol) -> Option<(&[TypedBinding], Ty)> {
        match &self.lookup(name)?.kind {
            GlobalDefKind::Fn {
                params, return_ty, ..
            } => Some((params, *return_ty)),
            _ => None,
        }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.defs.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.defs.is_empty()
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = &GlobalDef> {
        self.defs.iter()
    }

    pub fn iter_enumerated(&self) -> impl ExactSizeIterator<Item = (DefId, &GlobalDef)> {
        self.defs.iter_enumerated()
    }
}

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

impl GlobalDef {
    /// Construct a GlobalDef from a variable.
    pub fn from_variable(var: &ast::Variable) -> Self {
        Self {
            ident: var.ident,
            kind: GlobalDefKind::Const {
                ty: var.ty.spanned,
                ty_span: var.ty.span,
            },
            span: var.span,
        }
    }

    /// Construct a GlobalDef from a function.
    pub fn from_proc(proc: &ast::ProcDecl) -> Self {
        let params = proc
            .proc_args
            .iter()
            .flatten()
            .map(|(ident, ty)| TypedBinding {
                ident: *ident,
                ty: ty.spanned,
                ty_span: ty.span,
            })
            .collect();

        Self {
            ident: proc.proc_name,
            kind: GlobalDefKind::Fn {
                params,
                return_ty: proc.return_type.map_or(Ty::VOID, |ty| ty.spanned),
                return_span: proc.return_type.map(|ty| ty.span),
            },
            span: proc.span,
        }
    }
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

#[derive(Default)]
pub struct Consts {
    map: HashMap<DefId, i64>,
}

impl Consts {
    #[inline]
    pub fn new() -> Self {
        Self::default()
    }

    #[inline]
    pub fn get(&self, id: DefId) -> Option<i64> {
        self.map.get(&id).copied()
    }

    /// Walk through the AST to collect constant values.
    pub fn walk_program(&mut self, program: &ast::Program, defs: &GlobalDefs) {
        for decl in &program.0 {
            let ast::Declaration::Variable(var) = decl else {
                continue;
            };

            let Some(def) = defs.resolve(var.ident.name) else {
                continue;
            };

            let value = match var.value.kind {
                ExpressionKind::Number(value) => value,
                ExpressionKind::Bool(value) => value.into(),
                _ => continue,
            };

            self.map.insert(def, value);
        }
    }
}

/// Both identifier spans are available for the duplicate definition diagnostic.
#[derive(Debug, thiserror::Error)]
#[error("duplicate global declaration: {}", .duplicate.name)]
pub struct DuplicateDefinition {
    pub original: Ident,
    pub duplicate: Ident,
}
