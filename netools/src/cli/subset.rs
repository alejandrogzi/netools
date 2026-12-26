// Copyright (c) 2026 Alejandro Gonzales-Irribarren <alejandrxgzi@gmail.com>
// Distributed under the terms of the GNU General Public License v3.0.

//! `netools subset`.

use std::borrow::Cow;
use std::collections::HashSet;
use std::io::Write;
#[cfg(feature = "table")]
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{ArgGroup, Args as ClapArgs};

#[cfg(feature = "table")]
use chaintools::table::{Layer, layer_file};

use super::common::{CliResult, Ctx, Files, Output, map_input};
use crate::align::{ChainSet, Piece, SectionPieces, SubsetOptions, Territory};
#[cfg(feature = "table")]
use crate::align::{TablePiece, write_net_layer};
use crate::chainnet::ChainNetError;
use crate::parallel::{map, write_in_order};

/// Cut chains to the fills of a NET (UCSC netChainSubset).
#[derive(Debug, ClapArgs)]
#[command(group = ArgGroup::new("info").multiple(true))]
pub struct Args {
    /// NET made from the chains (`-` for stdin).
    net: String,

    /// The chains, plain or gzip.
    chain: String,

    /// Output chains (`-` for stdout). Without this they go to stdout, unless there is
    /// a `--table`.
    #[arg(short, long)]
    output: Option<String>,

    /// Write the whole chain for every fill instead of the part it uses.
    #[arg(long, conflicts_with = "split_on_insert")]
    whole_chains: bool,

    /// Cut a fill where another chain is inserted into one of its gaps.
    #[arg(long)]
    split_on_insert: bool,

    /// Use only fills of this type (top, syn, inv, nonSyn).
    #[arg(long = "type", value_name = "TYPE")]
    net_type: Option<String>,

    /// Leave out fills whose chain is not in the chain file. Without this they
    /// are an error.
    #[arg(long)]
    skip_missing: bool,

    /// Write the gaps of the output chains here, reference and query, one a line.
    #[arg(long, value_name = "PATH")]
    gap_out: Option<String>,

    /// Write where each output chain comes from: a table with its number, id,
    /// net_level, syn_class, is_rbest and fill_score.
    #[arg(long, value_name = "PATH", group = "info")]
    net_info: Option<String>,

    /// Write the output chains and what `--net-info` says of them as the net layer of
    /// a chaintools table: a file that ends in .parquet, or with `--species` the folder
    /// of a store.
    #[cfg(feature = "table")]
    #[arg(
        long,
        value_name = "PATH",
        group = "info",
        requires = "split_on_insert"
    )]
    table: Option<PathBuf>,

    /// Name of the query genome in the store of `--table`.
    #[cfg(feature = "table")]
    #[arg(long, value_name = "NAME", requires = "table")]
    species: Option<String>,

    /// Reciprocal best NET for the column is_rbest of `--net-info`: 1 if all
    /// blocks of the output chain lie in fills of the same chain there, else 0.
    /// The range of a fill includes its gaps, so this is an approximation:
    /// `--rbest-chains` is exact. Without either the column is `.`.
    #[arg(long, value_name = "NET", requires = "info")]
    rbest_net: Option<String>,

    /// Reciprocal best chains for the column is_rbest of `--net-info`: 1 if they
    /// align all pairs of bases that the output chain aligns, else 0.
    #[arg(
        long,
        value_name = "CHAIN",
        requires = "info",
        conflicts_with = "rbest_net"
    )]
    rbest_chains: Option<String>,

    /// Cut the output chains where they enter or leave the reciprocal best chains.
    /// Then those with is_rbest 1 align exactly what the reciprocal best chains do.
    #[arg(long, requires = "rbest_chains", conflicts_with_all = ["rbest_net", "whole_chains"])]
    split_on_rbest: bool,
}

/// What `--net-info` compares with for its column is_rbest.
enum Best {
    Net(Territory),
    Chains(ChainSet),
}

pub fn run(args: Args, ctx: &Ctx) -> CliResult<ExitCode> {
    let mut files = Files::default();
    files.input([&args.net, &args.chain])?;
    files.input(args.rbest_net.iter().chain(&args.rbest_chains))?;
    #[cfg(feature = "table")]
    let table = table_path(&args.table, &args.species)?;
    #[cfg(not(feature = "table"))]
    let table = None::<std::path::PathBuf>;
    files.output("--table", &table)?;
    let output = args
        .output
        .or_else(|| table.is_none().then(|| "-".to_owned()));
    files.output("--output", &output)?;
    files.output("--gap-out", &args.gap_out)?;
    files.output("--net-info", &args.net_info)?;
    let options = SubsetOptions {
        whole_chains: args.whole_chains,
        split_on_insert: args.split_on_insert,
        net_type: args.net_type.map(String::into_bytes),
    };
    let mut sections = map_input(&args.net, ctx, |net, text| {
        SectionPieces::with_text(net.as_ref(), text, &options)
    })?;
    let chains = used_chains(&args.chain, &sections)?;
    if args.skip_missing {
        for section in &mut sections {
            let there = |piece: &Piece| chains.get(piece.chain_id).is_some();
            section.pieces.retain(there);
        }
    }
    let pieces = sections.iter().flat_map(|section| {
        let name = section.reference_name.as_slice();
        section.pieces.iter().map(move |piece| (name, piece))
    });
    let mut pieces: Vec<(&[u8], Cow<Piece>)> = pieces
        .map(|(name, piece)| (name, Cow::Borrowed(piece)))
        .collect();

    let best = match (&args.rbest_net, &args.rbest_chains) {
        (Some(path), _) => {
            let parts = map_input(path, ctx, |net, _| Territory::new(net))?;
            Some(Best::Net(parts.into_iter().collect()))
        }
        (None, Some(path)) => {
            let chains = ChainSet::open(path, |_| true).map_err(|err| format!("{path}: {err}"))?;
            Some(Best::Chains(chains))
        }
        (None, None) => None,
    };
    let is_rbest: Vec<Option<bool>> = match &best {
        None => vec![None; pieces.len()],
        Some(Best::Net(best)) => map(pieces.iter().collect(), |(name, piece)| {
            chains.cut(piece, name).map(|part| Some(best.holds(&part)))
        })
        .into_iter()
        .collect::<Result<_, _>>()?,
        Some(Best::Chains(best)) => {
            let runs = map(std::mem::take(&mut pieces), |(name, piece)| {
                chains
                    .runs(&piece, name, best)
                    .map(|runs| (name, piece, runs))
            });
            let mut flags = Vec::with_capacity(runs.len());
            let mut found = 0;
            for runs in runs {
                let (name, piece, runs) = runs?;
                found += runs
                    .iter()
                    .map(|run| run.bases * u64::from(run.held))
                    .sum::<u64>();
                if args.split_on_rbest {
                    for run in runs {
                        flags.push(Some(run.held));
                        pieces.push((name, Cow::Owned(run.piece)));
                    }
                } else {
                    flags.push(Some(runs.iter().all(|run| run.held)));
                    pieces.push((name, piece));
                }
            }
            let blocks = best.chains().iter().flat_map(|chain| &chain.blocks);
            let all: u64 = blocks.map(|block| u64::from(block.size)).sum();
            if found < all && !args.skip_missing && options.net_type.is_none() {
                log::warn!(
                    "{} of the {all} aligned bases of the reciprocal best chains are in no output \
                     chain: were they made from this NET?",
                    all - found
                );
            }
            flags
        }
    };
    drop(best);

    if let Some(path) = &output {
        let mut out = Output::create(path, ctx.gzip)?;
        for line in chains.comments() {
            out.write_all(line)?;
            out.write_all(b"\n")?;
        }
        write_in_order(&pieces, 16, &mut out, |_, pieces, text| {
            for (name, piece) in pieces {
                chains.cut(piece, name)?.write_to(text);
            }
            Ok::<_, ChainNetError>(())
        })?;
        out.finish()?;
    }

    #[cfg(feature = "table")]
    if let Some(path) = &table {
        let pieces: Vec<_> = pieces
            .iter()
            .zip(&is_rbest)
            .map(|((reference_name, piece), &is_rbest)| TablePiece {
                reference_name,
                piece,
                is_rbest,
            })
            .collect();
        let comments: Vec<Vec<u8>> = sections
            .iter()
            .flat_map(|section| section.comments.iter().cloned())
            .collect();
        write_table(path, &chains, &pieces, &comments)?;
    }

    if let Some(path) = &args.gap_out {
        let mut out = Output::create(path, ctx.gzip)?;
        write_in_order(&pieces, 16, &mut out, |_, pieces, text| {
            for (name, piece) in pieces {
                for (reference, query) in chains.cut(piece, name)?.gaps() {
                    writeln!(text, "{reference}\t{query}")?;
                }
            }
            Ok::<_, ChainNetError>(())
        })?;
        out.finish()?;
    }

    if let Some(path) = &args.net_info {
        let mut out = Output::create(path, ctx.gzip)?;
        out.write_all(b"#chain\tid\tnet_level\tsyn_class\tis_rbest\tfill_score\n")?;
        for line in sections.iter().flat_map(|section| &section.comments) {
            out.write_all(line)?;
            out.write_all(b"\n")?;
        }
        for (n, ((_, piece), is_rbest)) in pieces.iter().zip(&is_rbest).enumerate() {
            let class = piece.syn_class.map_or(".", |class| class.as_str());
            let is_rbest = is_rbest.map_or(".", |best| if best { "1" } else { "0" });
            let (id, level, score) = (piece.chain_id, piece.net_level, piece.fill_score);
            writeln!(out, "{n}\t{id}\t{level}\t{class}\t{is_rbest}\t{score}")?;
        }
        out.finish()?;
    }
    Ok(ExitCode::SUCCESS)
}

/// The file for `--table`, as `chaintools convert --to table` has it.
#[cfg(feature = "table")]
pub(super) fn table_path(
    table: &Option<PathBuf>,
    species: &Option<String>,
) -> CliResult<Option<PathBuf>> {
    let Some(path) = table else { return Ok(None) };
    let is_table = path.extension().is_some_and(|name| name == "parquet");
    match species {
        Some(_) if is_table => Err(format!(
            "with --species, --table is the folder of a store, not a file like {}",
            path.display()
        )
        .into()),
        Some(species) => Ok(Some(layer_file(path, species, Layer::Net)?)),
        None if is_table => Ok(Some(path.clone())),
        None => Err("--table has to end in .parquet, or needs --species".into()),
    }
}

/// Writes a net layer, and makes the folders for it.
#[cfg(feature = "table")]
pub(super) fn write_table(
    path: &Path,
    chains: &ChainSet,
    pieces: &[TablePiece<'_>],
    comments: &[Vec<u8>],
) -> CliResult<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let (chains, rows) = write_net_layer(path, chains, pieces, comments)?;
    log::info!("{}: {chains} chains, {rows} rows", path.display());
    Ok(())
}

/// Reads those chains of a file that the pieces are taken from.
pub(super) fn used_chains(path: &str, sections: &[SectionPieces]) -> CliResult<ChainSet> {
    let used: HashSet<u64> = sections
        .iter()
        .flat_map(|section| section.pieces.iter().map(|piece| piece.chain_id))
        .collect();
    ChainSet::open(path, |id| used.contains(&id)).map_err(|err| format!("{path}: {err}").into())
}
