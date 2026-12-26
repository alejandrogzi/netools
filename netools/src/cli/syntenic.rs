// Copyright (c) 2026 Alejandro Gonzales-Irribarren <alejandrxgzi@gmail.com>
// Distributed under the terms of the GNU General Public License v3.0.

//! `netools syntenic`.

use std::process::ExitCode;

use clap::Args as ClapArgs;

use super::common::{CliResult, Ctx, read_input, write_ucsc};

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
    let mut reader = read_input(&args.input, ctx)?;
    reader.annotate_synteny();
    let nets: Vec<_> = reader.nets().collect();
    write_ucsc(&args.output, ctx, reader.comments(), &nets)?;
    Ok(ExitCode::SUCCESS)
}
