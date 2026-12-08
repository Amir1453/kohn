mod lexical;
mod nll;

pub use nll::NonLexicalChecker;

use std::marker::PhantomData;

use crate::ir::kirie;

pub trait EnforceBorrow {
    fn check_fn_decl(function: &crate::ir::kirie::FnDecl);
}

pub struct BorrowChecker<T: EnforceBorrow> {
    phantom_data: PhantomData<T>,
}

impl<T: EnforceBorrow> BorrowChecker<T> {
    pub fn check(kirie: &crate::ir::Kirie) {
        for declaration in &kirie.0 {
            match &declaration.kind {
                kirie::DeclKind::Fn(fn_decl) => T::check_fn_decl(fn_decl),
                kirie::DeclKind::Const(_) => {}
            }
        }
    }
}
