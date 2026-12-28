// Copyright (c) 2026 Alejandro Gonzales-Irribarren <alejandrxgzi@gmail.com>
// Distributed under the terms of the GNU General Public License v3.0.

//! `netools syntenic`.

use std::process::ExitCode;

use clap::Args as ClapArgs;

use super::common::{CliResult, Ctx, Files, Output, read_text};
use super::filter::ThresholdArgs;
use crate::{NetErrorKind, NetPredicate, Reader, ReaderOptions, Synteny, SyntenyRule};

/// Add synteny information to every fill (UCSC netSyntenic).
#[derive(Debug, ClapArgs)]
pub struct Args {
    /// Input NET (`-` for stdin).
    #[arg(default_value = "-")]
    input: String,

    /// Output NET (`-` for stdout).
    #[arg(short, long, default_value = "-")]
    output: String,

    /// Keep only syntenic fills, as `netools filter --syn` does (UCSC netFilter -syn).
    #[arg(long, group = "by_threshold")]
    filter: bool,

    #[command(flatten)]
    thresholds: ThresholdArgs,
}

pub fn run(args: Args, ctx: &Ctx) -> CliResult<ExitCode> {
    let mut files = Files::default();
    files.input([&args.input])?;
    files.output("--output", [&args.output])?;
    let text = read_text(&args.input)?;
    let options = reader_options(ctx);
    let net = if args.filter {
        let predicate = NetPredicate {
            synteny: Some(SyntenyRule::Syntenic((&args.thresholds).into())),
            ucsc: true,
            ..NetPredicate::new()
        };
        Synteny::find_filtered(text.as_bytes(), options, &predicate)
    } else {
        Synteny::find(text.as_bytes(), options)
    };
    write_edited(net, &args.output, ctx)
}

pub(super) fn reader_options(ctx: &Ctx) -> ReaderOptions {
    Reader::options()
        .parse_mode(ctx.parse_mode)
        .parallel(ctx.parallel)
        .build()
}

/// Writes a NET that is mostly a copy of its text. The output is made only now, after
/// all errors of the text.
pub(super) fn write_edited(
    net: crate::Result<Synteny<'_>>,
    output: &str,
    ctx: &Ctx,
) -> CliResult<ExitCode> {
    let net = match net {
        Ok(net) => Some(net),
        // As in the UCSC program, nothing makes nothing.
        Err(err) if err.kind() == NetErrorKind::EmptyInput => None,
        Err(err) => return Err(err.into()),
    };
    let mut out = Output::create(output, ctx.gzip)?;
    if let Some(net) = net {
        net.write(&mut out)?;
    }
    out.finish()?;
    Ok(ExitCode::SUCCESS)
}
