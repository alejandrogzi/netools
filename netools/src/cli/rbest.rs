// Copyright (c) 2026 Alejandro Gonzales-Irribarren <alejandrxgzi@gmail.com>
// Distributed under the terms of the GNU General Public License v3.0.

//! `netools rbest`.

#[cfg(feature = "table")]
use std::path::Path;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{ArgGroup, Args as ClapArgs};

use super::common::{CliResult, Ctx, Files, Output, map_input, write_ucsc};
use super::subset::used_chains;
#[cfg(feature = "table")]
use super::subset::{table_path, write_table};
use crate::OwnedNet;
#[cfg(feature = "table")]
use crate::align::{ChainSet, ReciprocalBest, TablePiece};
use crate::align::{PlacedChain, SectionPieces, SubsetOptions, read_chains, reciprocal_best};
use crate::chainnet::{ChainNetError, SequenceSizes};
#[cfg(feature = "table")]
use crate::parallel::map;
use crate::parallel::write_in_order;

/// Reciprocal best chains and NETs (UCSC doRecipBest.pl).
///
/// The input is the over.chain of the reference, or all chains together with the
/// NET made from them. Everything happens in memory.
#[derive(Debug, ClapArgs)]
#[command(group(ArgGroup::new("outputs").required(true).multiple(true)))]
pub struct Args {
    /// Chains, plain or gzip: those a NET uses (over.chain), or with `--net` all.
    chain: String,

    /// NET on the reference made from the chains; they are cut to it first.
    #[arg(long, value_name = "NET")]
    net: Option<String>,

    /// Ordered reference sizes in UCSC two-column form.
    #[arg(
        long,
        value_name = "PATH",
        required_unless_present = "reference_2bit",
        conflicts_with = "reference_2bit"
    )]
    reference_sizes: Option<PathBuf>,

    /// Read ordered reference sizes from a 2bit index.
    #[arg(long, value_name = "PATH")]
    reference_2bit: Option<PathBuf>,

    /// Ordered query sizes in UCSC two-column form.
    #[arg(
        long,
        value_name = "PATH",
        required_unless_present = "query_2bit",
        conflicts_with = "query_2bit"
    )]
    query_sizes: Option<PathBuf>,

    /// Read ordered query sizes from a 2bit index.
    #[arg(long, value_name = "PATH")]
    query_2bit: Option<PathBuf>,

    /// Output NET on the reference (`<ref>.<query>.rbest.net`).
    #[arg(long, value_name = "PATH", group = "outputs")]
    reference_net: Option<String>,

    /// Output chains on the reference (`<ref>.<query>.rbest.chain`).
    #[arg(long, value_name = "PATH", group = "outputs")]
    reference_chain: Option<String>,

    /// Output NET on the query (`<query>.<ref>.rbest.net`).
    #[arg(long, value_name = "PATH", group = "outputs")]
    query_net: Option<String>,

    /// Output chains on the query (`<query>.<ref>.rbest.chain`).
    #[arg(long, value_name = "PATH", group = "outputs")]
    query_chain: Option<String>,

    /// Write the chains on the reference, cut to their NET, as the net layer of a
    /// chaintools table: a file that ends in .parquet, or with `--species` the folder
    /// of a store.
    #[cfg(feature = "table")]
    #[arg(long, value_name = "PATH", group = "outputs")]
    table: Option<PathBuf>,

    /// Name of the query genome in the store of `--table`.
    #[cfg(feature = "table")]
    #[arg(long, value_name = "NAME", requires = "table")]
    species: Option<String>,
}

pub fn run(args: Args, ctx: &Ctx) -> CliResult<ExitCode> {
    let mut files = Files::default();
    files.input([&args.chain])?;
    files.input(&args.net)?;
    let sizes = [&args.reference_sizes, &args.query_sizes];
    let genomes = [&args.reference_2bit, &args.query_2bit];
    files.input([sizes, genomes].into_iter().flatten().flatten())?;
    files.output("--reference-net", &args.reference_net)?;
    files.output("--reference-chain", &args.reference_chain)?;
    files.output("--query-net", &args.query_net)?;
    files.output("--query-chain", &args.query_chain)?;
    #[cfg(feature = "table")]
    let table = table_path(&args.table, &args.species)?;
    #[cfg(feature = "table")]
    files.output("--table", &table)?;
    let sizes = |table: &Option<PathBuf>, genome: &Option<PathBuf>| match (table, genome) {
        (Some(path), _) => SequenceSizes::from_chrom_sizes(path),
        (None, Some(path)) => SequenceSizes::from_twobit(path),
        (None, None) => unreachable!("clap requires sizes"),
    };
    let reference_sizes = sizes(&args.reference_sizes, &args.reference_2bit)?;
    let query_sizes = sizes(&args.query_sizes, &args.query_2bit)?;

    let over = match &args.net {
        Some(net) => {
            let options = SubsetOptions::default();
            let sections = map_input(net, ctx, |net, text| {
                SectionPieces::with_text(net.as_ref(), text, &options)
            })?;
            let chains = used_chains(&args.chain, &sections)?;
            let mut over = Vec::new();
            for section in &sections {
                for piece in &section.pieces {
                    over.push(chains.cut(piece, &section.reference_name)?);
                }
            }
            over
        }
        None => {
            let bytes = crate::io::reader::open_path(args.chain.as_ref())?;
            read_chains(bytes.as_bytes(), |_| true)?.0
        }
    };
    let best = reciprocal_best(over, &reference_sizes, &query_sizes)?;

    let nets = |path: &Option<String>, nets: &[OwnedNet]| -> CliResult<()> {
        let nets: Vec<_> = nets.iter().map(OwnedNet::as_ref).collect();
        path.as_ref()
            .map_or(Ok(()), |path| write_ucsc(path, ctx, [].into_iter(), &nets))
    };
    nets(&args.reference_net, &best.reference_nets)?;
    nets(&args.query_net, &best.query_nets)?;
    for (path, chains) in [
        (&args.reference_chain, &best.reference_chains),
        (&args.query_chain, &best.query_chains),
    ] {
        if let Some(path) = path {
            write_chains(path, ctx, chains)?;
        }
    }
    #[cfg(feature = "table")]
    if let Some(path) = &table {
        write_best(path, best)?;
    }
    Ok(ExitCode::SUCCESS)
}

/// Writes what `netools subset --split-on-insert` makes of the NET and the chains on
/// the reference. All of it is reciprocal best.
#[cfg(feature = "table")]
fn write_best(path: &Path, best: ReciprocalBest) -> CliResult<()> {
    let options = SubsetOptions {
        split_on_insert: true,
        ..SubsetOptions::default()
    };
    let sections = map(best.reference_nets, |net| {
        SectionPieces::new(&net.as_ref(), &options)
    });
    let pieces = sections.iter().flat_map(|section| {
        section.pieces.iter().map(|piece| TablePiece {
            reference_name: &section.reference_name,
            piece,
            is_rbest: Some(true),
        })
    });
    let pieces: Vec<_> = pieces.collect();
    write_table(path, &ChainSet::new(best.reference_chains)?, &pieces, &[])
}

fn write_chains(path: &str, ctx: &Ctx, chains: &[PlacedChain]) -> CliResult<()> {
    let mut out = Output::create(path, ctx.gzip)?;
    write_in_order(chains, 16, &mut out, |_, chains, text| {
        chains.iter().for_each(|chain| chain.write_to(text));
        Ok::<_, ChainNetError>(())
    })?;
    out.finish()?;
    Ok(())
}
