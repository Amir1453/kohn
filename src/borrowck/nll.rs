use hashbrown::HashMap;
use petgraph::visit::Bfs;
use typed_index_collections::TiVec as IndexVec;

use crate::borrowck::EnforceBorrow;
use crate::dataflow::CfgLiveness;
use crate::dataflow::use_def::InstUseDef;
use crate::ir::basic_block::{BlockIdx, Location};
use crate::ir::kirie::{self, BorrowKind, Inst, InstKind, LocalId, Place};
use crate::structs::BitSet;

crate::index::index_type!(LoanId);

/// Represents a Loan.
/// A Loan is a 'contract' for borrowing a Place.
struct Loan {
    /// The kind of loan, whether Mutable or Shared.
    kind: BorrowKind,
    /// The Place that is borrowed.
    borrowed_place: Place,
    /// The borrower of the Place.
    borrower: LocalId,
    /// Where the Loan was issued at in the CFG.
    issued_at: Location,
}

struct LoanTable {
    /// The indexed vector that stores the Loans.
    loans: IndexVec<LoanId, Loan>,
    /// Maps each Location to a Loan.
    loan_at: HashMap<Location, LoanId>,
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
                let InstKind::Borrow {
                    kind,
                    destination: borrower,
                    source: borrowed_place,
                } = instruction.kind
                else {
                    continue;
                };

                // Where the loan was issued in.
                let issued_at = Location {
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

/// Checks direct borrows for conflicts while their holders are live.
pub struct NonLexicalChecker<'f> {
    /// Reference to the function we will be borrow checking.
    function: &'f kirie::FnDecl,

    /// Loans are stored here, as well as a map from Location to a Loan.
    loan_table: LoanTable,

    /// The Liveness information.
    liveness: CfgLiveness,
}

impl EnforceBorrow for NonLexicalChecker<'_> {
    fn borrow_ck(function: &crate::ir::kirie::FnDecl) {
        NonLexicalChecker::new(function).check();
    }
}

impl<'f> NonLexicalChecker<'f> {
    /// Constructs a new NonLexicalLifetimes borrow checker instance.
    /// This is created per function declaration.
    fn new(function: &'f kirie::FnDecl) -> Self {
        let loan_table = LoanTable::new(function);
        let liveness = CfgLiveness::new(function);

        Self {
            loan_table,
            liveness,
            function,
        }
    }

    /// Performs NonLexicalLifetimes borrow checking.
    fn check(&self) {
        for loan in &self.loan_table.loans {
            // For now, skip &*r (reborrows).
            let Place::Local(local) = loan.borrowed_place else {
                continue;
            };

            // Skip nested references as well.
            if self.function.locals[local].ty.is_ref() {
                continue;
            }

            self.check_loan(loan, local);
        }
    }

    /// Follow one loan through the CFG. Each bit represents a local that may
    /// still hold this loan, including copies made before a reassignment.
    fn check_loan(&self, loan: &Loan, borrowed: LocalId) {
        let blocks = &self.function.instructions.blocks;
        let empty = BitSet::new(self.function.locals.len());

        // A holder is any local that currently contains a copy of the reference
        // created by this particular loan.
        let mut holders_in: IndexVec<BlockIdx, BitSet<LocalId>> =
            IndexVec::from(vec![empty; blocks.len()]);

        let mut worklist = vec![loan.issued_at.block_idx];

        while let Some(block_idx) = worklist.pop() {
            let block = &blocks[block_idx];
            let mut holders = holders_in[block_idx].clone();

            for (inst_idx, inst) in block.instructions.iter_enumerated() {
                let at = Location {
                    block_idx,
                    inst_idx,
                };

                let facts = InstUseDef::new(inst);

                holders.intersect_with(self.liveness.before(at));
                if !holders.is_empty() {
                    self.check_access(loan, borrowed, at, &facts);
                }

                // Check the old value before replacing it with the new one.
                if at == loan.issued_at {
                    holders.insert(loan.borrower);
                } else if let Some(dest) = facts.defs {
                    if copy_source(inst).is_some_and(|src| holders.contains(src)) {
                        holders.insert(dest);
                    } else {
                        holders.remove(dest);
                    }
                }
            }

            let end = Location {
                block_idx,
                inst_idx: block.instructions.next_key(),
            };

            holders.intersect_with(self.liveness.before(end));
            if holders.is_empty() {
                continue;
            }

            let facts = InstUseDef::from_terminator(&block.terminator);
            self.check_access(loan, borrowed, end, &facts);

            // Revisit a block only when another holder reaches it.
            for successor in block.successors() {
                let entry = &mut holders_in[successor];
                let mut changed = false;
                for holder in holders.iter() {
                    if self.liveness.live_in(successor).contains(holder) && !entry.contains(holder)
                    {
                        entry.insert(holder);
                        changed = true;
                    }
                }
                if changed {
                    worklist.push(successor);
                }
            }
        }
    }

    fn check_access(&self, loan: &Loan, borrowed: LocalId, at: Location, facts: &InstUseDef) {
        use BorrowKind::{Mutable, Shared};

        // Dereferencing a holder uses the pointer local, so it doesn't count
        // as a direct read of the borrowed local.
        let access = if facts.defs == Some(borrowed) {
            match self.function.instructions.blocks[at.block_idx].instructions[at.inst_idx].kind {
                InstKind::StorageDead(_) => "end the lifetime of",
                _ => "write to",
            }
        } else if facts.uses.contains(&Some(borrowed)) {
            let new_borrow = self
                .loan_table
                .loan_at
                .get(&at)
                .map(|&id| self.loan_table.loans[id].kind);
            match (loan.kind, new_borrow) {
                (_, Some(Mutable)) => "mutably borrow",
                (Mutable, Some(Shared)) => "borrow",
                (Mutable, None) => "read",
                (Shared, _) => return,
            }
        } else {
            return;
        };

        let name = self.function.locals[borrowed]
            .ident
            .map_or_else(|| borrowed.to_string(), |name| name.name.to_string());
        let point = |loc: Location| format!("{}[{}]", loc.block_idx, usize::from(loc.inst_idx));

        panic!(
            "cannot {access} `{name}` in `{}` at {} while borrowed at {}",
            self.function.name,
            point(at),
            point(loan.issued_at)
        );
    }
}

/// Only direct copies can transfer a reference in the single-level model.
fn copy_source(inst: &Inst) -> Option<LocalId> {
    match inst.kind {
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
