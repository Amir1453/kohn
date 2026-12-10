use hashbrown::HashMap;
use petgraph::visit::Bfs;
use typed_index_collections::TiVec as IndexVec;

use crate::borrowck::EnforceBorrow;
use crate::ir::Liveness;
use crate::ir::basic_block;
use crate::ir::basic_block::BlockIdx;
use crate::ir::kirie;
use crate::structs::BitSet;

crate::index::index_type!(LoanId);

/// Represents a Loan.
/// A Loan is a 'contract' for borrowing a Place.
struct Loan {
    /// The kind of loan, whether Mutable or Shared.
    kind: kirie::BorrowKind,
    /// The Place that is borrowed.
    borrowed_place: kirie::Place,
    /// The borrower of the Place.
    borrower: kirie::LocalId,
    /// Where the Loan was issued at in the CFG.
    issued_at: basic_block::Location,
}

pub struct NonLexicalChecker<'f> {
    /// The indexed vector that stores the Loans.
    loans: IndexVec<LoanId, Loan>,
    /// Maps each Location to a Loan.
    loan_at: HashMap<basic_block::Location, LoanId>,
    /// Reference provenance before each block's first instruction.
    origins: IndexVec<BlockIdx, BitSet<kirie::LocalId>>,
    /// The Liveness information.
    liveness: Liveness,
    /// Reference to the function we will be borrow checking.
    fn_decl: &'f kirie::FnDecl,
}

impl<'f> NonLexicalChecker<'f> {
    fn new(function: &'f kirie::FnDecl) -> Self {
        let (loans, loan_at) = Self::create_loan_table(function);

        let checker = Self {
            loans,
            loan_at,
            origins: IndexVec::new(),
            liveness: Liveness::new(function),
            fn_decl: function,
        };

        checker
    }

    fn create_loan_table(
        function: &crate::ir::kirie::FnDecl,
    ) -> (
        IndexVec<LoanId, Loan>,
        HashMap<basic_block::Location, LoanId>,
    ) {
        let mut loans = IndexVec::new();
        let mut loan_at = HashMap::new();

        let cfg = &function.instructions;
        if cfg.blocks.is_empty() {
            return (loans, loan_at);
        }

        // We will use Bfs to traverse it.
        let mut bfs = Bfs::new(cfg, BlockIdx::ENTRY);

        while let Some(block_idx) = bfs.next(cfg) {
            let block = &cfg.blocks[block_idx];

            // For every instruction that is a borrow, create a loan and populate the table.
            for (inst_idx, instruction) in block.instructions.iter().enumerate() {
                let kirie::Inst::Borrow {
                    kind,
                    destination: borrower,
                    source: borrowed_place,
                } = *instruction
                else {
                    continue;
                };

                // Where the loan was issued in.
                let issued_at = basic_block::Location {
                    block_idx,
                    // Might implode, probably not.
                    inst_idx: inst_idx as u32,
                };

                // Push the loan to the table.
                let id = loans.push_and_get_key(Loan {
                    kind,
                    borrowed_place,
                    borrower,
                    issued_at,
                });

                loan_at.insert(issued_at, id);
            }
        }

        (loans, loan_at)
    }

    fn check(&mut self) {}
}

impl EnforceBorrow for NonLexicalChecker<'_> {
    fn borrow_ck(function: &crate::ir::kirie::FnDecl) {
        let mut nlc = NonLexicalChecker::new(function);
        nlc.check();
    }
}
