// Copyright (c) 2026 Alejandro Gonzales-Irribarren <alejandrxgzi@gmail.com>
// Distributed under the terms of the GNU General Public License v3.0.

//! `netools syntenic`.

use std::process::ExitCode;

use clap::Args as ClapArgs;

use super::common::{CliResult, Ctx, Files, Output, read_text};
use crate::{NetErrorKind, Reader, Synteny};

/// Add synteny information to every fill (UCSC netSyntenic).
#[derive(Debug, ClapArgs)]
pub struct Args {
    /// Input NET (`-` for stdin).
    #[arg(default_value = "-")]
    input: String,

    /// Output NET (`-` for stdout).
    #[arg(short, long, default_value = "-")]
    output: String,
}

pub fn run(args: Args, ctx: &Ctx) -> CliResult<ExitCode> {
    let mut files = Files::default();
    files.input([&args.input])?;
    files.output("--output", [&args.output])?;
    let text = read_text(&args.input)?;
    let options = Reader::options()
        .parse_mode(ctx.parse_mode)
        .parallel(ctx.parallel)
        .build();
    let net = match Synteny::find(text.as_bytes(), options) {
        Ok(net) => Some(net),
        // As in the UCSC program, nothing makes nothing.
        Err(err) if err.kind() == NetErrorKind::EmptyInput => None,
        Err(err) => return Err(err.into()),
    };
    let mut out = Output::create(&args.output, ctx.gzip)?;
    if let Some(net) = net {
        net.write(&mut out)?;
    }
    out.finish()?;
    Ok(ExitCode::SUCCESS)
}
