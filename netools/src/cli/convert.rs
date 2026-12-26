// Copyright (c) 2026 Alejandro Gonzales-Irribarren <alejandrxgzi@gmail.com>
// Distributed under the terms of the GNU General Public License v3.0.

//! `netools convert`.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args as ClapArgs, ValueEnum};

use super::common::{CliResult, Ctx, Files, Output, map_input};
use super::subset::used_chains;
use crate::align::{Converter, Format, Genome, SectionPieces, SubsetOptions};

/// Write the alignments of a NET as axt, MAF or PAF.
///
/// axt is what netToAxt writes, with `--sort` what `netToAxt | axtSort` writes.
/// MAF is what `netToAxt | axtSort | axtToMaf` writes. PAF has the columns and
/// tags of `lastz --format=paf:wfmash`.
#[derive(Debug, ClapArgs)]
pub struct Args {
    /// NET made from the chains (`-` for stdin).
    net: String,

    /// The chains, plain or gzip.
    chain: String,

    /// Output format.
    #[arg(long, value_enum)]
    to: To,

    /// Reference genome, 2bit or FASTA.
    #[arg(short, long, value_name = "PATH")]
    reference: PathBuf,

    /// Query genome, 2bit or FASTA.
    #[arg(short, long, value_name = "PATH")]
    query: PathBuf,

    /// Output file (`-` for stdout).
    #[arg(short, long, default_value = "-")]
    output: String,

    /// Sort by reference position, as axtSort does. MAF is always sorted.
    #[arg(long)]
    sort: bool,

    /// End an alignment at a gap longer than this. The default is 100 for axt
    /// and MAF, as in netToAxt, and no limit for PAF. Where both genomes have a
    /// gap an alignment always ends.
    #[arg(long, value_name = "BASES")]
    max_gap: Option<u32>,

    /// Do not end alignments where another chain is inserted.
    #[arg(long)]
    no_split: bool,

    /// Text before the names of the reference sequences in MAF and PAF, exactly
    /// as given: `hg38.` makes `hg38.chr1`.
    #[arg(long, value_name = "TEXT", default_value = "")]
    reference_prefix: String,

    /// Text before the names of the query sequences in MAF and PAF.
    #[arg(long, value_name = "TEXT", default_value = "")]
    query_prefix: String,

    /// Where to put the gaps of PAF that repeats leave open: `canonical` gives
    /// the places of `paffy left_align --canonical`.
    #[arg(long, value_enum, value_name = "HOW")]
    left_align: Option<LeftAlign>,

    /// Add the id of the chain to PAF as `ci:i`.
    #[arg(long)]
    chain_id: bool,
}

/// Output formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum To {
    Axt,
    Maf,
    Paf,
}

/// Places for gaps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum LeftAlign {
    Canonical,
}

pub fn run(args: Args, ctx: &Ctx) -> CliResult<ExitCode> {
    let has_prefix = !args.reference_prefix.is_empty() || !args.query_prefix.is_empty();
    if args.to == To::Axt && has_prefix {
        return Err("--reference-prefix and --query-prefix are for MAF and PAF".into());
    }
    if args.to != To::Paf && (args.left_align.is_some() || args.chain_id) {
        return Err("--left-align and --chain-id are for PAF".into());
    }
    let mut files = Files::default();
    files.input([&args.net, &args.chain])?;
    files.input([&args.reference, &args.query])?;
    files.output("--output", [&args.output])?;
    let options = SubsetOptions {
        split_on_insert: !args.no_split,
        ..SubsetOptions::default()
    };
    let sections = map_input(&args.net, ctx, |net, text| {
        SectionPieces::with_text(net.as_ref(), text, &options)
    })?;
    let chains = used_chains(&args.chain, &sections)?;
    let (reference, query) = (Genome::open(&args.reference)?, Genome::open(&args.query)?);

    let format = match args.to {
        To::Axt => Format::Axt,
        To::Maf => Format::Maf,
        To::Paf => Format::Paf,
    };
    let mut converter = Converter::new(format, &reference, &query);
    converter.sort |= args.sort;
    converter.max_gap = args.max_gap.or(converter.max_gap);
    converter.reference_prefix = args.reference_prefix.into_bytes();
    converter.query_prefix = args.query_prefix.into_bytes();
    converter.canonical_gaps = args.left_align.is_some();
    converter.chain_ids = args.chain_id;

    let mut out = Output::create(&args.output, ctx.gzip)?;
    converter.write(&sections, &chains, &mut out)?;
    out.finish()?;
    Ok(ExitCode::SUCCESS)
}
