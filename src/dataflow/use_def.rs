use crate::ir::kirie::LocalId;

/// Represents the use(I) and def(I) sets.
pub struct UseDef {
    /// uses(I) is the set of locals whose values are read.
    uses: [Option<LocalId>; 2],
    /// defs(I) is the set of variables whose values are written.
    defs: Option<LocalId>,
}

pub struct UseDefSets {}
