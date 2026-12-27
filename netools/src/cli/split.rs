// Copyright (c) 2026 Alejandro Gonzales-Irribarren <alejandrxgzi@gmail.com>
// Distributed under the terms of the GNU General Public License v3.0.

//! `netools split` — one file per section.

use std::collections::HashSet;
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

use crate::Writer;
use crate::cli::common::{CliResult, Ctx, Files, Output, read_input, sanitize_filename};

/// Split a NET file into one file per section.
#[derive(Debug, clap::Args)]
pub struct Args {
    /// Input NET file. Omit to read from stdin.
    #[arg(long, value_name = "PATH")]
    pub net: Option<String>,
    /// Output directory.
    #[arg(long, default_value = "split")]
    pub out_dir: String,
    /// Filename suffix for each section.
    #[arg(long, default_value = ".net")]
    pub suffix: String,
    /// Gzip-compress each output file.
    #[arg(long)]
    pub gzip: bool,
    /// Write a manifest TSV to this path.
    #[arg(long)]
    pub manifest: Option<String>,
}

pub fn run(args: Args, ctx: &Ctx) -> CliResult<ExitCode> {
    let mut files = Files::default();
    files.input(&args.net)?;
    let mut parts = Files::default();
    parts.input(&args.net)?;
    let reader = read_input(args.net.as_deref().unwrap_or("-"), ctx)?;

    let suffix = if args.gzip && !args.suffix.ends_with(".gz") {
        format!("{}.gz", args.suffix)
    } else {
        args.suffix.clone()
    };

    // All names first, so that nothing is written if one is that of the input.
    let mut used: HashSet<String> = HashSet::new();
    let mut paths: Vec<String> = Vec::new();
    for net in reader.nets() {
        let base = sanitize_filename(net.reference_name_bytes());
        let mut name = format!("{base}{suffix}");
        let mut counter = 1;
        while used.contains(&name) {
            name = format!("{base}.{counter}{suffix}");
            counter += 1;
        }
        let path = Path::new(&args.out_dir).join(&name);
        let path = path.to_string_lossy().into_owned();
        files.output(&format!("output {path}"), [&path])?;
        parts.output(&format!("output {path}.tmp"), [format!("{path}.tmp")])?;
        paths.push(path);
        used.insert(name);
    }
    files.output("--manifest", &args.manifest)?;
    std::fs::create_dir_all(&args.out_dir)?;

    let mut manifest_lines: Vec<String> = Vec::new();
    for (net, path) in reader.nets().zip(&paths) {
        // Atomic-ish write: write to a temporary then rename.
        let tmp = format!("{path}.tmp");
        {
            let gzip = if args.gzip { Some(true) } else { Some(false) };
            let mut out = Output::create(&tmp, gzip)?;
            {
                let mut writer = Writer::new(&mut out);
                writer.write_net(net)?;
            }
            out.finish()?;
        }
        std::fs::rename(&tmp, path)?;

        manifest_lines.push(format!(
            "{}\t{}\t{path}\t{}",
            net.reference_name().to_string_lossy(),
            net.reference_size(),
            net.len(),
        ));
    }

    if let Some(manifest_path) = &args.manifest {
        let mut file = std::fs::File::create(manifest_path)?;
        writeln!(file, "reference_name\treference_size\toutput_file\trecords")?;
        for line in &manifest_lines {
            writeln!(file, "{line}")?;
        }
    }

    eprintln!("wrote {} section(s) to {}", paths.len(), args.out_dir);
    Ok(ExitCode::SUCCESS)
}
