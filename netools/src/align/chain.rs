// Copyright (c) 2026 Alejandro Gonzales-Irribarren <alejandrxgzi@gmail.com>
// Distributed under the terms of the GNU General Public License v3.0.

//! Chains whose blocks know where they are, so that a part is found by search.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use chaintools::{Block, StreamItem, StreamingReader};

use crate::chainnet::{ChainNetError, Result};
use crate::io::reader::open_path;
use crate::model::Strand;
use crate::parallel::map;

/// A block without gaps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlacedBlock {
    /// Where it begins on the reference.
    pub reference: u32,
    /// Where it begins on the query, on the strand of the chain.
    pub query: u32,
    /// Its length on both.
    pub size: u32,
}

/// One of the two sequences of a chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Side {
    /// The sequence.
    pub name: Arc<[u8]>,
    /// Its whole length.
    pub size: u32,
    /// The strand on which `range` counts.
    pub strand: Strand,
    /// What the chain covers.
    pub range: Range<u32>,
}

/// A chain with the positions of its blocks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacedChain {
    /// The id of the chain.
    pub id: u64,
    /// Its score.
    pub score: i64,
    /// The side the NET is drawn on, always on the forward strand.
    pub reference: Side,
    /// The other side.
    pub query: Side,
    /// At least one, in the order of both sides.
    pub blocks: Vec<PlacedBlock>,
}

impl PlacedChain {
    /// The part of the chain inside a stretch of the reference, trimmed to its
    /// blocks, or `None` if no block lies there.
    ///
    /// The score is the share of the whole that the reference span of the part
    /// has in the span of the chain, rounded as `netChainSubset` does.
    pub fn clip(&self, stretch: Range<u32>) -> Option<PlacedChain> {
        let mut blocks = self.blocks[self.blocks_in(&stretch)].to_vec();
        trim(&mut blocks, &stretch);
        if blocks.is_empty() {
            return None;
        }
        let mut part = self.part(blocks, self.score);
        if !self.is_in(&stretch) {
            part.score = self.share(&part.reference.range);
        }
        Some(part)
    }

    /// What is between two cuts, of a part with these blocks: `run` begins with the
    /// part or at a base of it, and ends with the part or where the next run begins.
    ///
    /// If the cut at its end is in a gap of the reference, a block of 0 bases follows
    /// the gap. The score is for the span from its first base to its last; without a
    /// base there is no such part.
    pub(crate) fn between(&self, blocks: &[PlacedBlock], run: &Range<u32>) -> Option<PlacedChain> {
        let end = |block: &PlacedBlock| block.reference + block.size;
        // Blocks of 0 bases belong to it at the ends of the part, not at a cut.
        let first = match blocks.first() {
            Some(block) if block.reference < run.start => {
                blocks.partition_point(|block| end(block) <= run.start)
            }
            _ => 0,
        };
        let last = match blocks.last() {
            Some(block) if end(block) > run.end => {
                blocks.partition_point(|block| block.reference < run.end)
            }
            _ => blocks.len(),
        };
        let mut kept = blocks.get(first..last)?.to_vec();
        if run.is_empty() {
            return None;
        }
        trim(&mut kept, run);
        if let Some(next) = blocks.get(last)
            && kept.last().is_some_and(|last| end(last) < run.end)
        {
            kept.push(PlacedBlock { size: 0, ..*next });
        }
        let mut filled = kept.iter().filter(|block| block.size > 0);
        let first = filled.next()?;
        let last = filled.next_back().unwrap_or(first);
        let score = self.share(&(first.reference..end(last)));
        Some(self.part(kept, score))
    }

    /// The part with these blocks of the chain, at least one.
    fn part(&self, blocks: Vec<PlacedBlock>, score: i64) -> PlacedChain {
        let (first, last) = (blocks[0], blocks[blocks.len() - 1]);
        PlacedChain {
            id: self.id,
            score,
            reference: Side {
                range: first.reference..last.reference + last.size,
                ..self.reference.clone()
            },
            query: Side {
                range: first.query..last.query + last.size,
                ..self.query.clone()
            },
            blocks,
        }
    }

    /// The share of the score for a part with this range.
    fn share(&self, part: &Range<u32>) -> i64 {
        let share = part.len() as f64 / self.reference.range.len() as f64;
        (self.score as f64 * share).round_ties_even() as i64
    }

    /// Which blocks reach into a stretch of the reference: blocks of 0 bases if
    /// they lie inside it, and at its borders only if it has the whole chain.
    pub(crate) fn blocks_in(&self, stretch: &Range<u32>) -> Range<usize> {
        if self.is_in(stretch) {
            return 0..self.blocks.len();
        }
        let first = self
            .blocks
            .partition_point(|block| block.reference + block.size <= stretch.start);
        let rest = &self.blocks[first..];
        first..first + rest.partition_point(|block| block.reference < stretch.end)
    }

    /// Whether the chain lies in a stretch of the reference as a whole.
    fn is_in(&self, stretch: &Range<u32>) -> bool {
        let whole = &self.reference.range;
        stretch.start <= whole.start && whole.end <= stretch.end
    }

    /// The chain seen from the query: the sides change places, and if the query
    /// was on the reverse strand both sides are turned around.
    pub fn swap(mut self) -> PlacedChain {
        std::mem::swap(&mut self.reference, &mut self.query);
        let turn = self.reference.strand == Strand::Reverse;
        for block in &mut self.blocks {
            std::mem::swap(&mut block.reference, &mut block.query);
            if turn {
                block.reference = self.reference.size - (block.reference + block.size);
                block.query = self.query.size - (block.query + block.size);
            }
        }
        if turn {
            self.blocks.reverse();
            for side in [&mut self.reference, &mut self.query] {
                side.range = side.size - side.range.end..side.size - side.range.start;
                side.strand = match side.strand {
                    Strand::Forward => Strand::Reverse,
                    Strand::Reverse => Strand::Forward,
                };
            }
        }
        self
    }

    /// Appends the chain as a chain file has it, with a blank line after it.
    pub fn write_to(&self, out: &mut Vec<u8>) {
        let (reference, query) = (&self.reference, &self.query);
        write!(out, "chain {} ", self.score).expect("memory");
        for side in [reference, query] {
            out.extend_from_slice(&side.name);
            let Range { start, end } = side.range;
            let strand = side.strand.as_byte() as char;
            write!(out, " {} {strand} {start} {end} ", side.size).expect("memory");
        }
        writeln!(out, "{}", self.id).expect("memory");
        for (block, gaps) in self.blocks.iter().zip(self.gaps()) {
            writeln!(out, "{}\t{}\t{}", block.size, gaps.0, gaps.1).expect("memory");
        }
        let last = self.blocks.last().expect("a chain has a block");
        write!(out, "{}\n\n", last.size).expect("memory");
    }

    /// The gaps between the blocks, on the reference and on the query.
    pub fn gaps(&self) -> impl Iterator<Item = (u32, u32)> {
        self.blocks.windows(2).map(|pair| gap(pair[0], pair[1]))
    }
}

/// What lies between two neighbours.
pub(crate) fn gap(block: PlacedBlock, next: PlacedBlock) -> (u32, u32) {
    (
        next.reference - (block.reference + block.size),
        next.query - (block.query + block.size),
    )
}

/// Cuts the first and the last block to the stretch.
pub(crate) fn trim(blocks: &mut [PlacedBlock], stretch: &Range<u32>) {
    if let Some(first) = blocks.first_mut() {
        let cut = stretch.start.saturating_sub(first.reference);
        first.reference += cut;
        first.query += cut;
        first.size -= cut;
    }
    if let Some(last) = blocks.last_mut() {
        last.size -= (last.reference + last.size).saturating_sub(stretch.end);
    }
}

/// The chains of a file, found by their ids.
#[derive(Debug, Default)]
pub struct ChainSet {
    chains: Vec<PlacedChain>,
    by_id: HashMap<u64, usize>,
    comments: Vec<Vec<u8>>,
}

impl ChainSet {
    /// Reads a chain file (plain or gzip), keeping the chains for whose id
    /// `wanted` is true.
    ///
    /// Two of them with one id are an error.
    pub fn open<P: AsRef<Path>>(path: P, wanted: impl Fn(u64) -> bool + Sync) -> Result<Self> {
        let (chains, comments) = read_chains(open_path(path.as_ref())?.as_bytes(), wanted)?;
        Ok(Self {
            comments,
            ..Self::new(chains)?
        })
    }

    /// Takes chains that are in memory already.
    pub fn new(chains: Vec<PlacedChain>) -> Result<Self> {
        let mut by_id = HashMap::with_capacity(chains.len());
        for (n, chain) in chains.iter().enumerate() {
            if by_id.insert(chain.id, n).is_some() {
                return Err(ChainNetError::DuplicateChainId(chain.id));
            }
        }
        Ok(Self {
            chains,
            by_id,
            comments: Vec::new(),
        })
    }

    /// The chain with this id.
    pub fn get(&self, id: u64) -> Option<&PlacedChain> {
        self.number(id).map(|n| &self.chains[n])
    }

    /// Its number in the order of the file.
    pub(crate) fn number(&self, id: u64) -> Option<usize> {
        self.by_id.get(&id).copied()
    }

    /// The chains that were kept, in the order of the file.
    pub fn chains(&self) -> &[PlacedChain] {
        &self.chains
    }

    /// The lines of the file that begin with `#`.
    pub fn comments(&self) -> &[Vec<u8>] {
        &self.comments
    }
}

/// Reads the text of a chain file: the chains for whose id `wanted` is true, and
/// the lines that begin with `#`.
pub fn read_chains(
    bytes: &[u8],
    wanted: impl Fn(u64) -> bool + Sync,
) -> Result<(Vec<PlacedChain>, Vec<Vec<u8>>)> {
    read_in_parts(bytes, 4 << 20, wanted)
}

/// Reads the text in parts of about `size` bytes, side by side.
fn read_in_parts(
    bytes: &[u8],
    size: usize,
    wanted: impl Fn(u64) -> bool + Sync,
) -> Result<(Vec<PlacedChain>, Vec<Vec<u8>>)> {
    // A chain without an id gets the next number, so only files with ids can be
    // read in parts.
    let header = memchr::memmem::find(bytes, b"chain ").map_or(bytes, |at| &bytes[at..]);
    let header = &header[..memchr::memchr(b'\n', header).unwrap_or(header.len())];
    let fields = header.split(u8::is_ascii_whitespace);
    let has_id = fields.filter(|field| !field.is_empty()).count() >= 13;
    let parts = split(bytes, if has_id { size } else { usize::MAX });

    let (mut chains, mut comments) = (Vec::new(), Vec::new());
    for part in map(parts, |part| read_part(part, &wanted)) {
        let (more, lines) = part?;
        chains.extend(more);
        comments.extend(lines);
    }
    // Every name is kept once.
    let mut names: HashSet<Arc<[u8]>> = HashSet::new();
    for chain in &mut chains {
        for side in [&mut chain.reference, &mut chain.query] {
            match names.get(&side.name) {
                Some(name) => side.name = name.clone(),
                None => _ = names.insert(side.name.clone()),
            }
        }
    }
    Ok((chains, comments))
}

/// Cuts a chain file before headers, into parts of about `size` bytes.
fn split(bytes: &[u8], size: usize) -> Vec<&[u8]> {
    let mut parts = Vec::new();
    let mut rest = bytes;
    while rest.len() > size {
        match memchr::memmem::find(&rest[size..], b"\nchain ") {
            Some(at) => {
                let (part, after) = rest.split_at(size + at + 1);
                parts.push(part);
                rest = after;
            }
            None => break,
        }
    }
    parts.push(rest);
    parts
}

type Part = (Vec<PlacedChain>, Vec<Vec<u8>>);

fn read_part(bytes: &[u8], wanted: impl Fn(u64) -> bool) -> Result<Part> {
    let mut reader = StreamingReader::new(bytes);
    let (mut chains, mut comments) = (Vec::new(), Vec::new());
    while let Some(item) = reader.next_item()? {
        let header = match item {
            StreamItem::MetaLine(line) => {
                comments.push(line);
                continue;
            }
            StreamItem::Header(header) => header,
        };
        if !wanted(header.id) {
            reader.skip_blocks()?;
            continue;
        }
        let blocks = reader.read_blocks(header.offset)?;
        let side = |name: &[u8], size, strand, start, end| Side {
            name: Arc::from(name),
            size,
            strand: match strand {
                chaintools::Strand::Plus => Strand::Forward,
                chaintools::Strand::Minus => Strand::Reverse,
            },
            range: start..end,
        };
        let mut chain = PlacedChain {
            id: header.id,
            score: header.score,
            reference: side(
                &header.reference_name,
                header.reference_size,
                header.reference_strand,
                header.reference_start,
                header.reference_end,
            ),
            query: side(
                &header.query_name,
                header.query_size,
                header.query_strand,
                header.query_start,
                header.query_end,
            ),
            blocks: Vec::new(),
        };
        chain.blocks = place(&chain, &blocks)?;
        chains.push(chain);
    }
    Ok((chains, comments))
}

/// Gives the blocks their positions and proves that they fill the chain.
fn place(chain: &PlacedChain, blocks: &[Block]) -> Result<Vec<PlacedBlock>> {
    let (reference, query) = (&chain.reference, &chain.query);
    let wrong = |reason| ChainNetError::MalformedBlocks {
        chain_id: chain.id,
        reason,
    };
    if reference.strand == Strand::Reverse {
        return Err(ChainNetError::InvalidReferenceStrand(chain.id));
    }
    for side in [reference, query] {
        if side.range.is_empty() || side.range.end > side.size {
            return Err(wrong("chain bounds lie outside the declared sequence"));
        }
    }
    let mut at = [
        u64::from(reference.range.start),
        u64::from(query.range.start),
    ];
    let mut placed = Vec::with_capacity(blocks.len());
    for (n, block) in blocks.iter().enumerate() {
        // Positions beyond 32 bits are found at the end, where the sums are compared.
        placed.push(PlacedBlock {
            reference: at[0] as u32,
            query: at[1] as u32,
            size: block.size,
        });
        let last = n + 1 == blocks.len();
        if last && (block.gap_reference, block.gap_query) != (0, 0) {
            return Err(wrong("terminal dense block carries a gap"));
        }
        at[0] += u64::from(block.size) + u64::from(block.gap_reference);
        at[1] += u64::from(block.size) + u64::from(block.gap_query);
    }
    if at != [u64::from(reference.range.end), u64::from(query.range.end)] {
        return Err(wrong("dense blocks do not end at the chain header bounds"));
    }
    Ok(placed)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Files of this size are read as one part outside of this test.
    #[test]
    fn many_parts_give_what_one_gives() {
        let bytes = include_bytes!("../../tests/fixtures/ucsc/in.chain");
        let read = |size| {
            let (chains, comments) = read_in_parts(bytes, size, |id| id % 7 != 0).unwrap();
            let mut text = Vec::new();
            chains.iter().for_each(|chain| chain.write_to(&mut text));
            (chains.len(), text, comments)
        };
        let whole = read(usize::MAX);
        assert!(whole.0 > 40 && whole.2.len() == 3);
        assert!(split(bytes, 1).len() > 50 && split(bytes, 500).len() > 5);
        for size in [1, 500] {
            assert!(read(size) == whole, "parts of {size} bytes");
        }
    }
}
