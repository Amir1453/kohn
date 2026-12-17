use typed_index_collections::TiVec as IndexVec;

use crate::ir::basic_block::{self, BlockIdx, BlockTerminator, Location};
use crate::ir::kirie::{self, InstIdx, InstKind, LocalId, Place};
use crate::structs::BitSet;

/// Represents the use(I) and def(I) sets.
pub struct InstUseDef {
    /// uses(I) is the set of locals whose values are read in the instruction.
    pub uses: [Option<LocalId>; 2],
    /// defs(I) is the set of variables whose values are written in the instruction.
    pub defs: Option<LocalId>,
}

/// Represents the use(B) and def(B) sets.
pub struct BlockUseDef {
    /// Per instruction UseDef sets, followed by the terminator's facts.
    pub instructions: IndexVec<InstIdx, InstUseDef>,
    /// Locals used before their first definition in the block.
    pub uses: BitSet<LocalId>,
    /// Defs blockwide.
    pub defs: BitSet<LocalId>,
}

/// Represents the use and def sets for the whole CFG.
/// Can be indexed via [`Location`].
pub struct CfgUseDef {
    /// Per block UseDef sets.
    pub blocks: IndexVec<BlockIdx, BlockUseDef>,
}

impl InstUseDef {
    /// Represents an empty UseDef set.
    pub const EMPTY: Self = Self {
        uses: [None, None],
        defs: None,
    };

    /// Constructs a new [`InstUseDef`] from an instruction.
    pub const fn new(inst: &kirie::Inst) -> Self {
        use InstKind::*;

        match inst.kind {
            // A constant write to a local.
            Const { destination, .. } => Self {
                defs: Some(destination),
                ..Self::EMPTY
            },

            // A copy from one local to another.
            Copi {
                destination,
                source,
            } => Self {
                uses: [Some(source), None],
                defs: Some(destination),
            },

            // In Kirie, a load can be of two forms:
            // r = Local(x)
            // r = Deref(p)
            //
            // In both cases, the source is in Use.
            Load {
                destination,
                source,
            } => {
                let (Place::Local(local) | Place::Deref(local)) = source;
                Self {
                    uses: [Some(local), None],
                    defs: Some(destination),
                }
            }

            // In Kirie, a store can be of two forms:
            // Local(x) = r;
            // Deref(p) = r;
            //
            // For Local(x) as destination, the semantics follow Copi.
            // For Deref(p), p is in Use, and nothing is in Def.
            Store {
                destination,
                source,
            } => match destination {
                Place::Local(local) => Self {
                    uses: [Some(source), None],
                    defs: Some(local),
                },

                Place::Deref(pointer) => Self {
                    uses: [Some(pointer), Some(source)],
                    ..Self::EMPTY
                },
            },

            // In Kirie, a borrow can be reduced to the following form:
            // 1. r = &x;
            // 2. r = &*x;
            //
            // Normally, for 1., x would not be in Use, since its value is
            // not read. However, that is true if x cannot be a reference.
            //
            // Consider this case:
            //
            // let mut x = 1;
            // let r = &x;
            // x = 2;
            // let rr = &r;
            //
            // If r is not in Use in &r, then it is dead there.
            Borrow {
                destination,
                source,
                ..
            } => {
                // Regardless of &x or &*x, consider x in Use.
                let (Place::Local(local) | Place::Deref(local)) = source;
                Self {
                    uses: [Some(local), None],
                    defs: Some(destination),
                }
            }

            // We consider both StorageLive and StorageDead to Def the local.
            StorageLive(local_id) | StorageDead(local_id) => Self {
                defs: Some(local_id),
                ..Self::EMPTY
            },

            // ConditionalJump depends on the local, so it is used.
            ConditionalJump { condition, .. } => Self {
                uses: [Some(condition), None],
                ..Self::EMPTY
            },

            UnaryOperation {
                operand, result, ..
            } => Self {
                uses: [Some(operand), None],
                defs: Some(result),
            },

            BinaryOperation {
                lhs, rhs, result, ..
            } => Self {
                uses: [Some(lhs), Some(rhs)],
                defs: Some(result),
            },

            Parameter { source_temp, .. } => Self {
                uses: [Some(source_temp), None],
                ..Self::EMPTY
            },

            ProcCall { result, .. } => Self {
                defs: Some(result),
                ..Self::EMPTY
            },

            Return(local_id) => Self {
                uses: [local_id, None],
                ..Self::EMPTY
            },

            // These do not generate anything.
            LabelDecl(_) | UnconditionalJump(_) | Nop => Self::EMPTY,
        }
    }

    /// Constructs a new [`InstUseDef`] from a basic block terminator yay!
    pub const fn from_terminator(terminator: &basic_block::BlockTerminator) -> Self {
        use BlockTerminator::*;

        match *terminator {
            Branch { condition, .. } => Self {
                uses: [Some(condition), None],
                ..Self::EMPTY
            },

            Return(local) => Self {
                uses: [local, None],
                ..Self::EMPTY
            },

            Jump(_) | Nop => Self::EMPTY,

            // An uninitialized block's UseDef set should not be computed.
            Uninit => {
                unreachable!()
            }
        }
    }
}

impl BlockUseDef {
    pub fn new(bb: &basic_block::BasicBlock, local_count: usize) -> Self {
        // Get the Use Def set of the block terminator.
        let terminator = InstUseDef::from_terminator(&bb.terminator);

        // For each instruction and the terminator generate the Use Def.
        let instructions: IndexVec<InstIdx, InstUseDef> = bb
            .instructions
            .iter()
            .map(InstUseDef::new)
            .chain(std::iter::once(terminator))
            .collect();

        // Use and Def set for the block.
        let mut uses = BitSet::new(local_count);
        let mut defs = BitSet::new(local_count);

        for set in &instructions {
            // Use(B) = U_{I\in B} (Use(I) \ U_{J\in B: J<I} Def(J)).
            for local in set.uses.into_iter().flatten() {
                if !defs.contains(local) {
                    uses.insert(local);
                }
            }

            // Def(B) = U_{I\in B} Def(I).
            if let Some(local) = set.defs {
                defs.insert(local);
            }
        }

        Self {
            instructions,
            uses,
            defs,
        }
    }

    #[must_use]
    #[inline(always)]
    pub fn at_inst(&self, inst_idx: InstIdx) -> &InstUseDef {
        &self.instructions[inst_idx]
    }
}

impl CfgUseDef {
    /// CFG wide UseDef sets.
    #[must_use]
    pub fn new(function: &kirie::FnDecl) -> Self {
        let local_count = function.locals.len();

        let blocks: IndexVec<BlockIdx, BlockUseDef> = function
            .instructions
            .blocks
            .iter()
            .map(|bb| BlockUseDef::new(bb, local_count))
            .collect();

        Self { blocks }
    }

    #[must_use]
    #[inline(always)]
    pub fn at_block(&self, block_idx: BlockIdx) -> &BlockUseDef {
        &self.blocks[block_idx]
    }

    #[must_use]
    #[inline(always)]
    pub fn at_location(&self, location: Location) -> &InstUseDef {
        self.at_block(location.block_idx).at_inst(location.inst_idx)
    }
}
