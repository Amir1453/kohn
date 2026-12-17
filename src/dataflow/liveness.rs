use petgraph::visit::Bfs;
use typed_index_collections::TiVec as IndexVec;

use crate::ir::basic_block::{BasicBlocks, BlockIdx, Location};
use crate::ir::kirie::{self, InstIdx, LocalId};
use crate::structs::BitSet;

use super::use_def::CfgUseDef;

/// Liveness before and after each instruction, including terminators.
pub struct InstLiveness {
    pub live_in: IndexVec<PointIdx, BitSet<LocalId>>,
    pub live_out: IndexVec<PointIdx, BitSet<LocalId>>,
}

/// Liveness before each block's first instruction and after its terminator.
pub struct BlockLiveness {
    pub live_in: IndexVec<BlockIdx, BitSet<LocalId>>,
    pub live_out: IndexVec<BlockIdx, BitSet<LocalId>>,
}

/// Block and instruction liveness for a fixed function body.
pub struct CfgLiveness {
    pub instructions: InstLiveness,
    pub blocks: BlockLiveness,

    pub location_map: LocationMap,
}

crate::index::index_type!(PointIdx);

/// Translates between CFG locations and flattened instruction points.
pub struct LocationMap {
    /// The flattened point of each block's first instruction or terminator.
    pub block_starts: IndexVec<BlockIdx, PointIdx>,
    /// The total number of instruction points, including terminators.
    pub point_count: usize,
}

impl LocationMap {
    /// Reserves one point per instruction and one for each block's terminator.
    pub fn new(cfg: &BasicBlocks) -> Self {
        let mut block_starts = IndexVec::with_capacity(cfg.blocks.len());
        let mut point_count = 0;

        for block in &cfg.blocks {
            block_starts.push(PointIdx::from(point_count));
            point_count += block.instructions.len() + 1;
        }

        Self {
            block_starts,
            point_count,
        }
    }

    /// Translates a location to a flattened instruction point.
    pub fn point_at(&self, location: Location) -> PointIdx {
        let start = usize::from(self.block_starts[location.block_idx]);
        let end = self
            .block_starts
            .get(BlockIdx::from(usize::from(location.block_idx) + 1))
            .copied()
            .map(usize::from)
            .unwrap_or(self.point_count);
        let offset = usize::from(location.inst_idx);
        assert!(offset < end - start, "instruction index out of bounds");

        PointIdx::from(start + offset)
    }

    /// Translates a flattened instruction point back to its location.
    pub fn location_at(&self, point: PointIdx) -> Location {
        assert!(
            usize::from(point) < self.point_count,
            "instruction point out of bounds"
        );
        let next_block = self.block_starts.partition_point(|&start| start <= point);
        let block_idx = BlockIdx::from(usize::from(next_block) - 1);
        let inst_idx =
            InstIdx::from(usize::from(point) - usize::from(self.block_starts[block_idx]));

        Location {
            block_idx,
            inst_idx,
        }
    }
}

impl InstLiveness {
    /// Computes instruction liveness backward from the solved block boundaries.
    /// Unreachable instructions retain empty sets.
    pub fn new(
        function: &kirie::FnDecl,
        use_def: &CfgUseDef,
        blocks: &BlockLiveness,
        location_map: &LocationMap,
    ) -> Self {
        let cfg = &function.instructions;

        // Construct the LiveIn and LiveOut sets.
        let mut live_in: IndexVec<PointIdx, BitSet<LocalId>> =
            IndexVec::from(vec![
                BitSet::new(function.locals.len());
                location_map.point_count
            ]);
        let mut live_out = live_in.clone();

        // If the blocks are empty, we return empty sets.
        if cfg.blocks.is_empty() {
            return Self { live_in, live_out };
        }

        let mut bfs = Bfs::new(cfg, BlockIdx::ENTRY);
        while let Some(block_idx) = bfs.next(cfg) {
            // Initially, live is the LiveOut of the block's terminator.
            // The LiveOut set of a Block is the terminator's LiveOut.
            let mut live = blocks.live_out[block_idx].clone();

            // The final use-def entry is the terminator, so it is visited first.
            // Go through the Use Def set of each instruction in the current block in reverse.
            for (inst_idx, facts) in use_def
                .at_block(block_idx)
                .instructions
                .iter_enumerated()
                .rev()
            {
                // Current instruction point in the CFG.
                let point = location_map.point_at(Location {
                    block_idx,
                    inst_idx,
                });

                // For the terminator, LiveOut(I) = LiveOut(B).
                // We use the fact that within a block:
                // LiveOut(I) = LiveIn(next instruction)
                live_out[point] = live.clone();

                // Live = LiveOut(I) \ Def(I)
                if let Some(local) = facts.defs {
                    live.remove(local);
                }

                // Live = Use(I) ∪ (LiveOut(I) \ Def(I))
                for local in facts.uses.into_iter().flatten() {
                    live.insert(local);
                }

                // LiveIn(I), which becomes LiveOut of the previous instruction.
                live_in[point] = live.clone();
            }
        }

        Self { live_in, live_out }
    }
}

impl BlockLiveness {
    /// Computes block liveness to a fixed point using the cached use-def sets.
    /// Unreachable blocks retain empty sets.
    pub fn new(function: &kirie::FnDecl, use_def: &CfgUseDef) -> Self {
        let cfg = &function.instructions;

        // Construct the LiveIn and LiveOut sets.
        let mut live_in: IndexVec<BlockIdx, BitSet<LocalId>> =
            IndexVec::from(vec![BitSet::new(function.locals.len()); cfg.blocks.len()]);
        let mut live_out = live_in.clone();

        // If the blocks are empty, we return empty sets.
        if cfg.blocks.is_empty() {
            return Self { live_in, live_out };
        }

        // Graph traversal.
        // TODO this shoul be internalized to BasicBlocks.
        let mut bfs = Bfs::new(cfg, BlockIdx::ENTRY);

        let mut worklist = Vec::new();

        // First BFS traversal to find all reachable blocks.
        while let Some(block_idx) = bfs.next(cfg) {
            worklist.push(block_idx);
        }

        let reachable = bfs.discovered;
        let mut queued = reachable.clone();

        while let Some(block_idx) = worklist.pop() {
            queued.remove(block_idx);

            let block_live_out = &mut live_out[block_idx];
            block_live_out.clear();

            // Applies the formula:
            // LiveOut(B) = U_{S successor} LiveIn(S)
            for successor in cfg.blocks[block_idx].successors() {
                block_live_out.union_with(&live_in[successor]);
            }

            let facts = use_def.at_block(block_idx);

            // LiveIn(B) = Use(B) U (LiveOut(B) \ Def(B))
            let mut block_live_in = block_live_out.clone();
            block_live_in.difference_with(&facts.defs);
            block_live_in.union_with(&facts.uses);

            // Requeue the predecessors of any block whose live-in set changes.
            // Runs until no changes (Fixed point iteration).
            if block_live_in != live_in[block_idx] {
                live_in[block_idx] = block_live_in;

                for &predecessor in cfg.predecessors_of(block_idx) {
                    if reachable.contains(predecessor) && !queued.contains(predecessor) {
                        queued.insert(predecessor);
                        worklist.push(predecessor);
                    }
                }
            }
        }

        Self { live_in, live_out }
    }
}

impl CfgLiveness {
    /// Computes block and instruction liveness to a fixed point.
    ///
    /// Every block reserves one point per instruction and one for its
    /// terminator, at `instructions.len()`. Unreachable blocks retain empty sets.
    /// The tables and mapping must be rebuilt if the function body changes.
    pub fn new(function: &kirie::FnDecl) -> Self {
        let use_def = CfgUseDef::new(function);
        let location_map = LocationMap::new(&function.instructions);

        let blocks = BlockLiveness::new(function, &use_def);
        let instructions = InstLiveness::new(function, &use_def, &blocks, &location_map);

        Self {
            instructions,
            blocks,
            location_map,
        }
    }

    /// Returns the locals live before this block's first instruction.
    pub fn live_in(&self, block_idx: BlockIdx) -> &BitSet<LocalId> {
        &self.blocks.live_in[block_idx]
    }

    /// Returns the locals live after this block's terminator.
    pub fn live_out(&self, block_idx: BlockIdx) -> &BitSet<LocalId> {
        &self.blocks.live_out[block_idx]
    }

    /// Returns the locals live before an instruction or terminator.
    pub fn before(&self, location: Location) -> &BitSet<LocalId> {
        &self.instructions.live_in[self.location_map.point_at(location)]
    }

    /// Returns the locals live after an instruction or terminator.
    pub fn after(&self, location: Location) -> &BitSet<LocalId> {
        &self.instructions.live_out[self.location_map.point_at(location)]
    }
}
