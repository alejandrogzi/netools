// Copyright (c) 2026 Alejandro Gonzales-Irribarren <alejandrxgzi@gmail.com>
// Distributed under the terms of the GNU General Public License v3.0.

//! The records of a NET as BED, as UCSC's `netToBed` writes them.
//!
//! The rules were derived from the usage text of `netToBed` and from its answers to
//! small nets. Without an option every record is a line, gaps too. With one of them
//! the fills are lines with the name of the query, and:
//!
//! * a fill that is too small is left out with all that is in it;
//! * a fill is cut at its gaps of `max_gap` bases or more, also where nothing is left
//!   between them;
//! * what is in a gap comes after the piece before the gap, and before the rest.
//!
//! What a record is depends on its depth alone: the fills are at the top, in the gaps
//! of these, and so on.

use std::io::{self, Write};

use crate::io::reader::NetRef;
use crate::parser::error::{NetError, Result};

/// What [`NetRef::write_bed`] writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BedOptions {
    /// Cut fills at gaps of this size or more (`-maxGap`).
    pub max_gap: Option<u32>,
    /// Leave out fills smaller than this, and what is in them (`-minFill`).
    pub min_fill: Option<u32>,
}

/// A fill whose last piece, from `start` on, is not written yet.
struct Open<'a> {
    start: u32,
    end: u32,
    query_name: &'a [u8],
}

impl NetRef<'_> {
    /// Writes the section as UCSC's `netToBed` does.
    pub fn write_bed<W: Write>(&self, options: BedOptions, out: &mut W) -> Result<()> {
        write_bed(*self, options, out).map_err(NetError::from)
    }
}

fn write_bed<W: Write>(net: NetRef<'_>, options: BedOptions, out: &mut W) -> io::Result<()> {
    let name = net.reference_name_bytes();
    let line = |out: &mut W, start: u32, end: u32, query_name: Option<&[u8]>| {
        out.write_all(name)?;
        write!(out, "\t{start}\t{end}")?;
        if let Some(name) = query_name {
            out.write_all(b"\t")?;
            out.write_all(name)?;
        }
        out.write_all(b"\n")
    };
    if options == BedOptions::default() {
        return net.preorder().try_for_each(|record| {
            line(out, record.reference_start(), record.reference_end(), None)
        });
    }

    // The fills around the record, outermost first, each with its last piece.
    let mut open: Vec<Open<'_>> = Vec::new();
    // Where the records end that are left out with their fill.
    let mut skip = 0;
    for record in net.preorder() {
        if record.id().get() < skip {
            continue;
        }
        let depth = usize::from(record.depth());
        while open.len() > depth.div_ceil(2) {
            let fill = open.pop().expect("a fill");
            line(out, fill.start, fill.end, Some(fill.query_name))?;
        }
        let (start, end) = (record.reference_start(), record.reference_end());
        if depth % 2 == 1 {
            let fill = open.last_mut().expect("a gap lies in a fill");
            if options
                .max_gap
                .is_some_and(|size| record.reference_size() >= size)
            {
                line(out, fill.start, start, Some(fill.query_name))?;
                fill.start = end;
            }
        } else if options
            .min_fill
            .is_some_and(|size| record.reference_size() < size)
        {
            skip = record.subtree_end();
        } else {
            open.push(Open {
                start,
                end,
                query_name: record.query_name_bytes(),
            });
        }
    }
    for fill in open.iter().rev() {
        line(out, fill.start, fill.end, Some(fill.query_name))?;
    }
    Ok(())
}
