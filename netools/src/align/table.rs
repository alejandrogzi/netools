// Copyright (c) 2026 Alejandro Gonzales-Irribarren <alejandrxgzi@gmail.com>
// Distributed under the terms of the GNU General Public License v3.0.

//! Pieces of chains as the net layer of a chaintools table, from memory.
//!
//! The file is the one that `chaintools convert --to table --layer net` makes of the
//! chains and the `--net-info` of `netools subset`, byte for byte.

use std::path::Path;

use chaintools::table::{Layer, NetInfo, Part, SynClass, Writer};
use chaintools::{Block, ChainError, OwnedChainHeader};

use super::chain::{ChainSet, PlacedChain};
use super::subset::Piece;
use crate::chainnet::Result;
use crate::model::{NetTypeKind, Strand};
use crate::parallel::map;

/// How many pieces a thread cuts at a time.
const GROUP: usize = 256;

/// A piece on its way to a table.
#[derive(Debug, Clone, Copy)]
pub struct TablePiece<'a> {
    /// The sequence of the reference that it lies on.
    pub reference_name: &'a [u8],
    /// What it takes from its chain.
    pub piece: &'a Piece,
    /// Whether it is reciprocal best, if that is known.
    pub is_rbest: Option<bool>,
}

/// Cuts pieces out of their chains and writes them to `path` as the net layer of one
/// species. Says how many chains and rows the table has.
///
/// The pieces come in the order of the NET. No two of them may share a base of the
/// reference, so they are those of [`SubsetOptions::split_on_insert`]. `net_comments`
/// are the comment lines of the NET; those of the chains go along with `chains`.
///
/// The file gets its name when it is complete.
///
/// [`SubsetOptions::split_on_insert`]: super::SubsetOptions::split_on_insert
pub fn write_net_layer<P: AsRef<Path>>(
    path: P,
    chains: &ChainSet,
    pieces: &[TablePiece<'_>],
    net_comments: &[Vec<u8>],
) -> Result<(u64, u64)> {
    let lines = net_comments.iter().map(|line| {
        std::str::from_utf8(line)
            .map(str::to_owned)
            .map_err(|_| ChainError::Unsupported {
                msg: "a comment line of the NET is no UTF-8, which a table needs".into(),
            })
    });
    let mut writer = Writer::new(Layer::Net);
    writer.net_comments(lines.collect::<std::result::Result<_, _>>()?);

    let mut comments = Part::default();
    for line in chains.comments() {
        comments.comment(line);
    }
    writer.add(comments);
    let parts = map(pieces.chunks(GROUP).collect(), |pieces| -> Result<Part> {
        let mut part = Part::default();
        for piece in pieces {
            let chain = chains.cut(piece.piece, piece.reference_name)?;
            let (header, blocks) = chain_parts(&chain);
            part.chain(&header, &blocks)?;
            part.net(info(piece));
        }
        Ok(part)
    });
    for part in parts {
        writer.add(part?);
    }
    Ok(writer.finish(path.as_ref())?)
}

/// What the columns of the net layer say of a piece.
fn info(piece: &TablePiece<'_>) -> NetInfo {
    NetInfo {
        net_level: piece.piece.net_level,
        syn_class: match piece.piece.syn_class {
            Some(NetTypeKind::Top) => SynClass::Top,
            Some(NetTypeKind::Syn) => SynClass::Syn,
            Some(NetTypeKind::Inv) => SynClass::Inv,
            Some(NetTypeKind::NonSyn) => SynClass::NonSyn,
            None => SynClass::Unknown,
        },
        is_rbest: piece.is_rbest,
        fill_score: piece.piece.fill_score,
    }
}

/// A chain as chaintools has it.
fn chain_parts(chain: &PlacedChain) -> (OwnedChainHeader, Vec<Block>) {
    let strand = |strand| match strand {
        Strand::Forward => chaintools::Strand::Plus,
        Strand::Reverse => chaintools::Strand::Minus,
    };
    let (reference, query) = (&chain.reference, &chain.query);
    let header = OwnedChainHeader {
        offset: 0,
        score: chain.score,
        reference_name: reference.name.to_vec(),
        reference_size: reference.size,
        reference_strand: strand(reference.strand),
        reference_start: reference.range.start,
        reference_end: reference.range.end,
        query_name: query.name.to_vec(),
        query_size: query.size,
        query_strand: strand(query.strand),
        query_start: query.range.start,
        query_end: query.range.end,
        id: chain.id,
    };
    let gaps = chain.gaps().chain([(0, 0)]);
    let blocks = chain.blocks.iter().zip(gaps);
    let blocks = blocks.map(|(block, (gap_reference, gap_query))| Block {
        size: block.size,
        gap_reference,
        gap_query,
    });
    (header, blocks.collect())
}
