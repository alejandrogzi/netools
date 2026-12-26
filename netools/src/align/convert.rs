// Copyright (c) 2026 Alejandro Gonzales-Irribarren <alejandrxgzi@gmail.com>
// Distributed under the terms of the GNU General Public License v3.0.

//! The alignments of a NET as axt, MAF or PAF.

use std::collections::BTreeMap;
use std::io::Write;
use std::ops::Range;

use chaintools::Block;
use chaintools::seq::align::{
    Aligned, KENT_MAX_GAP, MafRow, PafRecord, Scoring, Segment, write_maf_block,
};
use chaintools::seq::genome::Genome;

use super::chain::{ChainSet, PlacedBlock, PlacedChain, Side, gap, trim};
use super::subset::SectionPieces;
use crate::chainnet::{ChainNetError, Result};
use crate::model::Strand;
use crate::parallel::{map, write_in_order};

/// What to write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// Blocks of `netToAxt`.
    Axt,
    /// Blocks of `axtToMaf`.
    Maf,
    /// Lines of `lastz --format=paf:wfmash`, with `AS:i` and `cg:Z`.
    Paf,
}

/// Turns pieces of chains into alignments and writes them.
///
/// An alignment ends where both genomes have a gap at once, and at a gap longer
/// than `max_gap`. Scores are those of HOXD70 with 400 to open a gap and 30 for
/// each of its bases; soft-masked bases stay lower case.
#[derive(Debug, Clone)]
pub struct Converter<'a> {
    /// The genome the NET is drawn on.
    pub reference: &'a Genome,
    /// The other genome.
    pub query: &'a Genome,
    /// What to write.
    pub format: Format,
    /// The longest gap inside an alignment; `None` sets no limit.
    pub max_gap: Option<u32>,
    /// Write in the order of `axtSort`: by the name of the reference sequence,
    /// then by start, and what begins at one place in reverse. Otherwise the
    /// order is that of the NET.
    pub sort: bool,
    /// Stands before the names of the reference in MAF and PAF, e.g. `hg38.`.
    pub reference_prefix: Vec<u8>,
    /// Stands before the names of the query.
    pub query_prefix: Vec<u8>,
    /// Put the gaps in PAF where `paffy left_align --canonical` puts them.
    pub canonical_gaps: bool,
    /// Add the id of the chain to PAF as `ci:i`.
    pub chain_ids: bool,
}

/// One alignment, before its bases are known.
#[derive(Debug, Clone, Copy)]
struct Cut {
    /// The number of the chain.
    chain: u32,
    /// Its first block and the one after its last.
    blocks: (u32, u32),
    /// Where it begins and ends on the reference.
    start: u32,
    end: u32,
}

impl<'a> Converter<'a> {
    /// The settings under which axt is what `netToAxt` writes and MAF what
    /// `netToAxt | axtSort | axtToMaf` writes. PAF has no limit on gaps.
    pub fn new(format: Format, reference: &'a Genome, query: &'a Genome) -> Self {
        Self {
            reference,
            query,
            format,
            max_gap: (format != Format::Paf).then_some(KENT_MAX_GAP),
            sort: format == Format::Maf,
            reference_prefix: Vec::new(),
            query_prefix: Vec::new(),
            canonical_gaps: false,
            chain_ids: false,
        }
    }

    /// Writes the alignments of all sections and says how many there are.
    pub fn write(
        &self,
        sections: &[SectionPieces],
        chains: &ChainSet,
        out: &mut (impl Write + Send),
    ) -> Result<usize> {
        for chain in chains.chains() {
            self.check_sizes(chain)?;
        }
        let cuts = map(sections.iter().collect(), |section| {
            self.cuts(section, chains)
        });
        let mut cuts = cuts.into_iter().collect::<Result<Vec<_>>>()?;
        if self.sort {
            let mut named: Vec<(&[u8], Vec<Cut>)> = Vec::new();
            let mut order: Vec<usize> = (0..sections.len()).collect();
            order.sort_by_key(|&n| &sections[n].reference_name);
            for n in order {
                let name = &sections[n].reference_name;
                let more = std::mem::take(&mut cuts[n]);
                match named.last_mut() {
                    Some((last, cuts)) if *last == name.as_slice() => cuts.extend(more),
                    _ => named.push((name, more)),
                }
            }
            cuts = map(named, |(_, mut cuts)| {
                cuts.reverse();
                cuts.sort_by_key(|cut| cut.start);
                cuts
            });
        }
        // The comments before each alignment.
        let mut comments: BTreeMap<usize, Vec<u8>> = BTreeMap::new();
        let mut before = 0;
        for (n, section) in sections.iter().enumerate() {
            if !section.comments.is_empty() && self.format != Format::Paf {
                let text = comments.entry(before).or_default();
                for line in &section.comments {
                    text.extend_from_slice(line);
                    text.push(b'\n');
                }
            }
            if !self.sort {
                before += cuts[n].len();
            }
        }
        let cuts = cuts.concat();
        if self.format == Format::Maf {
            out.write_all(b"##maf version=1 scoring=blastz\n")?;
        }
        // Making it needs 256 kB of the stack. Threads that wait for each other can
        // have several groups of alignments on theirs, so it is made here.
        let scoring = Scoring::hoxd70();
        write_in_order(&cuts, 64, out, |first, cuts, text| {
            let mut scratch = Scratch::new(&scoring);
            for (n, cut) in cuts.iter().enumerate() {
                text.extend_from_slice(comments.get(&(first + n)).map_or(b"", |text| text));
                self.write_one(first + n, cut, chains, &mut scratch, text)?;
            }
            Ok::<_, ChainNetError>(())
        })?;
        out.write_all(comments.get(&cuts.len()).map_or(b"", |text| text))?;
        Ok(cuts.len())
    }

    fn check_sizes(&self, chain: &PlacedChain) -> Result<()> {
        for (side, genome, which) in [
            (&chain.reference, self.reference, "reference"),
            (&chain.query, self.query, "query"),
        ] {
            match genome.size(&side.name) {
                Some(size) if size == side.size => {}
                Some(size) => {
                    return Err(ChainNetError::SizeMismatch {
                        side: which,
                        chain_id: chain.id,
                        name: side.name.to_vec(),
                        chain_size: side.size,
                        configured_size: size,
                    });
                }
                None => {
                    return Err(ChainNetError::MissingSequence {
                        side: which,
                        chain_id: chain.id,
                        name: side.name.to_vec(),
                    });
                }
            }
        }
        Ok(())
    }

    /// The alignments of a section.
    fn cuts(&self, section: &SectionPieces, chains: &ChainSet) -> Result<Vec<Cut>> {
        let max_gap = self.max_gap.unwrap_or(u32::MAX);
        let mut cuts = Vec::new();
        for piece in &section.pieces {
            let (number, blocks) = chains.find(piece, &section.reference_name)?;
            let all = &chains.chains()[number].blocks;
            let mut first = blocks.start;
            for n in blocks.clone() {
                let last = n + 1 == blocks.end;
                if !last {
                    let (reference, query) = gap(all[n], all[n + 1]);
                    if (reference == 0 || query == 0) && reference.max(query) <= max_gap {
                        continue;
                    }
                }
                let start = all[first].reference.max(piece.stretch.start);
                let end = (all[n].reference + all[n].size).min(piece.stretch.end);
                // `netToAxt` writes an alignment without a pair of bases too, where a
                // block of 0 stands alone. In PAF it would have no CIGAR.
                let has_pairs = |block: &PlacedBlock| {
                    block.reference.max(start) < (block.reference + block.size).min(end)
                };
                if self.format != Format::Paf || all[first..=n].iter().any(has_pairs) {
                    cuts.push(Cut {
                        chain: number as u32,
                        blocks: (first as u32, n as u32 + 1),
                        start,
                        end,
                    });
                }
                first = n + 1;
            }
        }
        Ok(cuts)
    }

    fn write_one(
        &self,
        number: usize,
        cut: &Cut,
        chains: &ChainSet,
        scratch: &mut Scratch<'_>,
        out: &mut Vec<u8>,
    ) -> Result<()> {
        let chain = &chains.chains()[cut.chain as usize];
        let segment = scratch.take(chain, cut);
        self.reference.read(
            &chain.reference.name,
            segment.reference.clone(),
            &mut scratch.reference,
        )?;
        let reverse = chain.query.strand == Strand::Reverse;
        self.query.read_stranded(
            &chain.query.name,
            segment.query.clone(),
            reverse,
            &mut scratch.query,
        )?;
        let aligned = Aligned::new(
            &segment,
            &scratch.blocks,
            &scratch.reference,
            &scratch.query,
        );
        let score = aligned.score(scratch.scoring);
        if self.format != Format::Paf {
            aligned.rows(&mut scratch.rows.0, &mut scratch.rows.1);
        }
        match self.format {
            Format::Axt => {
                write!(out, "{number}")?;
                for (name, range) in [
                    (&chain.reference.name, &segment.reference),
                    (&chain.query.name, &segment.query),
                ] {
                    out.push(b' ');
                    out.extend_from_slice(name);
                    write!(out, " {} {}", range.start + 1, range.end)?;
                }
                writeln!(out, " {} {score}", chain.query.strand.as_char())?;
                for row in [&scratch.rows.0, &scratch.rows.1] {
                    out.extend_from_slice(row);
                    out.push(b'\n');
                }
                out.push(b'\n');
            }
            Format::Maf => {
                let rows = [
                    maf_row(
                        &self.reference_prefix,
                        &chain.reference,
                        &segment.reference,
                        &scratch.rows.0,
                    ),
                    maf_row(
                        &self.query_prefix,
                        &chain.query,
                        &segment.query,
                        &scratch.rows.1,
                    ),
                ];
                write_maf_block(out, score, &rows);
            }
            Format::Paf => {
                let names = [
                    [&self.reference_prefix, &*chain.reference.name].concat(),
                    [&self.query_prefix, &*chain.query.name].concat(),
                ];
                PafRecord {
                    reference_name: &names[0],
                    reference_size: chain.reference.size,
                    query_name: &names[1],
                    query_size: chain.query.size,
                    query_strand: strand(&chain.query),
                    segment: &segment,
                    score,
                    chain_id: self.chain_ids.then_some(chain.id),
                    cigar: &aligned.cigar(self.canonical_gaps),
                }
                .write(out)?;
            }
        }
        Ok(())
    }
}

fn maf_row<'a>(prefix: &'a [u8], side: &'a Side, range: &Range<u32>, text: &'a [u8]) -> MafRow<'a> {
    MafRow {
        prefix,
        name: &side.name,
        start: range.start,
        size: range.end - range.start,
        strand: strand(side),
        sequence_size: side.size,
        text,
    }
}

fn strand(side: &Side) -> chaintools::Strand {
    match side.strand {
        Strand::Forward => chaintools::Strand::Plus,
        Strand::Reverse => chaintools::Strand::Minus,
    }
}

/// Buffers that one alignment after the other uses.
struct Scratch<'a> {
    scoring: &'a Scoring,
    placed: Vec<PlacedBlock>,
    blocks: Vec<Block>,
    reference: Vec<u8>,
    query: Vec<u8>,
    rows: (Vec<u8>, Vec<u8>),
}

impl<'a> Scratch<'a> {
    fn new(scoring: &'a Scoring) -> Self {
        Self {
            scoring,
            placed: Vec::new(),
            blocks: Vec::new(),
            reference: Vec::new(),
            query: Vec::new(),
            rows: (Vec::new(), Vec::new()),
        }
    }

    /// Puts the blocks of an alignment into `blocks`.
    fn take(&mut self, chain: &PlacedChain, cut: &Cut) -> Segment {
        self.placed.clear();
        self.placed
            .extend_from_slice(&chain.blocks[cut.blocks.0 as usize..cut.blocks.1 as usize]);
        trim(&mut self.placed, &(cut.start..cut.end));
        self.blocks.clear();
        for (n, &block) in self.placed.iter().enumerate() {
            let next = self.placed.get(n + 1);
            let (gap_reference, gap_query) = next.map_or((0, 0), |&next| gap(block, next));
            self.blocks.push(Block {
                size: block.size,
                gap_reference,
                gap_query,
            });
        }
        let first = self.placed[0];
        let last = self.placed[self.placed.len() - 1];
        Segment {
            reference: first.reference..last.reference + last.size,
            query: first.query..last.query + last.size,
            blocks: 0..self.blocks.len(),
        }
    }
}
