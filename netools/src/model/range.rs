// Copyright (c) 2026 Alejandro Gonzales-Irribarren <alejandrxgzi@gmail.com>
// Distributed under the terms of the GNU General Public License v3.0.

//! Coordinate intervals and the internal byte-range handle.

use crate::model::ids::Coord;

/// Half-open coordinate interval `[start, end)`.
///
/// Used for both reference and query axes. Construction does not enforce
/// `start <= end`; length queries saturate so a malformed interval never
/// panics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct NetRange {
    /// Inclusive start coordinate.
    pub start: Coord,
    /// Exclusive end coordinate.
    pub end: Coord,
}

impl NetRange {
    /// Construct a range from `start` and `end`.
    #[inline]
    pub const fn new(start: Coord, end: Coord) -> Self {
        NetRange { start, end }
    }

    /// Construct a range from a start coordinate and a size.
    #[inline]
    pub const fn from_start_size(start: Coord, size: Coord) -> Self {
        NetRange {
            start,
            end: start.saturating_add(size),
        }
    }

    /// Length of the interval (`end - start`), saturating at zero.
    #[inline]
    pub const fn len(&self) -> Coord {
        self.end.saturating_sub(self.start)
    }

    /// Whether the interval is empty.
    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.end <= self.start
    }

    /// Whether `pos` lies within `[start, end)`.
    #[inline]
    pub const fn contains(&self, pos: Coord) -> bool {
        pos >= self.start && pos < self.end
    }

    /// Whether `other` lies entirely within this interval.
    #[inline]
    pub const fn contains_range(&self, other: NetRange) -> bool {
        other.start >= self.start && other.end <= self.end
    }

    /// Whether the two half-open intervals share any position.
    #[inline]
    pub const fn overlaps(&self, other: NetRange) -> bool {
        self.start < other.end && other.start < self.end
    }
}

/// Internal byte-range handle into a shared backing buffer.
///
/// Stored inside arena nodes and attributes instead of an owned slice so that
/// the arena stays compact and cache-friendly. Resolved to real bytes on
/// demand against the reader's shared storage.
///
/// Eight bytes hold 40 bits for the start and 24 for the length: a NET can be
/// larger than 4 GiB, but no name in it is as long as 16 MiB.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) struct Span {
    start: u32,
    /// The upper 8 bits of the start, and the length.
    start_and_len: u32,
}

impl Span {
    /// Empty span at offset zero.
    pub(crate) const EMPTY: Span = Span {
        start: 0,
        start_and_len: 0,
    };

    /// The longest text of a span.
    pub(crate) const MAX_LEN: usize = (1 << Self::LEN_BITS) - 1;

    /// The longest buffer that spans can refer to.
    pub(crate) const MAX_BUFFER: u64 = 1 << 40;

    const LEN_BITS: u32 = 24;

    /// A span of at most [`Self::MAX_LEN`] bytes, in a buffer of at most
    /// [`Self::MAX_BUFFER`].
    #[inline]
    pub(crate) const fn new(start: usize, end: usize) -> Span {
        debug_assert!(start <= end && end - start <= Self::MAX_LEN);
        debug_assert!(end as u64 <= Self::MAX_BUFFER);
        Span {
            start: start as u32,
            start_and_len: ((start as u64 >> 32) as u32) << Self::LEN_BITS | (end - start) as u32,
        }
    }

    #[inline]
    pub(crate) const fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[inline]
    fn start(&self) -> u64 {
        u64::from(self.start_and_len >> Self::LEN_BITS) << 32 | u64::from(self.start)
    }

    #[inline]
    const fn len(&self) -> usize {
        self.start_and_len as usize & Self::MAX_LEN
    }

    /// Resolve this span against `bytes`. Returns an empty slice if the span is
    /// out of range (defensive; parser-produced spans are always in range).
    #[inline]
    pub(crate) fn resolve<'a>(&self, bytes: &'a [u8]) -> &'a [u8] {
        usize::try_from(self.start())
            .ok()
            .and_then(|start| bytes.get(start..)?.get(..self.len()))
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_pointer_width = "64")]
    #[test]
    fn spans_of_large_buffers() {
        let end = Span::MAX_BUFFER as usize;
        for start in [
            0,
            5,
            (1 << 32) - 1,
            1 << 32,
            (1 << 33) + 7,
            end - Span::MAX_LEN,
        ] {
            for len in [0, 1, Span::MAX_LEN] {
                let span = Span::new(start, start + len);
                assert_eq!((span.start(), span.len()), (start as u64, len));
                assert_eq!(span.is_empty(), len == 0);
            }
        }
        assert_eq!(size_of::<Span>(), 8);
        // Outside of the buffer there is nothing.
        assert_eq!(Span::new(1 << 32, (1 << 32) + 2).resolve(b"abc"), b"");
        assert_eq!(Span::new(2, 4).resolve(b"abc"), b"");
        assert_eq!(Span::new(1, 3).resolve(b"abc"), b"bc");
    }
}
