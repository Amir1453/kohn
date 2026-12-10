use petgraph::visit::Bfs;
use typed_index_collections::TiVec as IndexVec;

use crate::ir::basic_block::{BasicBlock, BlockIdx, BlockTerminator};
use crate::ir::kirie::{self, LocalId};
use crate::structs::BitSet;

/// Local value liveness at the boundaries of each reachable Kirie block.
pub struct Liveness {
    /// The LiveIn set for each block.
    live_in: IndexVec<BlockIdx, BitSet<LocalId>>,
    /// The LiveOut set for each block.
    live_out: IndexVec<BlockIdx, BitSet<LocalId>>,
}

impl Liveness {
    /// Computes liveness to a fixed point. Unreachable blocks have empty sets.
    pub fn new(function: &kirie::FnDecl) -> Self {
        let cfg = &function.instructions;
        let block_count = cfg.blocks.len();
        let local_count = function.locals.len();
        let empty = BitSet::new(local_count);
        let mut liveness = Self {
            live_in: IndexVec::from(vec![empty.clone(); block_count]),
            live_out: IndexVec::from(vec![empty.clone(); block_count]),
        };
        if block_count == 0 {
            return liveness;
        }

        let mut uses: IndexVec<BlockIdx, BitSet<LocalId>> =
            IndexVec::from(vec![empty.clone(); block_count]);
        let mut defs: IndexVec<BlockIdx, BitSet<LocalId>> =
            IndexVec::from(vec![empty; block_count]);
        let mut reachable = BitSet::new(block_count);
        let mut worklist = Vec::new();
        let mut bfs = Bfs::new(cfg, BlockIdx::ENTRY);

        while let Some(block_idx) = bfs.next(cfg) {
            reachable.insert(block_idx);
            worklist.push(block_idx);
            Self::collect_uses_defs(
                &cfg.blocks[block_idx],
                &mut uses[block_idx],
                &mut defs[block_idx],
            );
        }

        let mut queued = reachable.clone();
        while let Some(block_idx) = worklist.pop() {
            queued.remove(block_idx);
            let live_out = &mut liveness.live_out[block_idx];
            live_out.clear();
            for successor in cfg.blocks[block_idx].successors() {
                live_out.union_with(&liveness.live_in[successor]);
            }

            let mut next = live_out.clone();
            next.difference_with(&defs[block_idx]);
            next.union_with(&uses[block_idx]);

            if next != liveness.live_in[block_idx] {
                liveness.live_in[block_idx] = next;
                for &predecessor in cfg.predecessors_of(block_idx) {
                    if reachable.contains(predecessor) && !queued.contains(predecessor) {
                        queued.insert(predecessor);
                        worklist.push(predecessor);
                    }
                }
            }
        }

        liveness
    }

    /// Returns the locals live before this block's first instruction.
    pub fn live_in(&self, block: BlockIdx) -> &BitSet<LocalId> {
        &self.live_in[block]
    }

    /// Returns the locals live after this block's terminator.
    pub fn live_out(&self, block: BlockIdx) -> &BitSet<LocalId> {
        &self.live_out[block]
    }

    /// Records uses before the first definition of each local in this block.
    fn collect_uses_defs(
        block: &BasicBlock,
        uses: &mut BitSet<LocalId>,
        defs: &mut BitSet<LocalId>,
    ) {
        use kirie::{Inst, Place};

        fn add_use(local: LocalId, uses: &mut BitSet<LocalId>, defs: &BitSet<LocalId>) {
            if !defs.contains(local) {
                uses.insert(local);
            }
        }

        for &instruction in &block.instructions {
            match instruction {
                Inst::Const { destination, .. }
                | Inst::StorageLive(destination)
                | Inst::StorageDead(destination) => defs.insert(destination),

                Inst::Copi {
                    destination,
                    source,
                } => {
                    add_use(source, uses, defs);
                    defs.insert(destination);
                }

                Inst::Borrow {
                    destination,
                    source,
                    ..
                }
                | Inst::Load {
                    destination,
                    source,
                } => {
                    let (Place::Local(local) | Place::Deref(local)) = source;
                    add_use(local, uses, defs);
                    defs.insert(destination);
                }

                Inst::Store {
                    destination,
                    source,
                } => {
                    add_use(source, uses, defs);
                    match destination {
                        Place::Local(local) => defs.insert(local),
                        Place::Deref(pointer) => add_use(pointer, uses, defs),
                    }
                }

                Inst::UnaryOperation {
                    operand, result, ..
                } => {
                    add_use(operand, uses, defs);
                    defs.insert(result);
                }

                Inst::BinaryOperation {
                    lhs, rhs, result, ..
                } => {
                    add_use(lhs, uses, defs);
                    add_use(rhs, uses, defs);
                    defs.insert(result);
                }

                Inst::Parameter { source_temp, .. } => add_use(source_temp, uses, defs),
                Inst::ProcCall { result, .. } => defs.insert(result),

                Inst::ConditionalJump { condition, .. } => add_use(condition, uses, defs),
                Inst::Return(Some(local)) => add_use(local, uses, defs),

                Inst::LabelDecl(_)
                | Inst::UnconditionalJump(_)
                | Inst::Return(None)
                | Inst::Nop => {}
            }
        }

        match block.terminator {
            BlockTerminator::Branch { condition, .. } => add_use(condition, uses, defs),
            BlockTerminator::Return(Some(local)) => add_use(local, uses, defs),
            _ => {}
        }
    }
}
