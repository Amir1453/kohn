//! Provides a typed [`BitSet`], similar to how IndexVec provides a typed vector.

use std::marker::PhantomData;

use fixedbitset::FixedBitSet;

/// A typed wrapper around [`FixedBitSet`].
/// This prevents mismatching `LoanId` with `LocalId`, for example.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BitSet<T: Into<usize>> {
    /// The underlying growable bitset, provided by a crate.
    bits: FixedBitSet,
    /// We need phantom-san because of Rust sheningans.
    phantom_data: PhantomData<T>,
}

impl<T: Into<usize>> BitSet<T> {
    /// Creates an empty set with valid indices in `0..domain_size`.
    pub fn new(domain_size: usize) -> Self {
        Self {
            bits: FixedBitSet::with_capacity(domain_size),
            phantom_data: PhantomData,
        }
    }

    /// Returns the number of possible indices, including unset bits.
    #[inline]
    pub fn domain_size(&self) -> usize {
        self.bits.len()
    }

    /// Returns whether no indices are present in the set.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.bits.is_clear()
    }

    /// Removes all indices while preserving the domain size.
    #[inline]
    pub fn clear(&mut self) {
        self.bits.clear();
    }

    #[inline]
    pub fn insert(&mut self, bit: T) {
        self.bits.insert(bit.into());
    }

    #[inline]
    pub fn remove(&mut self, bit: T) {
        self.bits.remove(bit.into());
    }

    #[inline]
    pub fn contains(&self, bit: T) -> bool {
        self.bits.contains(bit.into())
    }

    #[inline]
    pub fn union_with(&mut self, other: &Self) {
        self.bits.union_with(&other.bits);
    }

    #[inline]
    pub fn difference_with(&mut self, other: &Self) {
        self.bits.difference_with(&other.bits);
    }

    #[inline]
    pub fn intersect_with(&mut self, other: &Self) {
        self.bits.intersect_with(&other.bits);
    }

    /// Iterates over the set's typed indices in ascending order.
    pub fn iter(&self) -> impl Iterator<Item = T>
    where
        T: From<usize>,
    {
        self.bits.ones().map(T::from)
    }
}

impl<T: Copy + Into<usize>> petgraph::visit::VisitMap<T> for BitSet<T> {
    fn visit(&mut self, node: T) -> bool {
        !self.bits.put(node.into())
    }

    fn is_visited(&self, node: &T) -> bool {
        self.contains(*node)
    }

    fn unvisit(&mut self, node: T) -> bool {
        let visited = self.contains(node);
        self.remove(node);
        visited
    }
}
