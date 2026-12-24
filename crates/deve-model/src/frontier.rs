//! Frontiers: a set of op IDs naming one version (`docs/architecture.md` §3).

use crate::OpId;
use std::collections::BTreeSet;

/// A version, named by a set of op IDs: the version contains those ops and
/// their whole causal past. The empty frontier is the empty document.
///
/// Stored as an ordered set, so iteration order and equality are
/// deterministic. A frontier used as an op's parents need not be an
/// antichain; the algorithms only rely on the closure it names.
#[derive(Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Frontier(BTreeSet<OpId>);

impl Frontier {
    pub(crate) fn from_set(ids: BTreeSet<OpId>) -> Self {
        Self(ids)
    }

    /// The empty version.
    pub fn root() -> Self {
        Self::default()
    }

    /// Whether this is the empty version.
    pub fn is_root(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether `id` is one of the named ops (not whether it is in the
    /// closure; that needs the op graph).
    pub fn contains(&self, id: &OpId) -> bool {
        self.0.contains(id)
    }

    /// The named ops, in ascending order.
    pub fn iter(&self) -> impl Iterator<Item = &OpId> {
        self.0.iter()
    }

    /// A bound on what the set holds on the heap: the nodes of a B-tree of
    /// this many names at their emptiest, spare room included. It describes
    /// the pinned toolchain's std, and a test holds it against the allocator.
    pub fn heap_bytes(&self) -> usize {
        if self.0.is_empty() {
            return 0;
        }
        // The parent pointer, two `u16` and eleven names.
        let leaf = (12 + 11 * size_of::<OpId>()).next_multiple_of(8);
        let nodes = 1 + (self.0.len() - 1) / 5;
        let inner = match nodes {
            1 => 0,
            _ => 1 + nodes.saturating_sub(3) / 6,
        };
        nodes * leaf + inner * 12 * size_of::<usize>()
    }

    /// Number of named ops.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether no op is named; same as [`Frontier::is_root`].
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl FromIterator<OpId> for Frontier {
    fn from_iter<I: IntoIterator<Item = OpId>>(iter: I) -> Self {
        Self(iter.into_iter().collect())
    }
}

impl<const N: usize> From<[OpId; N]> for Frontier {
    fn from(ids: [OpId; N]) -> Self {
        ids.into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order_and_dedup_are_canonical() {
        let a = Frontier::from([OpId::from_u64(2), OpId::from_u64(1), OpId::from_u64(2)]);
        let b = Frontier::from([OpId::from_u64(1), OpId::from_u64(2)]);
        assert_eq!(a, b);
        assert_eq!(a.len(), 2);
        assert!(Frontier::root().is_root());
    }
}
