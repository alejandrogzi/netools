// Copyright (c) 2026 Alejandro Gonzales-Irribarren <alejandrxgzi@gmail.com>
// Distributed under the terms of the GNU General Public License v3.0.

//! Shared byte storage and the public zero-copy [`ByteSlice`].
//!
//! All textual data (sequence names, undocumented attribute keys and values,
//! and unrecognised type strings) is exposed as [`ByteSlice`] values that
//! borrow reference-counted backing storage. Parsing never requires valid
//! UTF-8, so genomic names with unusual bytes round-trip unchanged.

use std::borrow::Cow;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use crate::io::compression::{decompress_gzip, is_gzip};
use crate::model::Span;
use crate::parser::error::{NetError, NetErrorKind, Result};

/// Reference-counted backing buffer shared by every slice from one reader.
#[derive(Clone)]
pub(crate) enum SharedBytes {
    /// A buffer that the caller shares.
    Shared(Arc<[u8]>),
    /// An owned buffer, kept as it is: a copy into an `Arc<[u8]>` would need the
    /// memory twice.
    Owned(Arc<Vec<u8>>),
    /// A memory-mapped file.
    #[cfg(feature = "mmap")]
    Mapped(Arc<memmap2::Mmap>),
}

impl SharedBytes {
    /// Construct owned storage from a byte vector.
    #[inline]
    pub(crate) fn from_vec(data: Vec<u8>) -> SharedBytes {
        SharedBytes::Owned(Arc::new(data))
    }

    /// The same bytes, or what they are compressed from.
    pub(crate) fn decompressed(self) -> Result<SharedBytes> {
        if is_gzip(self.as_bytes()) {
            decompress_gzip(self.as_bytes()).map(SharedBytes::from_vec)
        } else {
            Ok(self)
        }
    }

    /// The backing bytes.
    #[inline]
    pub(crate) fn as_bytes(&self) -> &[u8] {
        match self {
            SharedBytes::Shared(bytes) => bytes,
            SharedBytes::Owned(bytes) => bytes,
            #[cfg(feature = "mmap")]
            SharedBytes::Mapped(map) => map,
        }
    }

    /// Checks that spans can refer to all of it.
    pub(crate) fn check_len(&self) -> Result<()> {
        if self.len() as u64 <= Span::MAX_BUFFER {
            return Ok(());
        }
        Err(NetError::new(NetErrorKind::NumericOverflow, 0, 0, 0)
            .with_context(b"input exceeds the limit of 1 TiB"))
    }

    /// Length of the backing buffer.
    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.as_bytes().len()
    }

    /// Build a public slice over a span of this storage.
    #[inline]
    pub(crate) fn slice(&self, span: Span) -> ByteSlice {
        ByteSlice {
            storage: self.clone(),
            span,
        }
    }
}

impl fmt::Debug for SharedBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SharedBytes::Shared(bytes) => {
                f.debug_struct("Shared").field("len", &bytes.len()).finish()
            }
            SharedBytes::Owned(bytes) => {
                f.debug_struct("Owned").field("len", &bytes.len()).finish()
            }
            #[cfg(feature = "mmap")]
            SharedBytes::Mapped(map) => f.debug_struct("Mapped").field("len", &map.len()).finish(),
        }
    }
}

/// A zero-copy view over a textual field, borrowing shared backing storage.
///
/// A `ByteSlice` keeps the backing buffer alive through a reference count, so
/// it remains valid after the reader that produced it is dropped.
#[derive(Clone)]
pub struct ByteSlice {
    storage: SharedBytes,
    span: Span,
}

impl ByteSlice {
    /// The referenced bytes.
    #[inline]
    pub fn as_bytes(&self) -> &[u8] {
        self.span.resolve(self.storage.as_bytes())
    }

    /// The referenced bytes as UTF-8, or `None` if not valid UTF-8.
    #[inline]
    pub fn as_str(&self) -> Option<&str> {
        std::str::from_utf8(self.as_bytes()).ok()
    }

    /// The referenced bytes as UTF-8, replacing invalid sequences.
    #[inline]
    pub fn to_string_lossy(&self) -> Cow<'_, str> {
        String::from_utf8_lossy(self.as_bytes())
    }

    /// Number of referenced bytes.
    #[inline]
    pub fn len(&self) -> usize {
        self.as_bytes().len()
    }

    /// Whether the slice is empty.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.span.is_empty()
    }
}

impl AsRef<[u8]> for ByteSlice {
    #[inline]
    fn as_ref(&self) -> &[u8] {
        self.as_bytes()
    }
}

impl PartialEq for ByteSlice {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.as_bytes() == other.as_bytes()
    }
}

impl Eq for ByteSlice {}

impl PartialEq<[u8]> for ByteSlice {
    #[inline]
    fn eq(&self, other: &[u8]) -> bool {
        self.as_bytes() == other
    }
}

impl PartialEq<&[u8]> for ByteSlice {
    #[inline]
    fn eq(&self, other: &&[u8]) -> bool {
        self.as_bytes() == *other
    }
}

impl Hash for ByteSlice {
    #[inline]
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_bytes().hash(state);
    }
}

impl fmt::Debug for ByteSlice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.to_string_lossy())
    }
}

impl fmt::Display for ByteSlice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_string_lossy())
    }
}
