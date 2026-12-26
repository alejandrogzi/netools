// Copyright (c) 2026 Alejandro Gonzales-Irribarren <alejandrxgzi@gmail.com>
// Distributed under the terms of the GNU General Public License v3.0.

//! Synteny annotation: the `type`, `qOver`, `qFar` and `qDup` of every fill.
//!
//! The rules were derived from the published NET format and from the answers of
//! `netSyntenic` to small nets:
//!
//! * `type` is `top` for a fill without a parent, `nonSyn` if the parent gap
//!   lies on another query sequence, and otherwise `syn` or `inv` for the same
//!   or the opposite strand.
//! * `qOver` and `qFar` are the overlap of, and the distance between, the query
//!   ranges of a `syn` or `inv` fill and its parent gap. Other fills keep what
//!   they had.
//! * `qDup` counts the bases in the query range of a fill, its gaps included,
//!   that are used at least twice in the whole file. The use of a base is the
//!   number of fills over it minus the number of gaps over it, which is how
//!   often it is aligned as long as every gap lies inside its fill. (On the
//!   query side `chainNet` writes gaps of reverse-strand chains that do not.)
//!
//! A record is a fill if it has a chain id other than zero.

use std::collections::HashMap;
use std::sync::Arc;

use crate::io::reader::{NetStore, Reader};
use crate::model::attributes::{KnownAttr, NetTypeKind, NetTypeRepr};
use crate::model::ids::{NO_ATTRIBUTES, NO_NODE};
use crate::model::node::NetNode;
use crate::model::{Net, OwnedNet};

impl Reader<Net> {
    /// Annotate every fill with `type`, `qOver`, `qFar` and `qDup`.
    ///
    /// See the [module documentation](self) for the rules. Written with
    /// [`FieldOrder::Ucsc`](crate::FieldOrder::Ucsc) the result is what
    /// `netSyntenic` writes.
    pub fn annotate_synteny(&mut self) {
        annotate(&mut [Arc::make_mut(&mut self.store)]);
    }
}

/// Annotate the fills of sections that together are one NET file.
///
/// `qDup` depends on all sections, so pass all of them at once.
pub fn annotate_synteny(nets: &mut [OwnedNet]) {
    annotate(&mut nets.iter_mut().map(OwnedNet::store_mut).collect::<Vec<_>>());
}

/// The query range of a record.
#[derive(Clone, Copy)]
struct Interval {
    start: u32,
    end: u32,
}

impl Interval {
    fn of(node: &NetNode) -> Self {
        Self {
            start: node.query_start,
            end: node.query_start.saturating_add(node.query_size),
        }
    }
}

/// Whether the record counts as a fill.
fn is_fill(store: &NetStore, node: &NetNode) -> bool {
    node.attributes != NO_ATTRIBUTES && {
        let attributes = &store.attrs[node.attributes as usize];
        attributes.present.has(KnownAttr::ChainId) && attributes.chain_id != 0
    }
}

fn annotate(stores: &mut [&mut NetStore]) {
    // The number of each query sequence, and where its use changes.
    let mut numbers: HashMap<&[u8], usize> = HashMap::new();
    let mut changes: Vec<Vec<u64>> = Vec::new();
    let mut names: Vec<Vec<u32>> = Vec::with_capacity(stores.len());
    for store in stores.iter() {
        let store: &NetStore = store;
        let bytes = store.bytes();
        let mut last: Option<(&[u8], usize)> = None;
        let mut of_nodes = Vec::with_capacity(store.nodes.len());
        for node in &store.nodes {
            let name = node.query_name.resolve(bytes);
            let number = match last {
                Some((before, number)) if before == name => number,
                _ => *numbers.entry(name).or_insert_with(|| {
                    changes.push(Vec::new());
                    changes.len() - 1
                }),
            };
            last = Some((name, number));
            of_nodes.push(number as u32);

            let range = Interval::of(node);
            let more = u64::from(is_fill(store, node));
            changes[number].push(u64::from(range.start) << 1 | more);
            changes[number].push(u64::from(range.end) << 1 | (more ^ 1));
        }
        names.push(of_nodes);
    }

    let duplicated = map(changes, duplicated);
    for (store, names) in stores.iter_mut().zip(&names) {
        for n in 0..store.nodes.len() {
            let node = store.nodes[n];
            if !is_fill(store, &node) {
                continue;
            }
            let range = Interval::of(&node);
            let parent = (node.parent != NO_NODE).then(|| {
                (
                    store.nodes[node.parent as usize],
                    names[node.parent as usize],
                )
            });
            let attributes = &mut store.attrs[node.attributes as usize];
            let kind = match parent {
                None => NetTypeKind::Top,
                Some((_, name)) if name != names[n] => NetTypeKind::NonSyn,
                Some((gap, _)) => {
                    let gap_range = Interval::of(&gap);
                    let from = i64::from(range.start.max(gap_range.start));
                    let to = i64::from(range.end.min(gap_range.end));
                    let set = |size: i64| i32::try_from(size.max(0)).unwrap_or(i32::MAX);
                    attributes.set_i32(KnownAttr::QueryOver, set(to - from));
                    attributes.set_i32(KnownAttr::QueryFar, set(from - to));
                    if gap.query_strand == node.query_strand {
                        NetTypeKind::Syn
                    } else {
                        NetTypeKind::Inv
                    }
                }
            };
            attributes.net_type = NetTypeRepr::Known(kind);
            attributes.present.insert(KnownAttr::Type);
            let count = duplicated[names[n] as usize].within(range);
            attributes.set_i32(
                KnownAttr::QueryDup,
                i32::try_from(count).unwrap_or(i32::MAX),
            );
        }
    }
}

/// The parts of one query sequence that are used at least twice.
struct Duplicated {
    /// Disjoint and sorted, each with the number of bases in those before it.
    parts: Vec<(Interval, u64)>,
}

/// Finds them from the changes in use: a position times two, plus one if the
/// use grows there.
fn duplicated(mut changes: Vec<u64>) -> Duplicated {
    changes.sort_unstable();
    let mut parts: Vec<(Interval, u64)> = Vec::new();
    let mut before = 0;
    let mut used = 0_i64;
    let mut start = 0;
    for change in changes {
        let end = (change >> 1) as u32;
        if used >= 2 && start < end {
            match parts.last_mut() {
                Some((part, _)) if part.end == start => part.end = end,
                _ => parts.push((Interval { start, end }, before)),
            }
            before += u64::from(end - start);
        }
        start = end;
        used += if change & 1 == 1 { 1 } else { -1 };
    }
    Duplicated { parts }
}

impl Duplicated {
    /// How many of the bases below `position` are duplicated.
    fn below(&self, position: u32) -> u64 {
        let n = self
            .parts
            .partition_point(|(part, _)| part.start < position);
        match n.checked_sub(1).map(|n| self.parts[n]) {
            Some((part, before)) => before + u64::from(position.min(part.end) - part.start),
            None => 0,
        }
    }

    fn within(&self, range: Interval) -> u64 {
        self.below(range.end) - self.below(range.start)
    }
}

/// Applies `each` to every item, on several threads if there are any.
fn map<T: Send, R: Send>(items: Vec<T>, each: impl Fn(T) -> R + Sync + Send) -> Vec<R> {
    #[cfg(feature = "parallel")]
    {
        use rayon::prelude::*;
        items.into_par_iter().map(each).collect()
    }
    #[cfg(not(feature = "parallel"))]
    items.into_iter().map(each).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn annotated(text: &str) -> Vec<String> {
        let mut reader = Reader::<Net>::from_owned_bytes(text.as_bytes().to_vec()).unwrap();
        reader.annotate_synteny();
        let mut lines = Vec::new();
        for net in reader.nets() {
            for node in net.preorder() {
                let attributes = node.attributes();
                let int = |value: Option<i32>| value.map_or("-".to_owned(), |v| v.to_string());
                lines.push(format!(
                    "{} {} {} {}",
                    attributes
                        .net_type()
                        .map_or_else(|| "-".into(), |t| t.to_string()),
                    int(attributes.query_over()),
                    int(attributes.query_far()),
                    int(attributes.query_dup()),
                ));
            }
        }
        lines
    }

    /// The answers of `netSyntenic` to this net.
    #[test]
    fn overlap_distance_and_type() {
        let net = "net chr1 1000\n fill 1 100 q + 5 100 id 1 score 20 ali 10 qOver 5 qFar 6\n  \
                   gap 20 30 q + 25 30 qOver 3 qFar 4 qDup 7\n   \
                   fill 20 5 z - 60 5 id 3 score 5 ali 5 qOver 8 qFar 9\n   \
                   fill 27 5 q - 28 1 id 3 score 5 ali 5\n   \
                   fill 33 5 q - 55 1 id 3 score 5 ali 5\n   \
                   fill 40 5 q + 24 1 id 3 score 5 ali 5\n   \
                   fill 45 5 q - 23 1 id 3 score 5 ali 5\n   \
                   fill 45 5 q - 56 1 id 3 score 5 ali 5\n";
        assert_eq!(
            annotated(net),
            [
                "top 5 6 4",
                "- 3 4 7",
                "nonSyn 8 9 0",
                "inv 1 0 0",
                "inv 0 0 1",
                "syn 0 0 1",
                "inv 0 1 1",
                "inv 0 1 1"
            ]
        );
    }

    /// All answers of `netSyntenic`: a gap that reaches out of its fill takes
    /// from the others, and duplicates are counted over all sections.
    #[test]
    fn duplicates_over_the_whole_file() {
        let net = "net chr1 1000\n fill 1 100 q + 5 100 id 1 score 7 ali 5\n  \
                   gap 20 10 q + 95 30\n  gap 40 10 q + 25 40\n  gap 60 10 z + 15 20\n  \
                   gap 70 10 q + 30 5\nnet chr2 900\n fill 201 100 q + 5 200 id 2 score 7 ali 5\n";
        let lines = annotated(net);
        assert_eq!(lines[0], "top - - 50");
        assert_eq!(lines[5], "top - - 50");
    }

    #[test]
    fn gaps_take_from_every_fill() {
        let net = "net r 1000\n fill 201 100 q + 5 100 id 1\n fill 401 100 q + 5 100 id 7\n \
                   fill 501 100 q + 5 100 id 7\n  gap 610 20 q + 0 200\n   gap 610 10 q + 0 100\n";
        assert_eq!(annotated(net)[..3], ["top - - 5"; 3]);
    }

    #[test]
    fn a_fill_without_a_chain_is_none() {
        let net = "net chr1 1000\n fill 1 100 q + 5 100\n fill 401 100 q + 5 100 id 7\n";
        assert_eq!(annotated(net), ["- - - -", "top - - 0"]);
    }
}
