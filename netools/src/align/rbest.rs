// Copyright (c) 2026 Alejandro Gonzales-Irribarren <alejandrxgzi@gmail.com>
// Distributed under the terms of the GNU General Public License v3.0.

//! Reciprocal best chains and NETs, in memory.
//!
//! [`reciprocal_best`] does what the pipes of `doRecipBest.pl` do: it nets the
//! chains on the query, keeps what the NET uses, nets that on the reference, and
//! so leaves the pairs of bases that are best from both sides. The steps are
//! functions of their own: [`stitch`] (`chainStitchId`), [`PlacedChain::swap`]
//! (`chainSwap`), [`sort_by_score`] (`chainSort`) and [`pre_net`]
//! (`chainPreNet`).

use std::cmp::Reverse;
use std::collections::HashMap;
use std::ops::Range;

use super::chain::{ChainSet, PlacedChain};
use super::subset::{SubsetOptions, pieces};
use crate::algorithms::annotate_synteny;
use crate::chainnet::{
    ChainNetBuilder, ChainNetError, ChainNetOptions, NetSide, Result, SequenceSizes, SizeSource,
};
use crate::model::OwnedNet;
use crate::parallel::map;

/// What is best from both sides.
#[derive(Debug)]
pub struct ReciprocalBest {
    /// The NET on the reference (`<ref>.<query>.rbest.net`).
    pub reference_nets: Vec<OwnedNet>,
    /// The chains it was made from (`<ref>.<query>.rbest.chain`).
    pub reference_chains: Vec<PlacedChain>,
    /// The NET on the query (`<query>.<ref>.rbest.net`).
    pub query_nets: Vec<OwnedNet>,
    /// The same chains seen from the query (`<query>.<ref>.rbest.chain`).
    pub query_chains: Vec<PlacedChain>,
}

/// Finds the reciprocal best of the chains that a NET on the reference uses
/// (`<ref>.<query>.over.chain`, in any order).
pub fn reciprocal_best(
    over: Vec<PlacedChain>,
    reference_sizes: &SequenceSizes,
    query_sizes: &SequenceSizes,
) -> Result<ReciprocalBest> {
    // Best on the reference, seen from the query.
    let mut best = map(stitch(over)?, PlacedChain::swap);
    sort_by_score(&mut best);
    let query_nets = net(&best, query_sizes, reference_sizes)?;

    let best = ChainSet::new(best)?;
    let sections = map(query_nets.iter().collect(), |section| {
        let section = section.as_ref();
        pieces(&section, &SubsetOptions::default())
            .iter()
            .map(|piece| best.cut(piece, section.reference_name_bytes()))
            .collect::<Result<Vec<_>>>()
    });
    let mut parts = Vec::new();
    for section in sections {
        parts.extend(section?);
    }
    drop(best);
    let query_chains = stitch(parts)?;

    let mut reference_chains = map(query_chains.iter().collect(), |chain| chain.clone().swap());
    sort_by_score(&mut reference_chains);
    let reference_nets = net(&reference_chains, reference_sizes, query_sizes)?;
    Ok(ReciprocalBest {
        reference_nets,
        reference_chains,
        query_nets,
        query_chains,
    })
}

/// `chainPreNet | chainNet -minSpace=1 -minScore=0 | netSyntenic` on the
/// reference side of the chains.
fn net(
    chains: &[PlacedChain],
    reference_sizes: &SequenceSizes,
    query_sizes: &SequenceSizes,
) -> Result<Vec<OwnedNet>> {
    let kept = pre_net(
        chains,
        reference_sizes,
        query_sizes,
        &PreNetOptions::default(),
    )?;
    let options = ChainNetOptions {
        min_space: 1,
        min_fill: 0,
        min_score: 0.0,
        side: NetSide::ReferenceOnly,
        ..ChainNetOptions::default()
    };
    let mut nets = ChainNetBuilder::new(options)
        .reference_sizes(SizeSource::Provided(reference_sizes.clone()))
        .query_sizes(SizeSource::Provided(query_sizes.clone()))
        .build_placed(&kept)?
        .into_reference();
    annotate_synteny(&mut nets);
    Ok(nets)
}

/// Joins the parts of each chain id into one chain, as `chainStitchId` does. Its
/// score is the sum of theirs. The result is sorted by falling score, and by
/// rising id among equals.
///
/// Fails if parts of one id lie on different sequences or strands, or are not
/// one after the other on both.
pub fn stitch(chains: Vec<PlacedChain>) -> Result<Vec<PlacedChain>> {
    let mut parts: Vec<Vec<PlacedChain>> = Vec::new();
    let mut by_id: HashMap<u64, usize> = HashMap::new();
    for chain in chains {
        let n = *by_id.entry(chain.id).or_insert_with(|| {
            parts.push(Vec::new());
            parts.len() - 1
        });
        parts[n].push(chain);
    }
    let mut joined = map(parts, join).into_iter().collect::<Result<Vec<_>>>()?;
    joined.sort_by_key(|chain| (Reverse(chain.score), chain.id));
    Ok(joined)
}

/// Joins chains that are parts of one.
fn join(mut parts: Vec<PlacedChain>) -> Result<PlacedChain> {
    parts.sort_by_key(|part| part.reference.range.start);
    let mut parts = parts.into_iter();
    let mut whole = parts.next().expect("a group has a chain");
    for part in parts {
        let fail = |reason| {
            Err(ChainNetError::Unjoinable {
                chain_id: part.id,
                reason,
            })
        };
        for (side, next) in [
            (&mut whole.reference, &part.reference),
            (&mut whole.query, &part.query),
        ] {
            if (&side.name, side.strand, side.size) != (&next.name, next.strand, next.size) {
                return fail("they lie on different sequences or strands");
            }
            if side.range.end > next.range.start {
                return fail("they overlap or are out of order");
            }
            side.range.end = next.range.end;
        }
        whole.score += part.score;
        whole.blocks.extend(part.blocks);
    }
    Ok(whole)
}

/// Sorts by falling score. Equal scores come out in the reverse of their order,
/// as from `chainSort`.
pub fn sort_by_score(chains: &mut [PlacedChain]) {
    chains.reverse();
    chains.sort_by_key(|chain| Reverse(chain.score));
}

/// Options of [`pre_net`].
#[derive(Debug, Clone, Copy)]
pub struct PreNetOptions {
    /// How many bases on both sides of a block count as used as well.
    pub pad: u32,
    /// Keep chains to query sequences with `_hap` or `_alt` in the name.
    pub include_haplotypes: bool,
}

impl Default for PreNetOptions {
    fn default() -> Self {
        Self {
            pad: 1,
            include_haplotypes: false,
        }
    }
}

/// Leaves out the chains that cannot be in a NET, as `chainPreNet` does: those
/// that cover no base which the chains before them left free, on either side.
/// The chains have to come with falling scores.
///
/// Like that program it takes the blocks of a query on the reverse strand at the
/// positions in the chain, which count from the other end. This can keep a chain
/// too many or drop one, and the output is only the same if it is done alike.
pub fn pre_net<'a>(
    chains: &'a [PlacedChain],
    reference_sizes: &SequenceSizes,
    query_sizes: &SequenceSizes,
    options: &PreNetOptions,
) -> Result<Vec<&'a PlacedChain>> {
    let mut reference = Used::new(reference_sizes);
    let mut query = Used::new(query_sizes);
    let mut kept = Vec::new();
    for chain in chains {
        let reference = reference.of(chain.id, "reference", &chain.reference)?;
        let query = query.of(chain.id, "query", &chain.query)?;
        if !options.include_haplotypes && crate::algorithms::filter::is_haplotype(&chain.query.name)
        {
            continue;
        }
        let new = chain.blocks.iter().any(|block| {
            reference.has_free(block.reference..block.reference + block.size)
                || query.has_free(block.query..block.query + block.size)
        });
        if !new {
            continue;
        }
        for block in &chain.blocks {
            for (used, start) in [
                (&mut *reference, block.reference),
                (&mut *query, block.query),
            ] {
                let end = start + block.size;
                used.mark(start.saturating_sub(options.pad)..end.saturating_add(options.pad));
            }
        }
        kept.push(chain);
    }
    Ok(kept)
}

/// The bases of a genome that are used already, for the sequences seen so far.
struct Used<'a> {
    sizes: &'a SequenceSizes,
    sequences: Vec<Option<Bits>>,
}

/// A bit for each base of a sequence.
struct Bits {
    size: u32,
    words: Vec<u64>,
}

impl<'a> Used<'a> {
    fn new(sizes: &'a SequenceSizes) -> Self {
        Self {
            sizes,
            sequences: sizes.entries().iter().map(|_| None).collect(),
        }
    }

    fn of(&mut self, chain_id: u64, side: &'static str, of: &super::Side) -> Result<&mut Bits> {
        crate::chainnet::validate_size(self.sizes, side, chain_id, &of.name, of.size)?;
        let sequence = self.sizes.get(&of.name).expect("it has a size");
        let bits = &mut self.sequences[sequence.ordinal as usize];
        Ok(bits.get_or_insert_with(|| Bits {
            size: of.size,
            words: vec![0; (of.size as usize).div_ceil(64)],
        }))
    }
}

impl Bits {
    /// Applies `each` to the words of a range, with the bits that lie in it.
    fn words(range: Range<u32>) -> impl Iterator<Item = (usize, u64)> {
        let (first, last) = (range.start / 64, range.end.div_ceil(64));
        (first..last).map(move |word| {
            let from = range.start.saturating_sub(64 * word);
            let to = (range.end - 64 * word).min(64);
            (word as usize, u64::MAX >> (64 - (to - from)) << from)
        })
    }

    fn has_free(&self, range: Range<u32>) -> bool {
        !range.is_empty() && Self::words(range).any(|(word, bits)| self.words[word] & bits != bits)
    }

    fn mark(&mut self, range: Range<u32>) {
        let range = range.start..range.end.min(self.size);
        if !range.is_empty() {
            for (word, bits) in Self::words(range) {
                self.words[word] |= bits;
            }
        }
    }
}
