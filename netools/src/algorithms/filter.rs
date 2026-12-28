// Copyright (c) 2026 Alejandro Gonzales-Irribarren <alejandrxgzi@gmail.com>
// Distributed under the terms of the GNU General Public License v3.0.

//! Predicate-based, tree-aware filtering.
//!
//! Filtering a hierarchy requires explicit semantics: see [`TreeFilterPolicy`].
//! A predicate is compiled once and evaluated per record; filtering performs one
//! preorder pass and rebuilds a compact arena.

use std::collections::HashSet;

use crate::io::reader::NetRef;
use crate::model::node::NetNode;
use crate::model::owned::{OwnedNet, build_selected};
use crate::model::{
    AttributeView, ChainId, Coord, KnownAttr, NetRange, NetTypeKind, NodeKind, Strand,
};

/// How the tree is reshaped when a record fails the predicate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TreeFilterPolicy {
    /// Remove a failing record and its entire subtree. The default and the
    /// UCSC-compatible behaviour.
    #[default]
    Prune,
    /// Keep every matching record and all ancestors needed to preserve its path.
    RetainAncestors,
    /// Remove a failing record but reattach retained descendants to the nearest
    /// retained ancestor. May produce non-canonical structure.
    Promote,
}

/// What the fills of a syntenic NET have to be, with the defaults of `netFilter`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SyntenyThresholds {
    /// The score that is enough for a fill of the type `top`.
    pub min_top_score: f64,
    /// The score that is enough for any fill, together with the next two.
    pub min_score: f64,
    /// The size on the reference.
    pub min_size: Coord,
    /// The aligned bases.
    pub min_ali: u32,
    /// How far a fill may be from the gap around it, on the query (`qFar`).
    pub max_far: u32,
}

impl Default for SyntenyThresholds {
    fn default() -> Self {
        Self {
            min_top_score: 300_000.0,
            min_score: 200_000.0,
            min_size: 20_000,
            min_ali: 10_000,
            max_far: 200_000,
        }
    }
}

/// Which fills are kept by their synteny. Gaps pass.
///
/// The rules were derived from the answers of UCSC's `netFilter` to small nets. They
/// need the `type` of every fill, which [`annotate_synteny`](crate::annotate_synteny)
/// gives; a fill without one does not pass. A missing `score` or `ali` is 0, and a
/// missing `qFar` is near.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SyntenyRule {
    /// Any of these (`netFilter -syn`):
    ///
    /// * a large fill: its score, its size on the reference and its aligned bases all
    ///   reach their thresholds;
    /// * type `top`, and the score reaches that for `top`;
    /// * near the gap around it: neither `top` nor `nonSyn`, and `qFar` is not more
    ///   than its threshold.
    Syntenic(SyntenyThresholds),
    /// None of these (`netFilter -nonsyn`).
    NonSyntenic(SyntenyThresholds),
    /// At least 50 aligned bases, or 15 in a fill that is neither `top` nor `nonSyn`
    /// and at most 1,000 bases from the gap around it (`netFilter -chimpSyn`).
    Chimp,
}

impl SyntenyRule {
    /// Whether a fill of this size on the reference passes.
    pub(crate) fn passes(&self, size: Coord, attributes: &AttributeView<'_>) -> bool {
        let Some(net_type) = attributes.net_type().map(|net_type| net_type.kind()) else {
            return false;
        };
        let score = attributes.alignment_score().unwrap_or(0.0);
        let bases = attributes.aligned_bases().unwrap_or(0);
        let is_near = |max: u32| {
            let far = attributes.query_far().unwrap_or(0);
            !matches!(net_type, Some(NetTypeKind::Top | NetTypeKind::NonSyn))
                && i64::from(far) <= i64::from(max)
        };
        let is_syntenic = |least: &SyntenyThresholds| {
            let is_large =
                score >= least.min_score && size >= least.min_size && bases >= least.min_ali;
            let is_top = net_type == Some(NetTypeKind::Top) && score >= least.min_top_score;
            is_large || is_top || is_near(least.max_far)
        };
        match self {
            SyntenyRule::Syntenic(least) => is_syntenic(least),
            SyntenyRule::NonSyntenic(least) => !is_syntenic(least),
            SyntenyRule::Chimp => bases >= 50 || (bases >= 15 && is_near(1000)),
        }
    }
}

/// Whether a sequence is another version of a part of a chromosome, by its name.
pub(crate) fn is_haplotype(name: &[u8]) -> bool {
    name.windows(4)
        .any(|window| window == b"_hap" || window == b"_alt")
}

/// Whether a record with these attributes is a fill for the UCSC programs.
#[inline]
pub(crate) fn has_chain(attributes: &AttributeView<'_>) -> bool {
    attributes.chain_id().is_some_and(|id| id != 0)
}

/// A compiled record predicate. All set conditions must hold (logical AND); an
/// unset condition always passes.
#[derive(Debug, Clone, Default)]
pub struct NetPredicate {
    /// Accepted record kinds.
    pub kinds: Option<HashSet<NodeKind>>,
    /// Accepted names of the reference sequence, which
    /// [`matches_reference`](Self::matches_reference) looks at.
    pub reference_names: Option<HashSet<Vec<u8>>>,
    /// Refused names of the reference sequence.
    pub not_reference_names: Option<HashSet<Vec<u8>>>,
    /// Accepted query names.
    pub query_names: Option<HashSet<Vec<u8>>>,
    /// Refused query names.
    pub not_query_names: Option<HashSet<Vec<u8>>>,
    /// Refuse sequences whose name ends in `_random` or begins with `chrU`.
    pub no_random: bool,
    /// Refuse sequences with `_hap` or `_alt` in the name.
    pub no_haplotypes: bool,
    /// Accepted strand.
    pub strand: Option<Strand>,
    /// Accepted chain ids.
    pub chain_ids: Option<HashSet<ChainId>>,
    /// Accepted `type` values (as raw bytes).
    pub types: Option<HashSet<Vec<u8>>>,
    /// Minimum depth.
    pub min_depth: Option<u16>,
    /// Maximum depth.
    pub max_depth: Option<u16>,
    /// Minimum reference size.
    pub min_reference_size: Option<Coord>,
    /// Maximum reference size.
    pub max_reference_size: Option<Coord>,
    /// Minimum query size.
    pub min_query_size: Option<Coord>,
    /// Minimum reference size of a gap. Fills pass.
    pub min_gap: Option<Coord>,
    /// Minimum score.
    pub min_score: Option<f64>,
    /// Maximum score.
    pub max_score: Option<f64>,
    /// Minimum aligned bases.
    pub min_ali: Option<u32>,
    /// Maximum aligned bases.
    pub max_ali: Option<u32>,
    /// Reference interval the record must overlap.
    pub reference_overlap: Option<NetRange>,
    /// Query interval the record must overlap.
    pub query_overlap: Option<NetRange>,
    /// Where the record must start on the reference.
    pub reference_start: Option<NetRange>,
    /// Where the record must end on the reference.
    pub reference_end: Option<NetRange>,
    /// Where the record must start on the query.
    pub query_start: Option<NetRange>,
    /// Where the record must end on the query.
    pub query_end: Option<NetRange>,
    /// Attributes that must be present.
    pub require_attributes: Vec<KnownAttr>,
    /// Attributes that must be absent.
    pub forbid_attributes: Vec<KnownAttr>,
    /// What fills must be by their synteny.
    pub synteny: Option<SyntenyRule>,
    /// Judge as `netFilter` does. A record is a gap if it has no chain id. Gaps pass
    /// what is said of sizes, places, scores, aligned bases, and random sequences and
    /// haplotypes. A missing score or count of bases is 0.
    pub ucsc: bool,
}

impl NetPredicate {
    /// A predicate that accepts every record.
    pub fn new() -> NetPredicate {
        NetPredicate::default()
    }

    /// Whether the section of a reference sequence is looked at at all, by its name.
    pub fn matches_reference(&self, name: &[u8]) -> bool {
        self.reference_names
            .as_ref()
            .is_none_or(|names| names.contains(name))
            && !self
                .not_reference_names
                .as_ref()
                .is_some_and(|names| names.contains(name))
            && self.takes_kind_of(name)
    }

    /// Whether a sequence is none that is refused as random or a haplotype.
    #[inline]
    fn takes_kind_of(&self, name: &[u8]) -> bool {
        let is_random = |name: &[u8]| name.ends_with(b"_random") || name.starts_with(b"chrU");
        !(self.no_random && is_random(name) || self.no_haplotypes && is_haplotype(name))
    }

    /// Whether `node` satisfies every set condition on records.
    pub fn matches(&self, node: &crate::io::reader::NodeRef<'_>) -> bool {
        let (name, attrs) = (node.query_name_bytes(), node.attributes());
        self.matches_but_for_synteny(node.node(), name, &attrs)
            && self.matches_synteny(node.node(), &attrs)
    }

    /// Whether the synteny rule keeps a record, if there is one.
    #[inline]
    pub(crate) fn matches_synteny(&self, node: &NetNode, attrs: &AttributeView<'_>) -> bool {
        self.synteny
            .is_none_or(|rule| !has_chain(attrs) || rule.passes(node.reference_size, attrs))
    }

    /// Whether a record satisfies every other condition.
    pub(crate) fn matches_but_for_synteny(
        &self,
        node: &NetNode,
        query_name: &[u8],
        attrs: &AttributeView<'_>,
    ) -> bool {
        let is_fill = has_chain(attrs);
        let kind = match (self.ucsc, is_fill) {
            (false, _) => node.kind,
            (true, true) => NodeKind::Fill,
            (true, false) => NodeKind::Gap,
        };
        if let Some(kinds) = &self.kinds
            && !kinds.contains(&kind)
        {
            return false;
        }
        if let Some(names) = &self.query_names
            && !names.contains(query_name)
        {
            return false;
        }
        if let Some(names) = &self.not_query_names
            && names.contains(query_name)
        {
            return false;
        }
        if let Some(strand) = self.strand
            && node.query_strand != strand
        {
            return false;
        }
        if let Some(min) = self.min_depth
            && node.depth < min
        {
            return false;
        }
        if let Some(max) = self.max_depth
            && node.depth > max
        {
            return false;
        }
        if let Some(ids) = &self.chain_ids {
            match attrs.chain_id() {
                Some(id) if ids.contains(&id) => {}
                _ => return false,
            }
        }
        if let Some(types) = &self.types {
            match attrs.net_type() {
                Some(t) if types.contains(t.as_bytes()) => {}
                _ => return false,
            }
        }
        for attr in &self.require_attributes {
            if !attrs.has(*attr) {
                return false;
            }
        }
        for attr in &self.forbid_attributes {
            if attrs.has(*attr) {
                return false;
            }
        }

        if let Some(min) = self.min_gap
            && !is_fill
            && node.reference_size < min
        {
            return false;
        }
        if self.ucsc && !is_fill {
            return true;
        }

        if !self.takes_kind_of(query_name) {
            return false;
        }
        let range = |start: Coord, size| NetRange::new(start, start.saturating_add(size));
        let reference = range(node.reference_start, node.reference_size);
        let query = range(node.query_start, node.query_size);
        if let Some(min) = self.min_reference_size
            && node.reference_size < min
        {
            return false;
        }
        if let Some(max) = self.max_reference_size
            && node.reference_size > max
        {
            return false;
        }
        if let Some(overlap) = self.reference_overlap
            && !reference.overlaps(overlap)
        {
            return false;
        }
        if let Some(min) = self.min_query_size
            && node.query_size < min
        {
            return false;
        }
        if let Some(overlap) = self.query_overlap
            && !query.overlaps(overlap)
        {
            return false;
        }
        for (range, place) in [
            (self.reference_start, reference.start),
            (self.reference_end, reference.end),
            (self.query_start, query.start),
            (self.query_end, query.end),
        ] {
            if range.is_some_and(|range| !range.contains(place)) {
                return false;
            }
        }

        let none = self.ucsc.then_some(0);
        let score = attrs.alignment_score().or(none.map(f64::from));
        let bases = attrs.aligned_bases().or(none);
        if let Some(min) = self.min_score
            && score.is_none_or(|s| s < min)
        {
            return false;
        }
        if let Some(max) = self.max_score
            && score.is_none_or(|s| s > max)
        {
            return false;
        }
        if let Some(min) = self.min_ali
            && bases.is_none_or(|a| a < min)
        {
            return false;
        }
        if let Some(max) = self.max_ali
            && bases.is_none_or(|a| a > max)
        {
            return false;
        }
        true
    }
}

impl NetRef<'_> {
    /// Filter this section by `predicate` under `policy`, returning a new owned
    /// section.
    pub fn filter(&self, predicate: &NetPredicate, policy: TreeFilterPolicy) -> OwnedNet {
        let count = self.len();
        let base: Vec<bool> = self.preorder().map(|n| predicate.matches(&n)).collect();

        // Local parent index (or NO_PARENT) for each node, for policy propagation.
        const NO_PARENT: u32 = u32::MAX;
        let node_start = self.node_range().start;
        let parent_local: Vec<u32> = self
            .preorder()
            .map(|n| n.parent().map_or(NO_PARENT, |p| p.id().get() - node_start))
            .collect();

        let keep = match policy {
            TreeFilterPolicy::Promote => base,
            TreeFilterPolicy::Prune => {
                let mut keep = vec![false; count];
                for i in 0..count {
                    let parent_ok = match parent_local[i] {
                        NO_PARENT => true,
                        p => keep[p as usize],
                    };
                    keep[i] = base[i] && parent_ok;
                }
                keep
            }
            TreeFilterPolicy::RetainAncestors => {
                let mut keep = base;
                for i in (0..count).rev() {
                    if keep[i] && parent_local[i] != NO_PARENT {
                        keep[parent_local[i] as usize] = true;
                    }
                }
                keep
            }
        };

        OwnedNet::from_store(build_selected(self.store, self.id, &keep))
    }
}
