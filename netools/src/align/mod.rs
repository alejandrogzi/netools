// Copyright (c) 2026 Alejandro Gonzales-Irribarren <alejandrxgzi@gmail.com>
// Distributed under the terms of the GNU General Public License v3.0.

//! NETs together with the chains they were made from, and with the genomes.
//!
//! * [`pieces`] and [`ChainSet`] cut chains to the fills of a NET, as
//!   `netChainSubset` does.
//! * [`reciprocal_best`] makes the reciprocal best chains and NETs, as the
//!   commands of `doRecipBest.pl` do, without files in between.
//! * [`Converter`] writes the alignments of a NET as axt, MAF or PAF: the first
//!   two as `netToAxt`, `axtSort` and `axtToMaf` do.
//! * `write_net_layer` (feature `table`) writes the cut chains as the net layer of
//!   a chaintools table.
//!
//! None of it was written from the sources of those programs. The rules come
//! from the formats and from what the programs answer to small inputs, and the
//! tests compare byte for byte.

mod chain;
mod convert;
mod rbest;
mod subset;
#[cfg(feature = "table")]
mod table;

pub use chaintools::seq::genome::Genome;

pub use chain::{ChainSet, PlacedBlock, PlacedChain, Side, read_chains};
pub use convert::{Converter, Format};
pub use rbest::{PreNetOptions, ReciprocalBest, pre_net, reciprocal_best, sort_by_score, stitch};
pub use subset::{Piece, Run, SectionPieces, SubsetOptions, Territory, pieces};
#[cfg(feature = "table")]
pub use table::{TablePiece, write_net_layer};
