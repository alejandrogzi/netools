// Copyright (c) 2026 Alejandro Gonzales-Irribarren <alejandrxgzi@gmail.com>
// Distributed under the terms of the GNU General Public License v3.0.

//! Sequential, single-pass NET parser.
//!
//! The parser walks the input byte-by-byte using `memchr` for line boundaries,
//! maintains an explicit indentation stack (no Rust recursion), and appends
//! records to a contiguous preorder arena. Textual fields are recorded as byte
//! spans into the backing buffer; nothing is copied except the reference name
//! kept for error messages.

use std::ops::Range;

use crate::model::attributes::{
    ExtraAttribute, KnownAttr, NetTypeKind, NetTypeRepr, NodeAttributes,
};
use crate::model::ids::{MAX_NODES, NO_ATTRIBUTES, NO_NODE};
use crate::model::node::{NetNode, NodeKind};
use crate::model::range::Span;
use crate::model::strand::Strand;
use crate::model::{Coord, Section};
use crate::parser::ParseMode;
use crate::parser::ParserConfig;
use crate::parser::common::{
    Indent, NumErr, Tokens, measure_indent, parse_f64, parse_i32, parse_u32, parse_u64, strip_cr,
};
use crate::parser::error::{NetError, NetErrorKind, Result};

/// The storage-agnostic output of a parse: contiguous arenas plus section
/// descriptors. Spans are byte offsets into the shared backing buffer.
#[derive(Default)]
pub(crate) struct Parsed {
    pub(crate) sections: Vec<Section>,
    pub(crate) nodes: Vec<NetNode>,
    pub(crate) attrs: Vec<NodeAttributes>,
    pub(crate) extras: Vec<ExtraAttribute>,
}

/// Takes what the parser finds in a text, in its order.
pub(crate) trait Sink<'a> {
    /// A comment line that begins with `#`, without its line end.
    fn comment(&mut self, _line: &'a [u8]) {}

    /// The first line of a section.
    fn begin(&mut self, header: Header);

    /// A record.
    fn record(&mut self, found: Found<'a, '_>);

    /// All records below `node` have been found: the next one has the number `end`.
    fn close(&mut self, _node: u32, _end: u32) {}

    /// The section is over: a record behind it has the number `end`.
    fn end(&mut self, _end: u32) {}
}

/// The first line of a section.
#[cfg_attr(not(feature = "write"), allow(dead_code))]
pub(crate) struct Header {
    pub(crate) name: Span,
    pub(crate) size: Coord,
    /// The number of the first record.
    pub(crate) first: u32,
    /// The line in the text, with its end.
    pub(crate) line: Range<usize>,
    /// Whether the line is as the writer has it.
    pub(crate) plain: bool,
}

/// A record and its line.
#[cfg_attr(not(feature = "write"), allow(dead_code))]
pub(crate) struct Found<'a, 'f> {
    /// The record; its children and siblings are not known yet.
    pub(crate) node: NetNode,
    pub(crate) query_name: &'a [u8],
    /// Its optional attributes.
    pub(crate) attributes: &'f NodeAttributes,
    /// Its undocumented attributes.
    pub(crate) extras: &'f [ExtraAttribute],
    /// The number of the record, and of the one before it with the same parent.
    pub(crate) number: u32,
    pub(crate) sibling: u32,
    /// The line in the text, with its end.
    pub(crate) line: Range<usize>,
    /// Whether the line is as the writer has it, if the record has no attributes but
    /// the counts behind `type`: one space for each level and between two fields, no
    /// sign or zero before a number, the counts in their order, and a plain line end.
    pub(crate) plain: bool,
}

/// Keeps everything.
impl<'a> Sink<'a> for Parsed {
    fn begin(&mut self, header: Header) {
        self.sections.push(Section {
            reference_name: header.name,
            reference_size: header.size,
            node_start: header.first,
            node_end: header.first,
            first_root: NO_NODE,
            root_count: 0,
        });
    }

    #[inline]
    fn record(&mut self, found: Found<'a, '_>) {
        let Found {
            mut node, number, ..
        } = found;
        let section = self.sections.last_mut().expect("a section");
        if found.sibling != NO_NODE {
            self.nodes[found.sibling as usize].next_sibling = number;
        } else if node.parent != NO_NODE {
            self.nodes[node.parent as usize].first_child = number;
        } else {
            section.first_root = number;
        }
        section.root_count += u32::from(node.parent == NO_NODE);
        if !found.attributes.is_empty() {
            node.attributes = self.attrs.len() as u32;
            let mut attributes = *found.attributes;
            attributes.extra.start = self.extras.len() as u32;
            self.attrs.push(attributes);
            self.extras.extend_from_slice(found.extras);
        }
        self.nodes.push(node);
    }

    #[inline]
    fn close(&mut self, node: u32, end: u32) {
        self.nodes[node as usize].subtree_end = end;
    }

    fn end(&mut self, end: u32) {
        self.sections.last_mut().expect("a section").node_end = end;
    }
}

/// One currently-open ancestor on the indentation stack.
#[derive(Debug, Clone, Copy)]
struct OpenLevel {
    /// Physical indentation width of this record.
    indent: usize,
    /// Arena index of this record.
    node: u32,
    /// Arena index of this record's most recent child, or `NO_NODE`.
    last_child: u32,
    /// Indentation width used by this record's children (`usize::MAX` = unset).
    child_indent: usize,
}

/// Parse a complete NET document (possibly many sections).
pub(crate) fn parse_document(bytes: &[u8], config: ParserConfig) -> Result<Parsed> {
    let parsed = parse_slice(bytes, 0..bytes.len(), config)?;
    if parsed.sections.is_empty() {
        check_not_empty(bytes)?;
    }
    Ok(parsed)
}

/// Checks that an input without a section has at least a comment. A record would have
/// been an error for the parser.
pub(crate) fn check_not_empty(bytes: &[u8]) -> Result<()> {
    let is_blank = |b| matches!(b, b' ' | b'\t' | b'\r' | b'\n');
    if bytes.iter().copied().all(is_blank) {
        return Err(NetError::new(NetErrorKind::EmptyInput, 0, 1, 1));
    }
    Ok(())
}

/// Parse a part of an input that begins with a line (no empty-input check).
///
/// Spans and the positions of errors are those in the whole input.
pub(crate) fn parse_slice(
    bytes: &[u8],
    part: Range<usize>,
    config: ParserConfig,
) -> Result<Parsed> {
    let parsed = Doc::new(bytes, part, config, Parsed::default()).run()?;
    check_counts([
        parsed.nodes.len(),
        parsed.extras.len(),
        parsed.sections.len(),
    ])?;
    Ok(parsed)
}

/// Checks that the arenas are not longer than their indices can say.
pub(crate) fn check_counts(counts: [usize; 3]) -> Result<()> {
    if counts.iter().any(|&count| count > MAX_NODES as usize) {
        return Err(NetError::new(NetErrorKind::ExcessiveNodes, 0, 0, 0));
    }
    Ok(())
}

/// Mutable parser state for one part of an input.
pub(crate) struct Doc<'a, S> {
    /// The whole input.
    bytes: &'a [u8],
    /// The part to read.
    part: Range<usize>,
    config: ParserConfig,
    /// The records that the next one can lie in.
    stack: Vec<OpenLevel>,
    /// The name of the section, if there is one.
    net_name: Option<&'a [u8]>,
    /// Indentation width of the records at the top (`usize::MAX` = unset).
    root_indent: usize,
    /// The last record at the top, or `NO_NODE`.
    last_root: u32,
    /// How many records there were.
    records: u32,
    fields: Fields,
    sink: S,
}

/// The line that is read, for errors.
#[derive(Clone, Copy)]
struct Line<'a> {
    net_name: Option<&'a [u8]>,
    number: u64,
    /// Where it begins in the input.
    start: usize,
}

impl Line<'_> {
    /// Where a token of the line is in the input.
    #[inline]
    fn span(&self, token: (usize, usize)) -> Span {
        Span::new(self.start + token.0, self.start + token.1)
    }

    /// Build a positioned error, attaching the current net name if known.
    #[cold]
    fn error(&self, kind: NetErrorKind, rel: usize, ctx: &[u8]) -> NetError {
        let abs = (self.start + rel) as u64;
        let mut err = NetError::new(kind, abs, self.number, (rel + 1) as u32);
        if let Some(name) = self.net_name {
            err = err.with_net_name(name);
        }
        if !ctx.is_empty() {
            err = err.with_context(ctx);
        }
        err
    }
}

/// Whether a line has a token that is too long for a [`Span`].
#[inline]
fn has_long_token(line: &[u8]) -> bool {
    line.len() > Span::MAX_LEN
        && Tokens::new(line, 0).any(|(start, end)| end - start > Span::MAX_LEN)
}

/// Whether a line at column zero opens a new section.
#[inline]
fn is_header(line: &[u8], indent: &Indent) -> bool {
    indent.width == 0
        && line.len() >= 3
        && &line[0..3] == b"net"
        && (line.len() == 3 || matches!(line[3], b' ' | b'\t'))
}

impl<'a, S: Sink<'a>> Doc<'a, S> {
    /// Reads the part of `bytes`, which begins with a line. All positions are those in
    /// `bytes`.
    pub(crate) fn new(
        bytes: &'a [u8],
        part: Range<usize>,
        config: ParserConfig,
        sink: S,
    ) -> Doc<'a, S> {
        Doc {
            bytes,
            part,
            config,
            stack: Vec::new(),
            net_name: None,
            root_indent: usize::MAX,
            last_root: NO_NODE,
            records: 0,
            fields: Fields::new(config.mode),
            sink,
        }
    }

    /// Drive the parse over every line of the part.
    pub(crate) fn run(self) -> Result<S> {
        let before = &self.bytes[..self.part.start];
        self.run_from_line_one().map_err(|mut err| {
            err.line += memchr::memchr_iter(b'\n', before).count() as u64;
            err
        })
    }

    fn run_from_line_one(mut self) -> Result<S> {
        let bytes = &self.bytes[..self.part.end];
        let mut pos = self.part.start;
        let mut line_no = 1;

        while pos < bytes.len() {
            let (line_end, next) = match memchr::memchr(b'\n', &bytes[pos..]) {
                Some(i) => (pos + i, pos + i + 1),
                None => (bytes.len(), bytes.len()),
            };
            let line = strip_cr(&bytes[pos..line_end]);
            let at = Line {
                net_name: self.net_name,
                number: line_no,
                start: pos,
            };

            if line.len() > self.config.max_line_length || has_long_token(line) {
                return Err(at.error(NetErrorKind::LineTooLong, 0, b""));
            }

            let indent = measure_indent(line);
            if indent.content_start >= line.len() {
                // Blank line.
            } else if line[indent.content_start] == b'#' {
                if indent.width == 0 {
                    self.sink.comment(line);
                }
            } else if is_header(line, &indent) {
                self.start_section(line, pos..next, at)?;
            } else {
                self.handle_record(line, &indent, pos..next, at)?;
            }
            pos = next;
            line_no += 1;
        }

        if self.net_name.is_some() {
            self.finish_section();
        }
        Ok(self.sink)
    }

    /// Open a new section from a `net <name> <size>` header.
    fn start_section(&mut self, line: &'a [u8], text: Range<usize>, at: Line<'_>) -> Result<()> {
        if at.net_name.is_some() {
            self.finish_section();
        }
        let missing = Line {
            net_name: None,
            ..at
        };
        let mut toks = Tokens::new(line, 0);
        let _net = toks.next(); // "net", guaranteed by `is_header`.
        let (Some(name), Some(size_tok)) = (toks.next(), toks.next()) else {
            return Err(missing.error(NetErrorKind::InvalidNetHeader, line.len(), b""));
        };
        let size_bytes = &line[size_tok.0..size_tok.1];
        let size = parse_u32(size_bytes)
            .map_err(|_| missing.error(NetErrorKind::InvalidNetHeader, size_tok.0, size_bytes))?;

        self.sink.begin(Header {
            name: at.span(name),
            size,
            first: self.records,
            plain: toks.next().is_none()
                && toks.plain
                && is_plain_number(size_bytes)
                && text.len() == line.len() + 1,
            line: text,
        });
        self.root_indent = usize::MAX;
        self.last_root = NO_NODE;
        self.stack.clear();
        self.net_name = Some(&line[name.0..name.1]);
        Ok(())
    }

    /// Close the current section, finalising subtree boundaries.
    fn finish_section(&mut self) {
        let end = self.records;
        for level in self.stack.drain(..) {
            self.sink.close(level.node, end);
        }
        self.sink.end(end);
    }

    /// Parse and attach one `fill`/`gap` record.
    fn handle_record(
        &mut self,
        line: &'a [u8],
        indent: &Indent,
        text: Range<usize>,
        at: Line<'_>,
    ) -> Result<()> {
        let mode = self.config.mode;
        if at.net_name.is_none() {
            return Err(at.error(
                NetErrorKind::MissingNetHeader,
                indent.content_start,
                &line[indent.content_start..],
            ));
        }

        if indent.has_tab && mode != ParseMode::Permissive {
            return Err(at.error(NetErrorKind::TabIndentation, 0, b""));
        }

        let (mut node, query_name, plain) = self.fields.read(line, indent.content_start, at)?;

        // --- Indentation → parent / depth -------------------------------
        let number = self.records;
        while let Some(top) = self.stack.last() {
            if top.indent >= indent.width {
                self.sink.close(top.node, number);
                self.stack.pop();
            } else {
                break;
            }
        }

        let depth = self.stack.len();
        if depth > self.config.max_depth as usize {
            return Err(at.error(NetErrorKind::ExcessiveDepth, indent.content_start, b""));
        }

        // Strict-mode local structure: fill/gap alternation by depth and the
        // id-presence rules. Alternation is decided by depth parity: roots and
        // even depths are fills, odd depths are gaps.
        if mode == ParseMode::Strict {
            let want = if depth.is_multiple_of(2) {
                NodeKind::Fill
            } else {
                NodeKind::Gap
            };
            let has_id = self.fields.attributes.present.has(KnownAttr::ChainId);
            if node.kind != want || (node.kind == NodeKind::Fill) != has_id {
                return Err(at.error(NetErrorKind::StructuralViolation, indent.content_start, b""));
            }
        }

        self.check_indentation(indent.width, mode, at)?;

        // --- Commit node -------------------------------------------------
        if number >= MAX_NODES {
            return Err(at.error(NetErrorKind::ExcessiveNodes, 0, b""));
        }
        let siblings = match self.stack.last_mut() {
            Some(top) => {
                node.parent = top.node;
                &mut top.last_child
            }
            None => &mut self.last_root,
        };
        let sibling = std::mem::replace(siblings, number);
        node.depth = depth as u16;
        node.subtree_end = number + 1;
        self.sink.record(Found {
            node,
            query_name,
            attributes: &self.fields.attributes,
            extras: &self.fields.extras,
            number,
            sibling,
            plain: plain
                && indent.width == depth + 1
                && !indent.has_tab
                && text.len() == line.len() + 1,
            line: text,
        });
        self.records = number + 1;
        self.stack.push(OpenLevel {
            indent: indent.width,
            node: number,
            last_child: NO_NODE,
            child_indent: usize::MAX,
        });

        Ok(())
    }

    /// Record child/root indentation, and validate it for non-permissive modes.
    fn check_indentation(&mut self, width: usize, mode: ParseMode, at: Line<'_>) -> Result<()> {
        let (set, wanted) = match self.stack.last_mut() {
            Some(top) => (&mut top.child_indent, top.indent + 1),
            None => (&mut self.root_indent, 1),
        };
        let first = *set == usize::MAX;
        if first {
            if mode == ParseMode::Strict && width != wanted {
                return Err(at.error(NetErrorKind::InvalidIndentation, 0, b""));
            }
            *set = width;
        } else if width != *set && mode != ParseMode::Permissive {
            return Err(at.error(NetErrorKind::IndentationJump, 0, b""));
        }
        Ok(())
    }
}

/// Reads the fields of a record.
///
/// Most records of a NET are small gaps that end alike, with counts of 0. So the text
/// of the attributes is kept, and attributes with the same text are not read again.
pub(crate) struct Fields {
    mode: ParseMode,
    /// The attributes of the record read last.
    pub(crate) attributes: NodeAttributes,
    /// The text they were read from, and whether it is plain; see [`Found::plain`].
    /// Empty if they have a place in the text, which another record does not share.
    text: Vec<u8>,
    plain: bool,
    /// The undocumented ones.
    extras: Vec<ExtraAttribute>,
}

impl Fields {
    pub(crate) fn new(mode: ParseMode) -> Self {
        Fields {
            mode,
            attributes: NodeAttributes::default(),
            text: Vec::new(),
            plain: true,
            extras: Vec::new(),
        }
    }

    /// Reads the record of a line that has been read before. Spans count from the start
    /// of the line.
    #[cfg(feature = "write")]
    pub(crate) fn read_again<'a>(&mut self, line: &'a [u8]) -> Result<(NetNode, &'a [u8])> {
        let at = Line {
            net_name: None,
            number: 0,
            start: 0,
        };
        let (node, query_name, _) = self.read(line, measure_indent(line).content_start, at)?;
        Ok((node, query_name))
    }

    /// Reads the record that begins at `start` of a line, and gives it with the name of
    /// the query and whether it is plain. Its attributes are left in `attributes`.
    #[inline]
    fn read<'a>(
        &mut self,
        line: &'a [u8],
        start: usize,
        at: Line<'_>,
    ) -> Result<(NetNode, &'a [u8], bool)> {
        let mut toks = Tokens::new(line, start);
        let class = toks.next().expect("non-empty content yields a token");
        let kind = match &line[class.0..class.1] {
            b"fill" => NodeKind::Fill,
            b"gap" => NodeKind::Gap,
            other => return Err(at.error(NetErrorKind::InvalidRecordKind, class.0, other)),
        };

        let reference_start = field_u32(line, &mut toks, at)?;
        let reference_size = field_u32(line, &mut toks, at)?;
        let name = require(line, &mut toks, at)?;
        let strand = require(line, &mut toks, at)?;
        let strand_bytes = &line[strand.0..strand.1];
        let query_strand = match strand_bytes {
            &[byte] => Strand::from_byte(byte),
            _ => None,
        }
        .ok_or_else(|| at.error(NetErrorKind::InvalidStrand, strand.0, strand_bytes))?;
        let query_start = field_u32(line, &mut toks, at)?;
        let query_size = field_u32(line, &mut toks, at)?;

        // Checked coordinate ends.
        if reference_start.checked_add(reference_size).is_none()
            || query_start.checked_add(query_size).is_none()
        {
            return Err(at.error(NetErrorKind::CoordinateOverflow, class.0, b""));
        }

        let text = toks.rest();
        if text.is_empty() {
            self.attributes = NodeAttributes::default();
            self.text.clear();
            self.extras.clear();
            self.plain = true;
        } else if self.text != text {
            self.read_attributes(line, &mut toks, at)?;
            self.text.clear();
            let is_free = self.attributes.extra.is_empty()
                && matches!(self.attributes.net_type, NetTypeRepr::Known(_));
            if is_free {
                self.text.extend_from_slice(text);
            }
        }

        let node = NetNode {
            kind,
            query_strand,
            depth: 0,
            reference_start,
            reference_size,
            query_start,
            query_size,
            query_name: at.span(name),
            parent: NO_NODE,
            first_child: NO_NODE,
            next_sibling: NO_NODE,
            subtree_end: 0,
            attributes: NO_ATTRIBUTES,
        };
        Ok((node, &line[name.0..name.1], toks.plain && self.plain))
    }

    /// Parse the trailing `key value` pairs of a record.
    fn read_attributes(&mut self, line: &[u8], toks: &mut Tokens<'_>, at: Line<'_>) -> Result<()> {
        let mode = self.mode;
        let span = |token| at.span(token);
        self.extras.clear();
        let mut attrs = NodeAttributes::default();
        // The first attribute that may follow in a plain record.
        let mut next = KnownAttr::Type as u32 + 1;
        self.plain = true;

        while let Some(key) = toks.next() {
            let key_bytes = &line[key.0..key.1];
            let Some(value) = toks.next() else {
                return Err(at.error(NetErrorKind::OddAttributeCount, key.0, key_bytes));
            };
            let value_bytes = &line[value.0..value.1];
            let number = |err| at.error(num_int_kind(err), value.0, value_bytes);

            if let Some(attr) = KnownAttr::from_key(key_bytes) {
                if attrs.present.has(attr) && mode != ParseMode::Permissive {
                    return Err(at.error(NetErrorKind::DuplicateAttribute, key.0, key_bytes));
                }
                self.plain &= attr as u32 >= next && is_plain_number(value_bytes);
                next = attr as u32 + 1;
                match attr {
                    KnownAttr::ChainId => {
                        attrs.chain_id = parse_u64(value_bytes).map_err(number)?;
                        attrs.present.insert(KnownAttr::ChainId);
                    }
                    KnownAttr::AlignmentScore => {
                        attrs.alignment_score = parse_f64(value_bytes).map_err(|_| {
                            at.error(NetErrorKind::InvalidFloat, value.0, value_bytes)
                        })?;
                        attrs.present.insert(KnownAttr::AlignmentScore);
                    }
                    KnownAttr::AlignedBases => {
                        attrs.aligned_bases = parse_u32(value_bytes).map_err(number)?;
                        attrs.present.insert(KnownAttr::AlignedBases);
                    }
                    KnownAttr::Type => {
                        if let Some(known) = NetTypeKind::from_bytes(value_bytes) {
                            attrs.net_type = NetTypeRepr::Known(known);
                        } else if mode == ParseMode::Strict {
                            return Err(at.error(
                                NetErrorKind::UnknownNetType,
                                value.0,
                                value_bytes,
                            ));
                        } else {
                            attrs.net_type = NetTypeRepr::Other(span(value));
                        }
                        attrs.present.insert(KnownAttr::Type);
                    }
                    other => attrs.set_i32(other, parse_i32(value_bytes).map_err(number)?),
                }
            } else {
                if mode == ParseMode::Strict {
                    return Err(at.error(NetErrorKind::UnknownAttribute, key.0, key_bytes));
                }
                if self.extras.len() >= usize::from(u16::MAX) {
                    return Err(at.error(NetErrorKind::StructuralViolation, key.0, key_bytes));
                }
                self.plain = false;
                self.extras.push(ExtraAttribute {
                    key: span(key),
                    value: span(value),
                });
            }
        }
        self.plain &= toks.plain;

        attrs.extra.len = self.extras.len() as u16;
        self.attributes = attrs;
        Ok(())
    }
}

/// Pull the next token, mapping absence to `TooFewFields`.
#[inline]
fn require(line: &[u8], toks: &mut Tokens<'_>, at: Line<'_>) -> Result<(usize, usize)> {
    toks.next()
        .ok_or_else(|| at.error(NetErrorKind::TooFewFields, line.len(), b""))
}

/// Pull and parse the next `u32` fixed field.
#[inline]
fn field_u32(line: &[u8], toks: &mut Tokens<'_>, at: Line<'_>) -> Result<u32> {
    if let Some(number) = toks.plain_u32() {
        return Ok(number);
    }
    let tok = require(line, toks, at)?;
    let field = &line[tok.0..tok.1];
    toks.plain &= is_plain_number(field);
    parse_u32(field).map_err(|err| at.error(num_int_kind(err), tok.0, field))
}

/// Whether a number is written without a sign or a zero before it.
#[inline]
fn is_plain_number(field: &[u8]) -> bool {
    match field {
        [b'0'] => true,
        [first, rest @ ..] => matches!(first, b'1'..=b'9') && rest.iter().all(u8::is_ascii_digit),
        [] => false,
    }
}

/// Map an integer parse error to its error kind.
#[inline]
fn num_int_kind(e: NumErr) -> NetErrorKind {
    match e {
        NumErr::Invalid => NetErrorKind::InvalidInteger,
        NumErr::Overflow => NetErrorKind::NumericOverflow,
    }
}
