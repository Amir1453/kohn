mod lexical;
mod nll;

pub use nll::NonLexicalChecker;

use std::marker::PhantomData;

use crate::ir::kirie;

/// Common interface for borrow checking.
pub trait EnforceBorrow {
    /// Checks the function declaration for any borrow checking failures.
    fn borrow_ck(function: &crate::ir::kirie::FnDecl);
}

/// Performs borrow checking on [`Kirie`] based on the type of borrow checking
/// that the generic T enforces.
pub struct BorrowChecker<T: EnforceBorrow> {
    /// Stop Rust from complaining about not using T.
    phantom_data: PhantomData<T>,
}

impl<T: EnforceBorrow> BorrowChecker<T> {
    /// Checks each function declaration in Kirie for borrow failures.
    pub fn check(kirie: &crate::ir::Kirie) {
        for declaration in &kirie.0 {
            match &declaration.kind {
                kirie::DeclKind::Fn(fn_decl) => T::borrow_ck(fn_decl),
                kirie::DeclKind::Const(_) => {}
            }
        }
    }
}
