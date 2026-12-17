use hashbrown::HashMap;
use petgraph::visit::Bfs;
use smallvec::SmallVec;
use typed_index_collections::TiVec as IndexVec;

use crate::ir::kirie::{Inst, InstBlock, InstIdx, InstKind, JumpOpcode, Label, LocalId};
use crate::span::Span;

/// Represents a collection of BasicBlocks.
#[derive(Clone)]
pub struct BasicBlocks {
    /// The collection of basic blocks.
    pub blocks: IndexVec<BlockIdx, BasicBlock>,
    /// Cached information of the graph.
    pub cache: BlockCache,
}

impl BasicBlocks {
    /// Creates an empty BasicBlocks collection.
    const fn empty() -> Self {
        Self {
            blocks: IndexVec::new(),
            cache: BlockCache::new(),
        }
    }

    /// Given a sequence of instructions, converts them into basic block form.
    /// A basic block starts with a leader. The firs instructions is a leader.
    /// A basic block ends with a control flow divergence (jumps and return).
    ///
    ///
    /// We use the leader-first algorithm to create the BasicBlocks.
    /// 1. Collect the leaders. An instruction is a leader, if it is the first
    ///    instruction, target of a control flow divergence, or it is placed after
    ///    a terminator.
    /// 2. For each leader, create a Basic Block.
    /// 3. If there are multiple labels, map them to the same Block.
    /// 4. Push the instructions on the blocks, making sure that no fall-through exists.
    pub fn from_instrs(instructions: InstBlock) -> Self {
        use InstKind::*;

        let mut basic_blocks: BasicBlocks = BasicBlocks::empty();

        // Set of current leaders, stored as instruction indices.
        let mut leaders: Vec<InstIdx> = Vec::with_capacity(5);
        // Denotes whether the next instruction is a leader. First one is.
        let mut next_is_leader = true;

        // Maps each Label in instructions to a leader.
        let mut label_to_leader: HashMap<Label, InstIdx> = HashMap::new();
        // Stores consecutive labels.
        let mut consecutive_labels: Vec<Label> = Vec::with_capacity(4);

        let instr_end = instructions.next_key();
        for (instr_idx, instr) in instructions.iter_enumerated() {
            // The instructions after n-consecutive labels is a leader.
            if let LabelDecl(label) = instr.kind {
                next_is_leader = true;
                consecutive_labels.push(label);
                continue;
            }

            // If next one is leader, either it is after n-consecutive labels,
            // or after a terminator.
            if next_is_leader {
                leaders.push(instr_idx);
            }

            // instr_idx is guaranteed to be a leader.
            for label in consecutive_labels.drain(..) {
                label_to_leader.insert(label, instr_idx);
            }

            next_is_leader = instr.kind.is_terminator();
        }

        // Maps leaders to BlockIdx.
        let mut leader_to_block: HashMap<InstIdx, BlockIdx> = HashMap::new();
        for leader in &leaders {
            let block_idx = basic_blocks.push_block();
            leader_to_block.insert(*leader, block_idx);
        }

        // Maps Labels to BlockIdx.
        let label_to_block: HashMap<Label, BlockIdx> = label_to_leader
            .into_iter()
            .map(|(label, idx)| (label, leader_to_block[&idx]))
            .collect();

        // For every pair (start, end) in leaders, go over the instructions and add them to
        // BasicBlocks, specified by the map leader_to_block.
        // Next block (fall-through block) is simply leader_to_block[&end].
        for (start, end) in leaders
            .windows(2)
            .map(|w| (w[0], w[1]))
            .chain(leaders.last().copied().map(|x| (x, instr_end)))
        {
            if let Some(&current_block) = leader_to_block.get(&start) {
                use BlockTerminator::*;

                let bb = &mut basic_blocks.blocks[current_block];

                for &inst in &instructions[start..end] {
                    match inst.kind {
                        UnconditionalJump(label) => bb.set_terminator(Jump(label_to_block[&label])),

                        ConditionalJump {
                            opcode,
                            condition,
                            destination,
                        } => bb.set_terminator(Branch {
                            opcode,
                            condition,
                            taken: label_to_block[&destination],
                            not_taken: leader_to_block[&end],
                        }),

                        InstKind::Return(tactemp) => bb.set_terminator(Return(tactemp)),

                        LabelDecl(_) | InstKind::Nop => continue,

                        _ => bb.push_instruction(inst),
                    }
                }

                if !bb.is_terminator_init() {
                    bb.set_terminator(Jump(leader_to_block[&end]));
                }
            }
        }

        basic_blocks
    }

    /// Flattens the BasicBlocks into an instruction stream.
    pub fn serialize(mut self) -> InstBlock {
        use InstKind::*;

        if self.blocks.is_empty() {
            return InstBlock::new();
        }

        let synthetic = |kind| Inst {
            kind,
            span: Span::dummy_span(),
        };
        let mut schedule: InstBlock = InstBlock::with_capacity(10);
        let mut schedule_order: Vec<BlockIdx> = Vec::with_capacity(self.blocks.len());

        let mut bfs = Bfs::new(&self, BlockIdx::ENTRY);

        while let Some(bx) = bfs.next(&self) {
            schedule_order.push(bx);
        }

        for bidx in schedule_order {
            let BasicBlock {
                instructions,
                terminator,
            } = std::mem::replace(&mut self.blocks[bidx], BasicBlock::new());

            schedule.push(synthetic(LabelDecl(bidx.into())));

            for inst in instructions {
                schedule.push(inst);
            }

            // The BlockIdx are mapped directly to Label, no shifting or mutation.
            // It is up to the backend to make sure that per function labels are
            // unique in the compilation unit.
            match terminator {
                BlockTerminator::Return(tactemp) => schedule.push(synthetic(Return(tactemp))),

                BlockTerminator::Jump(block_idx) => {
                    schedule.push(synthetic(UnconditionalJump(block_idx.into())))
                }

                BlockTerminator::Branch {
                    opcode,
                    condition,
                    taken,
                    not_taken,
                } => {
                    schedule.push(synthetic(ConditionalJump {
                        opcode,
                        condition,
                        destination: taken.into(),
                    }));

                    schedule.push(synthetic(UnconditionalJump(not_taken.into())));
                }

                BlockTerminator::Nop | BlockTerminator::Uninit => unreachable!(),
            }
        }

        schedule
    }

    pub fn invalidate_cache(&mut self) {
        self.cache.predecessors.take();
    }

    /// Compute or return the predecessors from the cache.
    pub fn predecessors(&self) -> &Predecessors {
        self.cache.predecessors.get_or_init(|| {
            // Construct an empty predecessors list
            let mut preds: Predecessors = IndexVec::from(vec![SmallVec::new(); self.blocks.len()]);

            // We go through every block
            for (idx, block) in self.blocks.iter_enumerated() {
                let successors = block.successors();
                for succ in successors {
                    preds[succ].push(idx);
                }
            }

            preds
        })
    }

    /// Returns the predecessors of a Basic Block.
    pub fn predecessors_of(&self, bidx: BlockIdx) -> &[BlockIdx] {
        self.predecessors()[bidx].as_slice()
    }

    /// Pushes a new block and returns its BlockIdx.
    fn push_block(&mut self) -> BlockIdx {
        let idx = BlockIdx::new(self.blocks.len() as u32);
        self.blocks.push(BasicBlock::new());
        idx
    }

    pub fn span_at(&self, at: Location) -> Span {
        let block = &self.blocks[at.block_idx];

        if at.inst_idx == block.instructions.next_key() {
            // TODO Dummy span here, sorry I cant
            Span::dummy_span()
        } else {
            block.instructions[at.inst_idx].span
        }
    }
}

impl petgraph::visit::GraphBase for BasicBlocks {
    #[doc = r" edge identifier"]
    type EdgeId = (BlockIdx, BlockIdx);

    #[doc = r" node identifier"]
    type NodeId = BlockIdx;
}

impl petgraph::visit::IntoNeighbors for &BasicBlocks {
    type Neighbors = Successors;

    #[doc = r" Return an iterator of the neighbors of node `a`."]
    fn neighbors(self, a: Self::NodeId) -> Self::Neighbors {
        self.blocks[a].successors()
    }
}

impl petgraph::visit::Visitable for BasicBlocks {
    type Map = crate::structs::BitSet<BlockIdx>;

    fn visit_map(&self) -> Self::Map {
        Self::Map::new(self.blocks.len())
    }

    fn reset_map(&self, map: &mut Self::Map) {
        if map.domain_size() == self.blocks.len() {
            map.clear();
        } else {
            *map = self.visit_map();
        }
    }
}

/// Represents a location in BasicBlocks.
/// TODO Add indexing to BasicBlocks from Location.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Location {
    /// Which block we are in.
    pub block_idx: BlockIdx,
    /// Which instruction in the block we are in.
    pub inst_idx: InstIdx,
}

crate::index::index_type!(BlockIdx);

impl BlockIdx {
    pub const ENTRY: BlockIdx = BlockIdx::new(0);
}

impl From<BlockIdx> for Label {
    fn from(value: BlockIdx) -> Self {
        Self(value.into())
    }
}

/// Represents a sequence of instructions that start with a label and end with
/// an unconditional jump or a return.
#[derive(Clone)]
pub struct BasicBlock {
    /// Instructions that are contained in the block.
    pub instructions: InstBlock,
    /// The terminator of the block.
    pub terminator: BlockTerminator,
}

impl BasicBlock {
    /// Constructs an empty block.
    pub const fn new() -> Self {
        Self {
            instructions: InstBlock::new(),
            terminator: BlockTerminator::Uninit,
        }
    }

    /// Pushes an instruction into the block.
    pub fn push_instruction(&mut self, inst: Inst) {
        self.instructions.push(inst);
    }

    /// Pops the last instruction from the block.
    pub fn pop_instruction(&mut self) -> Option<Inst> {
        self.instructions.pop()
    }

    pub fn is_terminator_init(&self) -> bool {
        !matches!(self.terminator, BlockTerminator::Uninit)
    }

    pub fn set_terminator(&mut self, term: BlockTerminator) {
        self.terminator = term;
    }

    pub fn successors(&self) -> Successors {
        self.terminator.successors()
    }
}

/// All Basic Blocks must end in a BlockTerminator.
#[derive(Copy, Clone, Hash, PartialEq, Default)]
pub enum BlockTerminator {
    /// Return, maybe with something.
    Return(Option<LocalId>),

    /// Jump to a specified Block.
    Jump(BlockIdx),

    /// A branch, where we go depends on the condition.
    Branch {
        opcode: JumpOpcode,
        condition: LocalId,
        taken: BlockIdx,
        not_taken: BlockIdx,
    },

    /// Represents unreachable (tombstoned) blocks.
    Nop,

    /// Represents uninitialized blocks.
    #[default]
    Uninit,
}

type Successors = std::iter::Flatten<std::array::IntoIter<Option<BlockIdx>, 2>>;

impl BlockTerminator {
    pub fn successors(&self) -> Successors {
        let successors = match self {
            Self::Return(_) => [None, None],
            Self::Jump(bb) => [Some(*bb), None],
            Self::Branch {
                taken, not_taken, ..
            } => [Some(*taken), Some(*not_taken)],
            Self::Nop => [None, None],
            Self::Uninit => unreachable!(),
        };

        successors.into_iter().flatten()
    }
}

type Predecessors = IndexVec<BlockIdx, SmallVec<[BlockIdx; 4]>>;

#[derive(Clone, PartialEq)]
pub struct BlockCache {
    predecessors: std::cell::OnceCell<Predecessors>,
}

impl BlockCache {
    pub const fn new() -> Self {
        Self {
            predecessors: std::cell::OnceCell::new(),
        }
    }
}

impl std::fmt::Display for BasicBlocks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (idx, block) in self.blocks.iter_enumerated() {
            writeln!(f, "{}:", idx)?;
            writeln!(f, "{}", block)?
        }
        Ok(())
    }
}

impl std::fmt::Display for BlockIdx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "bb{}", self.0)
    }
}

impl std::fmt::Display for BasicBlock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for inst in &self.instructions {
            writeln!(f, "   {}", inst)?;
        }
        writeln!(f, "   {}", self.terminator)
    }
}

impl std::fmt::Debug for BasicBlock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self)
    }
}

impl std::fmt::Display for BlockTerminator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use BlockTerminator::*;

        match self {
            Return(tactemp) => match tactemp {
                Some(temp) => write!(f, "ret {}", temp),
                None => write!(f, "ret"),
            },

            Jump(block_idx) => write!(f, "br label %{}", block_idx),

            BlockTerminator::Branch {
                opcode,
                condition,
                taken,
                not_taken,
            } => write!(
                f,
                "br {} {}, label %{}, label %{}",
                opcode, condition, taken, not_taken
            ),

            Nop => write!(f, ""),

            Uninit => write!(f, ""),
        }
    }
}
