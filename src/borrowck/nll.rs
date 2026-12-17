use hashbrown::HashMap;
use petgraph::visit::Bfs;
use typed_index_collections::TiVec as IndexVec;

use crate::borrowck::{AccessKind, EnforceBorrow};
use crate::ctxt::KohnCtxt;
use crate::dataflow::CfgLiveness;
use crate::dataflow::use_def::InstUseDef;
use crate::diag::Diag;
use crate::ir::basic_block::{BlockIdx, Location};
use crate::ir::kirie::{self, BorrowKind, Inst, InstKind, LocalId, Place};
use crate::structs::BitSet;

pub struct NonLexicalLifetimes;

impl EnforceBorrow for NonLexicalLifetimes {
    type Input = kirie::Kirie;

    fn borrow_ck(kcx: KohnCtxt, kirie: &Self::Input) {
        for declaration in &kirie.0 {
            if let kirie::DeclKind::Fn(function) = &declaration.kind {
                FunctionChecker::new(kcx, function).check();
            }
        }
    }
}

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

#[derive(Default)]
struct LoanTable {
    /// The indexed vector that stores the Loans.
    loans: IndexVec<LoanId, Loan>,
    /// Maps each Location to a Loan.
    loan_at: HashMap<Location, LoanId>,
}

impl LoanTable {
    /// Constructs a new LoanTable from a function declaration.
    fn new(function: &kirie::FnDecl) -> Self {
        let mut table = Self::default();
        let cfg = &function.instructions;

        if cfg.blocks.is_empty() {
            return table;
        }

        // TODO should probably make CFG traverasl easier
        let mut bfs = Bfs::new(cfg, BlockIdx::ENTRY);

        while let Some(block_idx) = bfs.next(cfg) {
            let block = &cfg.blocks[block_idx];

            for (inst_idx, inst) in block.instructions.iter_enumerated() {
                let InstKind::Borrow {
                    kind,
                    destination: borrower,
                    source: borrowed_place,
                } = inst.kind
                else {
                    continue;
                };

                table.insert(Loan {
                    kind,
                    borrowed_place,
                    borrower,
                    issued_at: Location {
                        block_idx,
                        inst_idx,
                    },
                });
            }
        }

        table
    }

    /// Registers a loan and its issuing location.
    fn insert(&mut self, loan: Loan) {
        let location = loan.issued_at;
        let id = self.loans.push_and_get_key(loan);

        self.loan_at.insert(location, id);
    }
}

/// Checks direct borrows for conflicts while their holders are live.
struct FunctionChecker<'f> {
    /// The global context.
    kcx: KohnCtxt<'f>,

    /// Reference to the function we will be borrow checking.
    function: &'f kirie::FnDecl,

    /// Loans are stored here, as well as a map from Location to a Loan.
    loan_table: LoanTable,

    /// The Liveness information.
    liveness: CfgLiveness,
}

impl<'f> FunctionChecker<'f> {
    /// Constructs a new NonLexicalLifetimes borrow checker instance.
    /// This is created per function declaration.
    fn new(kcx: KohnCtxt<'f>, function: &'f kirie::FnDecl) -> Self {
        let loan_table = LoanTable::new(function);
        let liveness = CfgLiveness::new(function);

        Self {
            loan_table,
            liveness,
            function,
            kcx,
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

        // HoldersIn_{L}(B) ⊆ Locals.
        // For each basic block, stores the locals that may hold the current loan when entering that block.
        // All initialized to zero at the beginning.
        // TODO as you can see, for N loans, and B blocks, this allocates N x B x 24 bytes of data.
        let bb_set = BitSet::new(self.function.locals.len());
        let mut holders_in: IndexVec<BlockIdx, BitSet<LocalId>> =
            IndexVec::from(vec![bb_set; blocks.len()]);

        // Blocks that need to be analysed or revisited because their incoming holder sets have changed.
        // We start of with the block that initizalized the loan.
        // A loan cannot propagate anywhere until it has been created.
        // Every possible holder must originate from that borrow instruction, directly or through copies.
        let mut worklist = vec![loan.issued_at.block_idx];

        while let Some(block_idx) = worklist.pop() {
            // Obtain the current blocks holder set.
            let block = &blocks[block_idx];
            let mut holders = holders_in[block_idx].clone();

            // We go through each instruction in the block.
            for (inst_idx, inst) in block.instructions.iter_enumerated() {
                // Stores the location of the current instruction.
                let at = Location {
                    block_idx,
                    inst_idx,
                };

                let facts = InstUseDef::new(inst);

                // H ← H ∩ LiveIn(I)
                // We only care about holders who are live.
                holders.intersect_with(self.liveness.before(at));

                // If there is at least one remaining holder, determine whether
                // current instruction accesses the borrowed variable in a forbidden manner.
                if !holders.is_empty() {
                    self.check_access(loan, borrowed, at, &facts);
                }

                // Computes how the current instruction changes the set of holders.
                Self::update_holders(loan, at, inst, &facts, &mut holders);
            }

            // The location of the block terminator.
            let end = Location {
                block_idx,
                inst_idx: block.instructions.next_key(),
            };

            // H ← H ∩ LiveIn(I)
            // We only care about holders who are live.
            holders.intersect_with(self.liveness.before(end));

            // If no holders remain, there is nothing to propagate to successors from this visit.
            if holders.is_empty() {
                continue;
            }

            // A terminator can itself access a borrowed variable, for example when branching on a boolean local.
            let facts = InstUseDef::from_terminator(&block.terminator);
            self.check_access(loan, borrowed, end, &facts);

            // HoldersIn_{L}(S) ← HoldersIn_{L}(S) ∪ (HoldersOut_{L}(B) ∩ LiveIn(S))
            // Propagates the current blocks holders to the successor blocks.
            for successor in block.successors() {
                // The HoldersIn set of the successor.
                let entry = &mut holders_in[successor];

                let mut changed = false;
                // Iterate for every holder in the current block.
                for holder in holders.iter() {
                    // If the holder is in LiveIn(successor), and it was not already added, add it.
                    if self.liveness.live_in(successor).contains(holder) && !entry.contains(holder)
                    {
                        entry.insert(holder);
                        changed = true;
                    }
                }

                // Schedule the successor for processing
                if changed {
                    worklist.push(successor);
                }
            }
        }
    }

    /// Updates the holders of a loan after executing an instruction.
    fn update_holders(
        loan: &Loan,
        at: Location,
        inst: &Inst,
        facts: &InstUseDef,
        holders: &mut BitSet<LocalId>,
    ) {
        // H = ∅ → {r}
        // When you encounter the instruction that creates the loan, you register its initial holder.
        if at == loan.issued_at {
            holders.insert(loan.borrower);
            return;
        }

        let Some(destination) = facts.defs else {
            return;
        };

        // If an instruction copies a holder into another local, that destination becomes a holder as well.
        // Otherwise, if an instruction defines a local without copying the current loan into it,
        // that local can no longer hold the loan afterward.
        if inst
            .kind
            .direct_copy_source()
            .is_some_and(|source| holders.contains(source))
        {
            holders.insert(destination);
        } else {
            holders.remove(destination);
        }
    }

    /// Determines how a local is accessed at a given location.
    fn access_kind(&self, local: LocalId, at: Location, facts: &InstUseDef) -> Option<AccessKind> {
        // If the local we are interested in is in the Def set of the instruction.
        if facts.defs == Some(local) {
            // Get the instruction.
            let inst = &self.function.instructions.blocks[at.block_idx].instructions[at.inst_idx];

            return Some(match inst.kind {
                InstKind::StorageDead(_) => AccessKind::StorageDead,
                _ => AccessKind::Write,
            });
        }

        // If the local we are interested in is in the Use set of the instruction.
        if facts.uses.contains(&Some(local)) {
            return Some(
                self.loan_table
                    .loan_at
                    .get(&at)
                    .map(|&id| AccessKind::Borrow(self.loan_table.loans[id].kind))
                    .unwrap_or(AccessKind::Read),
            );
        }

        None
    }

    /// Checks whether an access conflicts with an active loan.
    fn check_access(&self, loan: &Loan, borrowed: LocalId, at: Location, facts: &InstUseDef) {
        // Determines whether there was an access, and if so what kind.
        let Some(access) = self.access_kind(borrowed, at, facts) else {
            return;
        };

        // If the access does not conflict with the Loan, we are good.
        if !access.conflicts_with(loan.kind) {
            return;
        }

        let name = self.function.locals[borrowed]
            .ident
            .map_or_else(|| borrowed.to_string(), |ident| ident.name.to_string());

        let error = format!(
            "cannot {} `{name}` while a {} borrow is underway",
            access.description(),
            loan.kind.description(),
        );

        self.kcx.emit(
            Diag::error(error)
                .with_span(self.function.instructions.span_at(at))
                .with_label(
                    self.function.instructions.span_at(loan.issued_at),
                    "original borrow is here",
                ),
        );
    }
}
