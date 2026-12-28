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
//!
//! [`Synteny`] does this for the text of a NET and does not build the records.
//! Nearly all lines of a NET are gaps, which stay as they are, so it keeps the
//! places in the use of the query and the lines that change, and copies the rest.

use std::collections::HashMap;
use std::sync::Arc;

use crate::io::reader::{NetStore, Reader};
use crate::model::attributes::{KnownAttr, NetTypeKind, NetTypeRepr, NodeAttributes};
use crate::model::ids::NO_NODE;
use crate::model::node::NetNode;
use crate::model::strand::Strand;
use crate::model::{Net, OwnedNet};
use crate::parallel::map;

#[cfg(feature = "write")]
pub use text::Synteny;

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

/// Part of a query sequence.
#[derive(Debug, Clone, Copy)]
struct Interval {
    start: u32,
    end: u32,
}

impl Interval {
    /// The query range of a record.
    #[inline]
    fn of(node: &NetNode) -> Self {
        Self {
            start: node.query_start,
            end: node.query_start.saturating_add(node.query_size),
        }
    }
}

/// What of a record matters to the records in it.
#[derive(Debug, Clone, Copy)]
struct Place {
    /// The number of the query sequence.
    name: u32,
    strand: Strand,
    range: Interval,
}

/// Whether a record with these attributes counts as a fill.
#[inline]
fn is_fill(attributes: &NodeAttributes) -> bool {
    attributes.present.has(KnownAttr::ChainId) && attributes.chain_id != 0
}

/// Where the use of the query sequences changes.
#[derive(Debug, Default)]
struct Uses<'a> {
    numbers: HashMap<&'a [u8], u32>,
    /// By number.
    sequences: Vec<(&'a [u8], Changes)>,
    /// The number of the record before.
    last: usize,
}

/// Where the use of one query sequence grows and where it shrinks.
#[derive(Debug, Default)]
struct Changes {
    more: Vec<u32>,
    less: Vec<u32>,
}

impl<'a> Uses<'a> {
    /// Adds a record.
    #[inline]
    fn add(&mut self, node: &NetNode, name: &'a [u8], is_fill: bool) -> Place {
        if self
            .sequences
            .get(self.last)
            .is_none_or(|last| last.0 != name)
        {
            let sequences = &mut self.sequences;
            self.last = *self.numbers.entry(name).or_insert_with(|| {
                sequences.push((name, Changes::default()));
                sequences.len() as u32 - 1
            }) as usize;
        }
        let range = Interval::of(node);
        if range.start < range.end {
            let changes = &mut self.sequences[self.last].1;
            let (more, less) = match is_fill {
                true => (range.start, range.end),
                false => (range.end, range.start),
            };
            changes.more.push(more);
            changes.less.push(less);
        }
        Place {
            name: self.last as u32,
            strand: node.query_strand,
            range,
        }
    }
}

/// The parts of every query sequence that are used at least twice.
fn duplicated<'a>(uses: Vec<Uses<'a>>) -> HashMap<&'a [u8], Duplicated> {
    let mut sequences: HashMap<&[u8], Vec<Changes>> = HashMap::new();
    for (name, changes) in uses.into_iter().flat_map(|uses| uses.sequences) {
        sequences.entry(name).or_default().push(changes);
    }
    map(sequences.into_iter().collect(), |(name, changes)| {
        (name, Duplicated::of(changes))
    })
    .into_iter()
    .collect()
}

/// `type` of a fill in a gap (or in none), and `qOver` and `qFar` if it gets them.
fn synteny(fill: Place, gap: Option<Place>) -> (NetTypeKind, Option<(i32, i32)>) {
    let Some(gap) = gap else {
        return (NetTypeKind::Top, None);
    };
    if gap.name != fill.name {
        return (NetTypeKind::NonSyn, None);
    }
    let from = i64::from(fill.range.start.max(gap.range.start));
    let to = i64::from(fill.range.end.min(gap.range.end));
    let size = |size: i64| i32::try_from(size.max(0)).unwrap_or(i32::MAX);
    let kind = if gap.strand == fill.strand {
        NetTypeKind::Syn
    } else {
        NetTypeKind::Inv
    };
    (kind, Some((size(to - from), size(from - to))))
}

/// Gives a fill its attributes.
fn set(
    attributes: &mut NodeAttributes,
    (kind, over_and_far): (NetTypeKind, Option<(i32, i32)>),
    duplicated: u64,
) {
    if let Some((over, far)) = over_and_far {
        attributes.set_i32(KnownAttr::QueryOver, over);
        attributes.set_i32(KnownAttr::QueryFar, far);
    }
    attributes.net_type = NetTypeRepr::Known(kind);
    attributes.present.insert(KnownAttr::Type);
    let duplicated = i32::try_from(duplicated).unwrap_or(i32::MAX);
    attributes.set_i32(KnownAttr::QueryDup, duplicated);
}

fn annotate(stores: &mut [&mut NetStore]) {
    let mut uses = Uses::default();
    // The fills: store, attributes, place, and what the gap around it says.
    let mut fills = Vec::new();
    let mut places: Vec<Place> = Vec::new();
    for (n, store) in stores.iter().enumerate() {
        let bytes = store.bytes();
        places.clear();
        for node in &store.nodes {
            let attributes = store.attrs.get(node.attributes as usize);
            let is_fill = attributes.is_some_and(is_fill);
            let place = uses.add(node, node.query_name.resolve(bytes), is_fill);
            places.push(place);
            if is_fill {
                let gap = (node.parent != NO_NODE).then(|| places[node.parent as usize]);
                fills.push((n, node.attributes, place, synteny(place, gap)));
            }
        }
    }

    let names: Vec<&[u8]> = uses.sequences.iter().map(|sequence| sequence.0).collect();
    let duplicated = duplicated(vec![uses]);
    let counts: Vec<u64> = fills
        .iter()
        .map(|(_, _, place, _)| duplicated[names[place.name as usize]].within(place.range))
        .collect();
    for ((store, attributes, _, synteny), count) in fills.into_iter().zip(counts) {
        let attributes = &mut stores[store].attrs[attributes as usize];
        set(attributes, synteny, count);
    }
}

/// The parts of one query sequence that are used at least twice.
#[derive(Debug)]
struct Duplicated {
    /// Disjoint and sorted, each with the number of bases in those before it.
    parts: Vec<(Interval, u64)>,
}

impl Duplicated {
    /// Finds them from the changes in all sections.
    fn of(changes: Vec<Changes>) -> Self {
        let count = changes.iter().map(|changes| changes.more.len()).sum();
        let mut more = Vec::with_capacity(count);
        let mut less = Vec::with_capacity(count);
        for changes in changes {
            more.extend(changes.more);
            less.extend(changes.less);
        }
        more.sort_unstable();
        less.sort_unstable();

        let mut parts: Vec<(Interval, u64)> = Vec::new();
        let mut before = 0;
        let mut used = 0_i64;
        let mut start = 0;
        let (mut more, mut less) = (more.into_iter().peekable(), less.into_iter().peekable());
        // There are as many of one as of the other, but any can be the last.
        while let Some(end) = [more.peek(), less.peek()].into_iter().flatten().min() {
            let end = *end;
            if used >= 2 && start < end {
                match parts.last_mut() {
                    Some((part, _)) if part.end == start => part.end = end,
                    _ => parts.push((Interval { start, end }, before)),
                }
                before += u64::from(end - start);
            }
            start = end;
            while more.next_if_eq(&end).is_some() {
                used += 1;
            }
            while less.next_if_eq(&end).is_some() {
                used -= 1;
            }
        }
        Self { parts }
    }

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

/// The same from text to text.
#[cfg(feature = "write")]
mod text {
    use std::io::{self, Write};
    use std::ops::Range;

    use super::*;
    use crate::algorithms::NetPredicate;
    use crate::algorithms::filter::has_chain;
    use crate::io::reader::ReaderOptions;
    use crate::io::writer::{write_header, write_ucsc_record};
    use crate::model::AttributeView;
    use crate::model::node::NodeKind;
    use crate::parser::common::{Tokens, parse_u32, strip_cr};
    use crate::parser::error::{NetError, NetErrorKind, Result};
    use crate::parser::section_scan::scan_sections;
    use crate::parser::sequential::{Doc, Fields, Found, Header, Sink, check_not_empty};

    /// Text that one thread reads at a time, in bytes, if its sections allow it.
    const PART: usize = 1 << 20;

    /// A NET with the synteny of its fills.
    ///
    /// ```
    /// use netools::{ReaderOptions, Synteny};
    ///
    /// let net = b"net chr1 1000\n fill 1 100 chr2 + 5 100 id 1 score 7 ali 5\n";
    /// let mut out = Vec::new();
    /// Synteny::find(net, ReaderOptions::default())?.write(&mut out)?;
    /// assert_eq!(
    ///     String::from_utf8_lossy(&out),
    ///     "net chr1 1000\n fill 1 100 chr2 + 5 100 id 1 score 7 ali 5 qDup 0 type top\n"
    /// );
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[derive(Debug)]
    pub struct Synteny<'a> {
        text: &'a [u8],
        options: ReaderOptions,
        comments: Vec<&'a [u8]>,
        /// The lines that change, in the order of the text.
        edits: Vec<Vec<Edit>>,
        duplicated: HashMap<&'a [u8], Duplicated>,
    }

    /// A line that is not written as it is.
    #[derive(Debug)]
    struct Edit {
        /// Where it begins.
        line: usize,
        to: To,
    }

    /// What is done with a NET.
    #[derive(Debug, Clone, Copy)]
    pub(crate) enum Task<'p> {
        /// Find the synteny of all fills, or of those that are kept.
        Annotate(Option<&'p NetPredicate>),
        /// Leave out records.
        Filter(&'p NetPredicate),
    }

    /// What a line becomes.
    #[derive(Debug)]
    enum To {
        /// Nothing, and so all lines up to this place.
        Nothing(usize),
        /// The same section, as the writer has it.
        Section,
        /// The same record.
        Same { depth: u16 },
        /// The record with its synteny.
        Fill {
            depth: u16,
            kind: NetTypeKind,
            over_and_far: Option<(i32, i32)>,
        },
    }

    impl<'a> Synteny<'a> {
        /// Reads a NET that is not compressed. All errors of its text come here.
        ///
        /// With [`ReaderOptions::parallel`] several sections are read at a time.
        pub fn find(text: &'a [u8], options: ReaderOptions) -> Result<Self> {
            Self::find_in_parts(text, options, Task::Annotate(None), PART)
        }

        /// The same, but only with the records that `predicate` keeps, which looks at
        /// their synteny too. This is `netSyntenic` and `netFilter` in one.
        ///
        /// The counts of `qDup` are those of the whole NET.
        pub fn find_filtered(
            text: &'a [u8],
            options: ReaderOptions,
            predicate: &NetPredicate,
        ) -> Result<Self> {
            Self::find_in_parts(text, options, Task::Annotate(Some(predicate)), PART)
        }

        /// Filters a NET as `netFilter` does if [`ucsc`](NetPredicate::ucsc) is set. Its
        /// fills keep the synteny they have.
        ///
        /// A record that `predicate` drops is gone with all that is in it, as with
        /// [`TreeFilterPolicy::Prune`](crate::TreeFilterPolicy::Prune). Comments, and
        /// sections of which nothing is left, are not written. If the synteny of a fill
        /// decides and it has no `type`, that is an error.
        pub fn filtered(
            text: &'a [u8],
            options: ReaderOptions,
            predicate: &NetPredicate,
        ) -> Result<Self> {
            Self::find_in_parts(text, options, Task::Filter(predicate), PART)
        }

        pub(crate) fn find_in_parts(
            text: &'a [u8],
            options: ReaderOptions,
            task: Task<'_>,
            size: usize,
        ) -> Result<Self> {
            let sections = scan_sections(text);
            // The first part has what stands before the sections too.
            let mut ends: Vec<usize> = Vec::new();
            for section in &sections {
                let before = ends.len().checked_sub(2).map_or(0, |n| ends[n]);
                match ends.last_mut() {
                    Some(end) if *end - before < size => *end = section.end,
                    _ => ends.push(section.end),
                }
            }
            if ends.is_empty() {
                ends.push(text.len());
            }
            let starts = [0].into_iter().chain(ends.iter().copied());
            let parts = starts.zip(ends.iter().copied()).map(|(a, b)| a..b);
            let read = |part: Range<usize>| -> Result<Lines<'a, '_>> {
                let end = part.end;
                let lines = Lines::new(text, part.start, task);
                let mut lines = Doc::new(text, part, options.parser_config(), lines).run()?;
                lines.skip_to(end);
                Ok(lines)
            };
            // The first error in this order is the first in the text.
            let parts: Vec<Lines<'a, '_>> = if options.parallel {
                map(parts.collect(), read)
                    .into_iter()
                    .collect::<Result<_>>()?
            } else {
                parts.map(read).collect::<Result<_>>()?
            };

            if sections.is_empty() {
                check_not_empty(text)?;
            }

            if let Some(at) = parts.iter().find_map(|part| part.untyped) {
                let line = 1 + memchr::memchr_iter(b'\n', &text[..at]).count() as u64;
                let kind = NetErrorKind::MissingNetType;
                return Err(NetError::new(kind, at as u64, line, 1));
            }

            let mut comments = Vec::new();
            let mut edits = Vec::with_capacity(parts.len());
            let mut uses = Vec::with_capacity(parts.len());
            for part in parts {
                comments.extend(part.comments);
                edits.push(part.edits);
                uses.push(part.uses);
            }
            Ok(Self {
                text,
                options,
                comments,
                edits,
                duplicated: duplicated(uses),
            })
        }

        /// Writes the NET as `netSyntenic` does.
        pub fn write<W: Write>(&self, out: &mut W) -> io::Result<()> {
            for line in &self.comments {
                out.write_all(line)?;
                out.write_all(b"\n")?;
            }
            let mut fields = Fields::new(self.options.parse_mode);
            let mut written = 0;
            for edit in self.edits.iter().flatten() {
                out.write_all(&self.text[written..edit.line])?;
                if let To::Nothing(end) = edit.to {
                    written = end;
                    continue;
                }
                let line = &self.text[edit.line..];
                let end = memchr::memchr(b'\n', line);
                written = edit.line + end.map_or(line.len(), |end| end + 1);
                let line = strip_cr(&line[..end.unwrap_or(line.len())]);
                self.write_line(out, line, &edit.to, &mut fields)?;
            }
            out.write_all(&self.text[written..])
        }

        /// Writes a line that changes.
        fn write_line<W: Write>(
            &self,
            out: &mut W,
            line: &[u8],
            to: &To,
            fields: &mut Fields,
        ) -> io::Result<()> {
            let depth = match *to {
                To::Nothing(_) => return Ok(()),
                To::Section => {
                    let mut tokens = Tokens::new(line, 0).skip(1);
                    let mut token = || tokens.next().map_or(&b""[..], |(a, b)| &line[a..b]);
                    let name = token();
                    return write_header(out, name, parse_u32(token()).unwrap_or_default());
                }
                To::Same { depth } | To::Fill { depth, .. } => depth,
            };
            let (node, query_name) = fields.read_again(line).map_err(io::Error::other)?;
            let mut attributes = fields.attributes;
            if let To::Fill {
                kind, over_and_far, ..
            } = *to
            {
                let range = Interval::of(&node);
                let count = self.duplicated[query_name].within(range);
                set(&mut attributes, (kind, over_and_far), count);
            }
            write_ucsc_record(out, line, &node, query_name, &attributes, depth)
        }
    }

    /// What is kept of the lines of a part.
    struct Lines<'a, 'p> {
        text: &'a [u8],
        annotate: bool,
        predicate: Option<&'p NetPredicate>,
        /// The depth of the record that was dropped if the next one can be in it. The
        /// section is at -1.
        dropped: Option<i32>,
        /// The first line of the section if none of its records is kept yet.
        header: Option<Header>,
        /// The first fill that needs a type and has none.
        untyped: Option<usize>,
        uses: Uses<'a>,
        comments: Vec<&'a [u8]>,
        edits: Vec<Edit>,
        /// The records around the next one, outermost first.
        open: Vec<Place>,
        /// Where the last line ended that is a section or a record.
        end: usize,
    }

    impl<'a, 'p> Lines<'a, 'p> {
        fn new(text: &'a [u8], start: usize, task: Task<'p>) -> Self {
            let (annotate, predicate) = match task {
                Task::Annotate(predicate) => (true, predicate),
                Task::Filter(predicate) => (false, Some(predicate)),
            };
            Self {
                text,
                annotate,
                predicate,
                dropped: None,
                header: None,
                untyped: None,
                uses: Uses::default(),
                comments: Vec::new(),
                edits: Vec::new(),
                open: Vec::new(),
                end: start,
            }
        }

        /// Leaves out the lines between the last one and `line`.
        #[inline]
        fn skip_to(&mut self, line: usize) {
            if self.end < line {
                self.edits.push(Edit {
                    line: self.end,
                    to: To::Nothing(line),
                });
            }
        }
    }

    impl<'a> Lines<'a, '_> {
        fn start_section(&mut self, header: Header) {
            self.skip_to(header.line.start);
            self.end = header.line.end;
            if !header.plain {
                self.edits.push(Edit {
                    line: header.line.start,
                    to: To::Section,
                });
            }
        }

        /// Whether a record is kept, which nothing around it was dropped for.
        #[inline]
        fn is_kept(
            &mut self,
            predicate: &NetPredicate,
            found: &Found<'a, '_>,
            synteny: Option<(NetTypeKind, Option<(i32, i32)>)>,
        ) -> bool {
            let mut annotated;
            let attributes = match synteny {
                Some(synteny) => {
                    annotated = *found.attributes;
                    // No condition is on the number of duplicated bases.
                    set(&mut annotated, synteny, 0);
                    &annotated
                }
                None => found.attributes,
            };
            let attributes = AttributeView::new(Some(attributes), found.extras, self.text);
            if !predicate.matches_but_for_synteny(&found.node, found.query_name, &attributes) {
                return false;
            }
            let is_judged = predicate.synteny.is_some() && has_chain(&attributes);
            if is_judged && !attributes.has(KnownAttr::Type) {
                self.untyped.get_or_insert(found.line.start);
            }
            predicate.matches_synteny(&found.node, &attributes)
        }
    }

    impl<'a> Sink<'a> for Lines<'a, '_> {
        fn comment(&mut self, line: &'a [u8]) {
            if self.predicate.is_none() {
                self.comments.push(line);
            }
        }

        fn begin(&mut self, header: Header) {
            let Some(predicate) = self.predicate else {
                return self.start_section(header);
            };
            let is_kept = predicate.matches_reference(header.name.resolve(self.text));
            self.dropped = (!is_kept).then_some(-1);
            self.header = Some(header);
        }

        #[inline]
        fn record(&mut self, found: Found<'a, '_>) {
            let depth = found.node.depth;
            let synteny = if self.annotate {
                let is_fill = is_fill(found.attributes);
                let place = self.uses.add(&found.node, found.query_name, is_fill);
                self.open.truncate(usize::from(depth));
                let synteny = is_fill.then(|| synteny(place, self.open.last().copied()));
                self.open.push(place);
                synteny
            } else {
                None
            };
            if let Some(predicate) = self.predicate {
                if self.dropped.is_some_and(|above| above < i32::from(depth)) {
                    return;
                }
                let is_kept = self.is_kept(predicate, &found, synteny);
                self.dropped = (!is_kept).then_some(i32::from(depth));
                if !is_kept {
                    return;
                }
                if let Some(header) = self.header.take() {
                    self.start_section(header);
                }
            }
            self.skip_to(found.line.start);
            self.end = found.line.end;
            let to = if let Some((kind, over_and_far)) = synteny {
                Some(To::Fill {
                    depth,
                    kind,
                    over_and_far,
                })
            } else {
                // A `fill` without a chain is written as a gap.
                let is_same = found.plain && found.node.kind == NodeKind::Gap;
                (!is_same).then_some(To::Same { depth })
            };
            if let Some(to) = to {
                self.edits.push(Edit {
                    line: found.line.start,
                    to,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[cfg(feature = "write")]
    use super::text::Task;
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

    /// The fields of a record that [`odd_net`] chooses from: first the usual ones of a
    /// fill, then those of a gap, and odd ones for both.
    #[cfg(feature = "write")]
    const FIELDS: [[&str; 3]; 9] = [
        ["", "", "| |\t"],
        ["fill", "gap", "fill|gap|g"],
        [" 10| 207| 0", " 10| 207| 0", " 010| -1| 4294967295|  5|\t7"],
        [" 5 q| 0 q| 9 z", " 5 q| 0 q| 9 z", " 5  q| 1| +5 q"],
        [" +| -", " +| -", " *| +-"],
        [
            " 3 60| 20 1| 24 30| 20 0",
            " 3 60| 20 1| 24 30| 20 0",
            " 03 5| x 5| 5 4294967295| 5",
        ],
        [
            " id 1 score 7| id 22",
            "||| type odd",
            " id 0| score 2.5| id 1 id 2| id 5| type syn",
        ],
        [
            "| type syn| qOver 3 qFar 4",
            "",
            " type odd| qFar -4| foo 1| foo| ",
        ],
        [
            "| tN 0 qN 0| tN 3 qN 0 qTrf 1",
            "| tN 0 qN 0| tN 3 qN 0 qTrf 1",
            " qN 0 tN 0| tN 03| tN -3| ",
        ],
    ];

    /// A NET with all that a line can have, right and wrong.
    #[cfg(feature = "write")]
    fn odd_net(mut seed: u64) -> String {
        let mut random = move |below: usize| {
            seed = seed.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(11);
            (seed >> 33) as usize % below
        };
        // One of so many choices is an odd one.
        let rarely = [usize::MAX, 300, 60, 12][random(4)];
        let mut pick = |usual: &str, odd: &str| {
            let from = if random(rarely) == 0 { odd } else { usual };
            let from: Vec<&str> = from.split('|').collect();
            from[random(from.len())].to_owned()
        };
        let mut net = pick("|#a\n|\n##b \n#\r\n| #c\n", " fill 1 2 q + 3 4\n");
        for _ in 0..pick("|1|12|1234", "123456789").len() {
            net += &pick(
                "net r 1000\n",
                "net  r 5\n|net r 7\r\n|net r 9 more\n|net r 010\n|net r\n",
            );
            let mut depth: usize = 0;
            for _ in 0..pick("|123456|123456789012345678901234", "1").len() {
                net += &" ".repeat(depth + 1);
                for [fill, gap, odd] in FIELDS {
                    net += &pick(if depth.is_multiple_of(2) { fill } else { gap }, odd);
                }
                net += &pick("\n", "\r\n|\n\n|\n#d\n|\n  # e\n|");
                depth = pick("0|1|2|3|4|5|6", "9")
                    .parse()
                    .unwrap_or(0)
                    .min(depth + 1);
            }
        }
        net + &pick("||\n", " net|net")
    }

    /// The lines that are copied and those that change make the same NET as its records
    /// do, or the same error, however the text is divided.
    #[cfg(feature = "write")]
    #[test]
    fn text_becomes_what_the_records_become() {
        use crate::{FieldOrder, ParseMode, Writer, WriterOptions};

        let mut same = [0, 0];
        for seed in 0..3000 {
            let net = odd_net(seed);
            let mode = [
                ParseMode::Compatible,
                ParseMode::Permissive,
                ParseMode::Strict,
            ];
            let options = Reader::options().parse_mode(mode[seed as usize % 3]);
            let records = options.clone().from_owned_bytes(net.clone().into());
            let records = records.map(|mut reader| {
                reader.annotate_synteny();
                let mut out = Vec::new();
                for line in reader.comments() {
                    out.extend_from_slice(line);
                    out.push(b'\n');
                }
                let options = WriterOptions {
                    field_order: FieldOrder::Ucsc,
                    ..WriterOptions::default()
                };
                let mut writer = Writer::with_options(&mut out, options);
                reader.nets().for_each(|net| writer.write_net(net).unwrap());
                String::from_utf8(out).unwrap()
            });
            same[usize::from(records.is_ok())] += 1;
            let records = format!("{records:?}");
            for (size, parallel) in [(1, true), (1, false), (150, true), (usize::MAX, false)] {
                let options = options.clone().parallel(parallel).build();
                let text =
                    Synteny::find_in_parts(net.as_bytes(), options, Task::Annotate(None), size)
                        .map(|net| {
                            let mut out = Vec::new();
                            net.write(&mut out).unwrap();
                            String::from_utf8(out).unwrap()
                        });
                assert_eq!(format!("{text:?}"), records, "{size} {net}");
            }
        }
        // Enough of both.
        assert!(same[0] > 500 && same[1] > 1000, "{same:?}");
    }

    /// Text that is filtered is what the filter makes of the records, with and without
    /// their synteny.
    #[cfg(feature = "write")]
    #[test]
    fn filtered_text_becomes_what_the_filtered_records_become() {
        use crate::{
            FieldOrder, NetPredicate, SyntenyRule, SyntenyThresholds, TreeFilterPolicy, Writer,
            WriterOptions,
        };

        // Of the odd nets some records pass each of these, and some do not.
        let by_synteny = NetPredicate {
            synteny: Some(SyntenyRule::Syntenic(SyntenyThresholds {
                min_top_score: 7.0,
                min_score: 2.0,
                min_size: 11,
                min_ali: 0,
                max_far: 3,
            })),
            ucsc: true,
            ..NetPredicate::new()
        };
        let by_others = NetPredicate {
            min_gap: Some(11),
            min_score: Some(1.0),
            not_query_names: Some([b"z".to_vec()].into()),
            ucsc: true,
            ..NetPredicate::new()
        };
        let written = |nets: Vec<OwnedNet>| {
            let mut out = Vec::new();
            let options = WriterOptions {
                field_order: FieldOrder::Ucsc,
                ..WriterOptions::default()
            };
            let mut writer = Writer::with_options(&mut out, options);
            let nets = nets.iter().map(OwnedNet::as_ref);
            nets.filter(|net| !net.is_empty())
                .for_each(|net| writer.write_net(net).unwrap());
            String::from_utf8(out).unwrap()
        };
        let filtered = |reader: &Reader<Net>, predicate: &NetPredicate| {
            let nets = reader.nets();
            written(
                nets.map(|net| net.filter(predicate, TreeFilterPolicy::Prune))
                    .collect(),
            )
        };
        let mut changed = [0; 2];
        for seed in 0..3000 {
            let net = odd_net(seed);
            let Ok(mut reader) = Reader::from_owned_bytes(net.clone().into()) else {
                continue;
            };
            let check = |net: &str, task, answer: &str| {
                for (size, parallel) in [(1, true), (150, false)] {
                    let options = Reader::options().parallel(parallel).build();
                    let text = Synteny::find_in_parts(net.as_bytes(), options, task, size);
                    let mut out = Vec::new();
                    text.unwrap().write(&mut out).unwrap();
                    assert_eq!(String::from_utf8(out).unwrap(), answer, "{task:?} {net}");
                }
            };
            let answer = filtered(&reader, &by_others);
            check(&net, Task::Filter(&by_others), &answer);
            reader.annotate_synteny();
            let all = written(reader.nets().map(|net| net.to_owned()).collect());
            for (predicate, changed) in [&by_synteny, &by_others].into_iter().zip(&mut changed) {
                let answer = filtered(&reader, predicate);
                check(&net, Task::Annotate(Some(predicate)), &answer);
                if !all.is_empty() {
                    check(&all, Task::Filter(predicate), &answer);
                }
                *changed += u32::from(!answer.is_empty() && answer != all);
            }
        }
        assert!(changed.iter().all(|&nets| nets > 500), "{changed:?}");
    }

    #[test]
    fn a_fill_without_a_chain_is_none() {
        let net = "net chr1 1000\n fill 1 100 q + 5 100\n fill 401 100 q + 5 100 id 7\n";
        assert_eq!(annotated(net), ["- - - -", "top - - 0"]);
    }
}
