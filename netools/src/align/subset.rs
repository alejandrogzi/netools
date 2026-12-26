// Copyright (c) 2026 Alejandro Gonzales-Irribarren <alejandrxgzi@gmail.com>
// Distributed under the terms of the GNU General Public License v3.0.

//! The parts of chains that a NET uses.
//!
//! [`pieces`] lists them for one section, from the NET alone; a [`ChainSet`]
//! turns each into a chain. What comes out, and in which order, is what
//! `netChainSubset` writes, as found by running it.

use std::collections::HashMap;
use std::ops::Range;

use super::chain::{ChainSet, PlacedBlock, PlacedChain, Side};
use crate::chainnet::{ChainNetError, Result};
use crate::io::reader::{NetRef, NodeRef, comment_lines};
use crate::model::NetTypeKind;

/// Which parts of the chains to take.
#[derive(Debug, Clone, Default)]
pub struct SubsetOptions {
    /// Take the whole chain for every fill, as often as it has fills.
    pub whole_chains: bool,
    /// Cut a fill where another chain is inserted, that is, at each of its gaps
    /// that holds a fill.
    pub split_on_insert: bool,
    /// Take only fills with this `type`.
    pub net_type: Option<Vec<u8>>,
}

/// A stretch of the reference that one fill takes from one chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    /// The chain.
    pub chain_id: u64,
    /// The stretch, or everything for whole chains.
    pub stretch: Range<u32>,
    /// Of a [`Run`], what it has of the stretch: from its first base to that of the
    /// next run. The first one begins and the last one ends with the chain there.
    pub run: Option<Range<u32>>,
    /// How many fills lie around this one, itself included: 1 for the top.
    pub net_level: u16,
    /// The `type` of the fill, if it has a known one.
    pub syn_class: Option<NetTypeKind>,
    /// The score of the fill, rounded as it is printed; 0 if it has none.
    pub fill_score: i64,
}

impl Piece {
    /// The error if its chain has no block there.
    fn without_blocks(&self, reference_name: &[u8]) -> ChainNetError {
        let stretch = self.run.as_ref().unwrap_or(&self.stretch);
        ChainNetError::FillWithoutBlocks {
            chain_id: self.chain_id,
            sequence: reference_name.to_vec(),
            start: stretch.start,
            end: stretch.end,
        }
    }
}

/// Lists what the fills of a section take, parents before the fills in their
/// gaps. A fill is a record with a chain id other than zero.
pub fn pieces(net: &NetRef<'_>, options: &SubsetOptions) -> Vec<Piece> {
    let mut pieces = Vec::new();
    // Where the fills around the present record end in the preorder.
    let mut around: Vec<u32> = Vec::new();
    for node in net.preorder() {
        around.retain(|&end| node.id().get() < end);
        let attributes = node.attributes();
        let Some(chain_id) = attributes.chain_id().filter(|&id| id != 0) else {
            continue;
        };
        around.push(node.subtree_end());
        let net_type = attributes.net_type();
        if let Some(wanted) = &options.net_type
            && net_type.is_none_or(|net_type| net_type.as_bytes() != wanted.as_slice())
        {
            continue;
        }
        let mut piece = |stretch| {
            pieces.push(Piece {
                chain_id,
                stretch,
                run: None,
                net_level: u16::try_from(around.len()).unwrap_or(u16::MAX),
                syn_class: net_type.and_then(|net_type| net_type.kind()),
                fill_score: attributes
                    .alignment_score()
                    .map_or(0, |score| score.round_ties_even() as i64),
            });
        };
        if options.whole_chains {
            piece(0..u32::MAX);
            continue;
        }
        let mut start = node.reference_start();
        if options.split_on_insert {
            for gap in node.children().filter(NodeRef::has_children) {
                piece(start..gap.reference_start());
                start = gap.reference_end();
            }
        }
        piece(start..node.reference_end());
    }
    pieces
}

/// The pieces of one section, or of a part of it.
#[derive(Debug, Clone, Default)]
pub struct SectionPieces {
    /// The reference sequence.
    pub reference_name: Vec<u8>,
    /// What its fills take.
    pub pieces: Vec<Piece>,
    /// The comment lines of the NET that stand in it, and before the first section
    /// those at the start of the file.
    pub comments: Vec<Vec<u8>>,
}

impl SectionPieces {
    /// Lists the [`pieces`] of a section.
    pub fn new(net: &NetRef<'_>, options: &SubsetOptions) -> Self {
        Self {
            reference_name: net.reference_name_bytes().to_vec(),
            pieces: pieces(net, options),
            comments: Vec::new(),
        }
    }

    /// The same with the comment lines of its text. Both are as
    /// [`map_path`](crate::ReaderOptionsBuilder::map_path) gives them: without a
    /// section there are only comments.
    pub fn with_text(net: Option<&NetRef<'_>>, text: &[u8], options: &SubsetOptions) -> Self {
        let section = net.map(|net| Self::new(net, options));
        Self {
            comments: comment_lines(text).map(<[u8]>::to_vec).collect(),
            ..section.unwrap_or_default()
        }
    }
}

impl ChainSet {
    /// The number of the chain a piece is taken from, and which of its blocks
    /// reach into it.
    pub(crate) fn find(
        &self,
        piece: &Piece,
        reference_name: &[u8],
    ) -> Result<(usize, Range<usize>)> {
        let number = self
            .number(piece.chain_id)
            .ok_or(ChainNetError::MissingChain(piece.chain_id))?;
        let chain = &self.chains()[number];
        let blocks = chain.blocks_in(&piece.stretch);
        if blocks.is_empty() || *chain.reference.name != *reference_name {
            return Err(piece.without_blocks(reference_name));
        }
        Ok((number, blocks))
    }

    /// Cuts a piece of a section out of its chain. It is trimmed to its blocks, but
    /// a [`Run`] keeps the gap of the reference in which it ends, with a block of 0
    /// bases after it.
    ///
    /// Fails if the chain is missing, or has no block there: then the NET was
    /// not made from these chains.
    pub fn cut(&self, piece: &Piece, reference_name: &[u8]) -> Result<PlacedChain> {
        let (number, blocks) = self.find(piece, reference_name)?;
        let chain = &self.chains()[number];
        let part = match &piece.run {
            Some(run) => chain.between(&chain.blocks[blocks], run),
            None => chain.clip(piece.stretch.clone()),
        };
        part.ok_or_else(|| piece.without_blocks(reference_name))
    }

    /// Cuts a piece of a section into runs whose pairs of aligned bases are all
    /// in `best`, or all not in it. A pair is in `best` if its chain with the same
    /// id aligns the same two bases.
    ///
    /// A piece that is all of one kind stays as it is. If not, the runs have all of
    /// its reference: a gap in which one ends belongs to it.
    pub fn runs(&self, piece: &Piece, reference_name: &[u8], best: &ChainSet) -> Result<Vec<Run>> {
        let part = self.cut(piece, reference_name)?;
        let mut runs: Vec<Run> = Vec::new();
        let mut starts = Vec::new();
        for (stretch, held) in best.held(&part) {
            let bases = u64::from(stretch.end - stretch.start);
            match runs.last_mut() {
                Some(run) if run.held == held => run.bases += bases,
                before => {
                    starts.push(match before {
                        Some(_) => stretch.start,
                        None => part.reference.range.start,
                    });
                    runs.push(Run {
                        piece: piece.clone(),
                        held,
                        bases,
                    });
                }
            }
        }
        if runs.is_empty() {
            // Only blocks without a base.
            runs.push(Run {
                piece: piece.clone(),
                held: false,
                bases: 0,
            });
        }
        if runs.len() > 1 {
            // Each ends where the next one begins.
            let mut end = part.reference.range.end;
            for (run, start) in runs.iter_mut().zip(starts).rev() {
                run.piece.run = Some(start..end);
                end = start;
            }
        }
        Ok(runs)
    }

    /// The blocks of a chain, cut where the chain with the same id here begins or
    /// ceases to align the same pairs of bases, each with whether it does.
    fn held(&self, chain: &PlacedChain) -> Vec<(Range<u32>, bool)> {
        let place = |side: &Side| (side.name.clone(), side.strand);
        let same = |other: &&PlacedChain| {
            place(&other.reference) == place(&chain.reference)
                && place(&other.query) == place(&chain.query)
        };
        let others = self.get(chain.id).filter(same);
        let others = others.map_or(&[][..], |other| &other.blocks);
        let mut n = others.partition_point(|b| b.reference + b.size <= chain.reference.range.start);
        let mut held = Vec::new();
        for block in &chain.blocks {
            let (mut at, end) = (block.reference, block.reference + block.size);
            while at < end {
                while others.get(n).is_some_and(|b| b.reference + b.size <= at) {
                    n += 1;
                }
                let (to, is_held) = match others.get(n) {
                    Some(b) if b.reference <= at => {
                        let diagonal =
                            |b: &PlacedBlock| i64::from(b.query) - i64::from(b.reference);
                        (b.reference + b.size, diagonal(b) == diagonal(block))
                    }
                    Some(b) => (b.reference, false),
                    None => (end, false),
                };
                let to = to.min(end);
                held.push((at..to, is_held));
                at = to;
            }
        }
        held
    }
}

/// A part of a [`Piece`] whose aligned bases are all in other chains, or all not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    /// The part, as a piece of its own.
    pub piece: Piece,
    /// Whether its pairs of bases are in the other chains.
    pub held: bool,
    /// How many pairs it has.
    pub bases: u64,
}

/// The parts of the reference that a NET gives to each chain, to ask whether a
/// piece of another NET is among them.
///
/// The range of a fill includes its gaps, so this is not whether the chains of that
/// NET align the same bases: [`ChainSet::runs`] tells that.
#[derive(Debug, Default)]
pub struct Territory {
    /// Sorted by start for each chain; the fills of one chain never overlap.
    fills: HashMap<u64, Vec<Range<u32>>>,
}

impl Territory {
    /// Collects the fills of whole sections.
    pub fn new<'a>(nets: impl IntoIterator<Item = NetRef<'a>>) -> Self {
        let mut all = Self::default();
        for net in nets {
            for piece in pieces(&net, &SubsetOptions::default()) {
                let fills = all.fills.entry(piece.chain_id).or_default();
                fills.push(piece.stretch);
            }
        }
        all.sort();
        all
    }

    fn sort(&mut self) {
        for fills in self.fills.values_mut() {
            fills.sort_unstable_by_key(|fill| fill.start);
        }
    }

    /// Whether every block of the chain lies in fills of the same chain id.
    pub fn holds(&self, chain: &PlacedChain) -> bool {
        let Some(fills) = self.fills.get(&chain.id) else {
            return false;
        };
        chain.blocks.iter().all(|block| {
            let end = block.reference + block.size;
            let mut at = block.reference;
            let mut n = fills.partition_point(|fill| fill.end <= at);
            while at < end {
                match fills.get(n) {
                    Some(fill) if fill.start <= at => at = fill.end,
                    _ => return false,
                }
                n += 1;
            }
            true
        })
    }
}

/// Joins what was collected from the parts of a NET.
impl FromIterator<Territory> for Territory {
    fn from_iter<I: IntoIterator<Item = Territory>>(parts: I) -> Self {
        let mut all = Self::default();
        for part in parts {
            for (chain_id, fills) in part.fills {
                all.fills.entry(chain_id).or_default().extend(fills);
            }
        }
        all.sort();
        all
    }
}
