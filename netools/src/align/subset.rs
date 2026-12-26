// Copyright (c) 2026 Alejandro Gonzales-Irribarren <alejandrxgzi@gmail.com>
// Distributed under the terms of the GNU General Public License v3.0.

//! The parts of chains that a NET uses.
//!
//! [`pieces`] lists them for one section, from the NET alone; a [`ChainSet`]
//! turns each into a chain. What comes out, and in which order, is what
//! `netChainSubset` writes, as found by running it.

use std::collections::HashMap;
use std::ops::Range;

use super::chain::{ChainSet, PlacedChain};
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
    /// How many fills lie around this one, itself included: 1 for the top.
    pub net_level: u16,
    /// The `type` of the fill, if it has a known one.
    pub syn_class: Option<NetTypeKind>,
    /// The score of the fill, rounded as it is printed; 0 if it has none.
    pub fill_score: i64,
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
            return Err(ChainNetError::FillWithoutBlocks {
                chain_id: piece.chain_id,
                sequence: reference_name.to_vec(),
                start: piece.stretch.start,
                end: piece.stretch.end,
            });
        }
        Ok((number, blocks))
    }

    /// Cuts a piece of a section out of its chain.
    ///
    /// Fails if the chain is missing, or has no block there: then the NET was
    /// not made from these chains.
    pub fn cut(&self, piece: &Piece, reference_name: &[u8]) -> Result<PlacedChain> {
        let (number, _) = self.find(piece, reference_name)?;
        let part = self.chains()[number].clip(piece.stretch.clone());
        Ok(part.expect("a block reaches into the piece"))
    }
}

/// The parts of the reference that a NET gives to each chain, to ask whether a
/// piece of another NET is among them.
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
