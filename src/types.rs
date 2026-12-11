use std::hash::BuildHasher;

use hashbrown::HashTable;
use hashbrown::hash_table::Entry;
use thin_vec::ThinVec;
use typed_index_collections::TiVec as IndexVec;

use crate::Symbol;

pub type Promise<T> = Option<T>;

// BX types

/// Represents the possible types in the language.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum TyKind {
    /// Represents an integer type.
    Int,

    /// Represents a bool.
    Bool,

    /// Represents a void type, i.e. the unary type.
    Void,

    /// A type that was promised 3000 years ago.
    Promised,

    /// A placeholder type for a type that could not be computed.
    Error,

    /// Represents a pointer to a type, *T.
    Ptr(Ty),

    /// Represents a mutable pointer to a type, *mut T.
    MutPtr(Ty),

    /// Represents a reference to a type, &T.
    Ref(Ty),

    /// Represents a mutable reference to a type, &T.
    MutRef(Ty),
}

crate::index::index_type!(TypeIndex);

/// Represents an entry in the Type Interner.
/// Similar to how Symbol represents an underlying String.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct Ty(TypeIndex);

const _: () = {
    assert!(size_of::<Option<Ty>>() == size_of::<Ty>());
};

impl Ty {
    pub const INT: Ty = Ty::new(0);
    pub const BOOL: Ty = Ty::new(1);
    pub const VOID: Ty = Ty::new(2);
    pub const PROMISED: Ty = Ty::new(3);
    pub const ERROR: Ty = Ty::new(4);
}

impl Ty {
    #[must_use]
    #[inline(always)]
    pub const fn new(value: u32) -> Self {
        Self(TypeIndex::new(value))
    }

    #[inline]
    pub fn intern(ty: TyKind) -> Self {
        match ty {
            TyKind::Int => Self::INT,
            TyKind::Bool => Self::BOOL,
            TyKind::Void => Self::VOID,
            TyKind::Promised => Self::PROMISED,
            TyKind::Error => Self::ERROR,
            _ => crate::with_session_globals(|globals| globals.get_type_interner().intern_ty(ty)),
        }
    }

    #[inline]
    pub fn kind(self) -> TyKind {
        match self {
            Self::INT => TyKind::Int,
            Self::BOOL => TyKind::Bool,
            Self::VOID => TyKind::Void,
            Self::PROMISED => TyKind::Promised,
            Self::ERROR => TyKind::Error,
            _ => crate::with_session_globals(|globals| globals.get_type_interner().get_ty(self)),
        }
    }

    #[inline]
    pub const fn is_integral(self) -> bool {
        matches!(self, Self::INT)
    }

    #[inline]
    pub const fn is_bool(self) -> bool {
        matches!(self, Self::BOOL)
    }

    #[inline]
    pub const fn is_void(self) -> bool {
        matches!(self, Self::VOID)
    }

    /// Everything except &T and *T are mutable.
    #[inline]
    pub fn is_mut(self) -> bool {
        !matches!(self.kind(), TyKind::Ref(_) | TyKind::Ptr(_))
    }

    #[inline]
    pub fn deref(self) -> Option<Ty> {
        match self.kind() {
            TyKind::Ref(inner)
            | TyKind::MutRef(inner)
            | TyKind::Ptr(inner)
            | TyKind::MutPtr(inner) => Some(inner),
            _ => None,
        }
    }

    /// Whether the type allows a dereference followed by mutation
    #[inline]
    pub fn is_mut_deref(self) -> bool {
        matches!(self.kind(), TyKind::MutRef(_) | TyKind::MutPtr(_))
    }

    #[inline]
    pub fn is_ref(self) -> bool {
        matches!(self.kind(), TyKind::Ref(_) | TyKind::MutRef(_))
    }

    #[inline]
    pub fn is_ptr(self) -> bool {
        matches!(self.kind(), TyKind::Ptr(_) | TyKind::MutPtr(_))
    }
}

impl std::fmt::Display for Ty {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.kind(), f)
    }
}

impl std::fmt::Display for TyKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Int => f.write_str("int"),
            Self::Bool => f.write_str("bool"),
            Self::Void => f.write_str("void"),
            Self::Promised => f.write_str("<promised>"),
            Self::Error => f.write_str("<error>"),

            Self::Ptr(inner) => write!(f, "*{}", inner.kind()),
            Self::MutPtr(inner) => write!(f, "*mut {}", inner.kind()),
            Self::Ref(inner) => write!(f, "&{}", inner.kind()),
            Self::MutRef(inner) => write!(f, "&mut {}", inner.kind()),
        }
    }
}

pub struct TypeInterner(parking_lot::Mutex<InternerInner>);

struct InternerInner {
    types: IndexVec<TypeIndex, TyKind>,
    indices: HashTable<TypeIndex>,
    hasher: hashbrown::DefaultHashBuilder,
}

impl TypeInterner {
    pub fn new() -> Self {
        let inner = InternerInner {
            types: Default::default(),
            indices: Default::default(),
            hasher: Default::default(),
        };

        let interner = Self(parking_lot::Mutex::new(inner));
        for ty in [
            TyKind::Int,
            TyKind::Bool,
            TyKind::Void,
            TyKind::Promised,
            TyKind::Error,
        ] {
            interner.intern_ty(ty);
        }
        interner
    }

    pub fn get_ty(&self, ty: Ty) -> TyKind {
        self.0.lock().types[ty.0]
    }

    pub fn intern_ty(&self, ty: TyKind) -> Ty {
        let mut inner = self.0.lock();

        let InternerInner {
            types,
            indices,
            hasher,
        } = &mut *inner;

        let hash = hasher.hash_one(ty);
        match indices.entry(
            hash,
            |&index| types[index] == ty,
            |&index| hasher.hash_one(types[index]),
        ) {
            Entry::Occupied(entry) => Ty(*entry.get()),
            Entry::Vacant(entry) => {
                let index = TypeIndex::from(types.len());
                types.push(ty);
                entry.insert(index);
                Ty(index)
            }
        }
    }
}

/// TODO Get rid of this shit, put it in Ty.
/// We have a proper way of representing advanced types now.
/// This is machinery of the past.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ProcType {
    pub args_type: Option<ThinVec<(Symbol, Ty)>>,
    pub return_type: Option<Ty>,
}

/// TODO Get rid of this shit, put it in Ty.
/// We have a proper way of representing advanced types now.
/// This is machinery of the past.
#[derive(Clone)]
pub enum SemanticType {
    SimpleType(Ty),
    ProcType(ProcType),
}
