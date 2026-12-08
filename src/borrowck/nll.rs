use hashbrown::HashMap;
use typed_index_collections::TiVec as IndexVec;

use crate::borrowck::EnforceBorrow;
use crate::ir::basic_block;
use crate::ir::kirie;

crate::index::index_type!(LoanId);

pub struct Loan {
    id: LoanId,
    kind: kirie::BorrowKind,
    borrowed_place: kirie::Place,
    issued_at: basic_block::Location,
}

pub struct LoanTable {
    loans: IndexVec<LoanId, Loan>,
    loan_at: HashMap<basic_block::Location, LoanId>,
}

pub struct NonLexicalChecker {
    table: LoanTable,
}

impl EnforceBorrow for NonLexicalChecker {
    fn check_fn_decl(function: &crate::ir::kirie::FnDecl) {}
}
