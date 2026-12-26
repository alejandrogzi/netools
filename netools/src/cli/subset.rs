// Copyright (c) 2026 Alejandro Gonzales-Irribarren <alejandrxgzi@gmail.com>
// Distributed under the terms of the GNU General Public License v3.0.

//! `netools subset`.

use std::collections::HashSet;
use std::io::Write;
use std::process::ExitCode;

use clap::Args as ClapArgs;

use super::common::{CliResult, Ctx, Files, Output, map_input};
use crate::align::{ChainSet, Piece, SectionPieces, SubsetOptions, Territory};
use crate::chainnet::ChainNetError;
use crate::parallel::write_in_order;

/// Cut chains to the fills of a NET (UCSC netChainSubset).
#[derive(Debug, ClapArgs)]
pub struct Args {
    /// NET made from the chains (`-` for stdin).
    net: String,

    /// The chains, plain or gzip.
    chain: String,

    /// Output chains (`-` for stdout).
    #[arg(short, long, default_value = "-")]
    output: String,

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
    #[arg(long, value_name = "PATH")]
    net_info: Option<String>,

    /// Reciprocal best NET for the column is_rbest of `--net-info`: 1 if all
    /// blocks of the output chain lie in fills of the same chain there, else 0.
    /// Without this NET the column is `.`.
    #[arg(long, value_name = "NET", requires = "net_info")]
    rbest_net: Option<String>,
}

pub fn run(args: Args, ctx: &Ctx) -> CliResult<ExitCode> {
    let mut files = Files::default();
    files.input([&args.net, &args.chain])?;
    files.input(&args.rbest_net)?;
    files.output("--output", [&args.output])?;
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
    let pieces: Vec<(&[u8], &Piece)> = sections
        .iter()
        .flat_map(|section| {
            let name = section.reference_name.as_slice();
            section.pieces.iter().map(move |piece| (name, piece))
        })
        .collect();

    let mut out = Output::create(&args.output, ctx.gzip)?;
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
        let rbest = match &args.rbest_net {
            Some(path) => Some(map_input(path, ctx, |net, _| Territory::new(net))?),
            None => None,
        };
        let rbest = rbest.map(|parts| parts.into_iter().collect::<Territory>());
        let mut out = Output::create(path, ctx.gzip)?;
        out.write_all(b"#chain\tid\tnet_level\tsyn_class\tis_rbest\tfill_score\n")?;
        for line in sections.iter().flat_map(|section| &section.comments) {
            out.write_all(line)?;
            out.write_all(b"\n")?;
        }
        write_in_order(&pieces, 16, &mut out, |first, pieces, text| {
            for (n, (name, piece)) in pieces.iter().enumerate() {
                let class = piece.syn_class.map_or(".", |class| class.as_str());
                let is_rbest = match &rbest {
                    Some(rbest) if rbest.holds(&chains.cut(piece, name)?) => "1",
                    Some(_) => "0",
                    None => ".",
                };
                writeln!(
                    text,
                    "{}\t{}\t{}\t{class}\t{is_rbest}\t{}",
                    first + n,
                    piece.chain_id,
                    piece.net_level,
                    piece.fill_score
                )?;
            }
            Ok::<_, ChainNetError>(())
        })?;
        out.finish()?;
    }
    Ok(ExitCode::SUCCESS)
}

/// Reads those chains of a file that the pieces are taken from.
pub(super) fn used_chains(path: &str, sections: &[SectionPieces]) -> CliResult<ChainSet> {
    let used: HashSet<u64> = sections
        .iter()
        .flat_map(|section| section.pieces.iter().map(|piece| piece.chain_id))
        .collect();
    ChainSet::open(path, |id| used.contains(&id)).map_err(|err| format!("{path}: {err}").into())
}
