mod lexical;
mod nll;

pub use lexical::LexicalTaxman;
pub use nll::NonLexicalLifetimes;

use crate::ctxt::KohnCtxt;
use crate::ir::kirie;

/// Common interface for borrow checking.
pub trait EnforceBorrow {
    type Input;

    /// Checks the function declaration for any borrow checking failures.
    fn borrow_ck(kcx: KohnCtxt, input: &Self::Input);
}

/// The kinda of access that was performed.
#[derive(Copy, Clone)]
enum AccessKind {
    /// A read access.
    Read,
    /// A write access.
    Write,
    /// A borrow, mutable or shared.
    Borrow(kirie::BorrowKind),
    /// Invalidation of the lifetime.
    StorageDead,
}

impl AccessKind {
    /// Decides whether the access kind conflicts with the kind of borrow that was done.
    /// A write, lifetime invalidation, and a mutable borrow conflict on any active loan.
    /// Or, if the existing loan is mutable, every direct access conflicts.
    fn conflicts_with(self, kind: kirie::BorrowKind) -> bool {
        matches!(
            self,
            Self::Write | Self::StorageDead | Self::Borrow(kirie::BorrowKind::Mutable)
        ) || kind == kirie::BorrowKind::Mutable
    }

    #[inline(always)]
    const fn is_exclusive(self) -> bool {
        matches!(self, Self::Write | Self::Borrow(kirie::BorrowKind::Mutable))
    }

    #[inline(always)]
    const fn description(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "mutate",
            Self::Borrow(kirie::BorrowKind::Shared) => "immutably borrow",
            Self::Borrow(kirie::BorrowKind::Mutable) => "mutably borrow",
            Self::StorageDead => "end the life of",
        }
    }
}
