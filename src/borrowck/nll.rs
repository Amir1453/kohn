use hashbrown::HashMap;
use petgraph::visit::Bfs;
use typed_index_collections::TiVec as IndexVec;

use crate::borrowck::EnforceBorrow;
use crate::dataflow::CfgLiveness;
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

struct LoanTable {
    /// The indexed vector that stores the Loans.
    loans: IndexVec<LoanId, Loan>,
    /// Maps each Location to a Loan.
    loan_at: HashMap<basic_block::Location, LoanId>,
}

impl LoanTable {
    /// Constructs a new LoanTable from a function declaration.
    fn new(function: &kirie::FnDecl) -> Self {
        let mut loans = IndexVec::new();
        let mut loan_at = HashMap::new();

        let cfg = &function.instructions;
        if cfg.blocks.is_empty() {
            return Self { loans, loan_at };
        }

        // We will use Bfs to traverse it.
        let mut bfs = Bfs::new(cfg, BlockIdx::ENTRY);

        while let Some(block_idx) = bfs.next(cfg) {
            let block = &cfg.blocks[block_idx];

            // For every instruction that is a borrow, create a loan and populate the table.
            for (inst_idx, instruction) in block.instructions.iter_enumerated() {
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
                    inst_idx,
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

        Self { loans, loan_at }
    }
}

/// Hopefully does NonLexicalLifetimes checking.
pub struct NonLexicalChecker<'f> {
    /// Loans are stored here, as well as a map from Location to a Loan.
    loan_table: LoanTable,
    /// Reference provenance before each block's first instruction.
    origins: IndexVec<BlockIdx, BitSet<kirie::LocalId>>,
    /// The Liveness information.
    liveness: CfgLiveness,
    /// Reference to the function we will be borrow checking.
    fn_decl: &'f kirie::FnDecl,
}

impl EnforceBorrow for NonLexicalChecker<'_> {
    fn borrow_ck(function: &crate::ir::kirie::FnDecl) {
        let mut nlc = NonLexicalChecker::new(function);
        nlc.check();
    }
}

impl<'f> NonLexicalChecker<'f> {
    fn new(function: &'f kirie::FnDecl) -> Self {
        let checker = Self {
            loan_table: LoanTable::new(function),
            origins: IndexVec::new(),
            liveness: CfgLiveness::new(function),
            fn_decl: function,
        };

        checker
    }

    fn check(&mut self) {}
}
