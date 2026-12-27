// Copyright (c) 2026 Alejandro Gonzales-Irribarren <alejandrxgzi@gmail.com>
// Distributed under the terms of the GNU General Public License v3.0.

//! Section boundary detection for parallel parsing.
//!
//! A NET file separates into independent sections at every `net` header that
//! begins at column zero. Such a line is found without a look at the others.

use crate::parser::common::strip_cr;

/// A section's byte span, in file order.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SectionSpan {
    /// Inclusive byte offset of the header line.
    pub(crate) start: usize,
    /// Exclusive byte offset where the next section (or EOF) begins.
    pub(crate) end: usize,
}

/// Whether a raw line (already stripped of a trailing CR) is a section header.
#[inline]
fn is_header_line(line: &[u8]) -> bool {
    line.len() >= 3 && &line[0..3] == b"net" && (line.len() == 3 || matches!(line[3], b' ' | b'\t'))
}

/// Locate every section span in `bytes`, in file order.
pub(crate) fn scan_sections(bytes: &[u8]) -> Vec<SectionSpan> {
    let is_header = |&start: &usize| {
        let line = &bytes[start..];
        let end = memchr::memchr(b'\n', line).unwrap_or(line.len());
        is_header_line(strip_cr(&line[..end]))
    };
    let first = bytes.starts_with(b"net").then_some(0);
    let more = memchr::memmem::find_iter(bytes, b"\nnet").map(|at| at + 1);
    let mut starts = first.into_iter().chain(more).filter(is_header).peekable();
    let mut spans = Vec::new();
    while let Some(start) = starts.next() {
        let end = starts.peek().copied().unwrap_or(bytes.len());
        spans.push(SectionSpan { start, end });
    }
    spans
}
