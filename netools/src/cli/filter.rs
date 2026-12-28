// Copyright (c) 2026 Alejandro Gonzales-Irribarren <alejandrxgzi@gmail.com>
// Distributed under the terms of the GNU General Public License v3.0.

//! `netools filter` — predicate-based, tree-aware filtering.

use std::collections::HashSet;
use std::process::ExitCode;

use clap::ValueEnum;

use super::common::{CliResult, Ctx, Files, Output, read_input, read_text};
use super::syntenic::{reader_options, write_edited};
use crate::{
    NetPredicate, NetRange, NodeKind, Strand, Synteny, SyntenyRule, SyntenyThresholds,
    TreeFilterPolicy, Writer,
};

/// Tree-reshaping policy.
#[derive(Debug, Clone, Copy, ValueEnum, Default)]
pub enum TreePolicyArg {
    /// Remove failing records and their subtrees (UCSC-compatible).
    #[default]
    Prune,
    /// Keep matches and the ancestors on their paths.
    RetainAncestors,
    /// Reattach retained descendants to the nearest retained ancestor.
    Promote,
}

impl From<TreePolicyArg> for TreeFilterPolicy {
    fn from(value: TreePolicyArg) -> TreeFilterPolicy {
        match value {
            TreePolicyArg::Prune => TreeFilterPolicy::Prune,
            TreePolicyArg::RetainAncestors => TreeFilterPolicy::RetainAncestors,
            TreePolicyArg::Promote => TreeFilterPolicy::Promote,
        }
    }
}

/// When a fill counts as syntenic.
#[derive(Debug, Clone, clap::Args)]
pub struct ThresholdArgs {
    /// Minimum score of a top fill that is syntenic by its score alone [default: 300000].
    #[arg(long, requires = "by_threshold")]
    min_top_score: Option<f64>,
    /// Minimum score of a fill that is syntenic by its size [default: 200000].
    #[arg(long, requires = "by_threshold")]
    min_syn_score: Option<f64>,
    /// Minimum reference size of such a fill [default: 20000].
    #[arg(long, requires = "by_threshold")]
    min_syn_size: Option<u32>,
    /// Minimum aligned bases of such a fill [default: 10000].
    #[arg(long, requires = "by_threshold")]
    min_syn_ali: Option<u32>,
    /// Maximum distance on the query between a syntenic fill and its gap [default: 200000].
    #[arg(long, requires = "by_threshold")]
    max_far: Option<u32>,
}

impl From<&ThresholdArgs> for SyntenyThresholds {
    fn from(args: &ThresholdArgs) -> SyntenyThresholds {
        let least = SyntenyThresholds::default();
        SyntenyThresholds {
            min_top_score: args.min_top_score.unwrap_or(least.min_top_score),
            min_score: args.min_syn_score.unwrap_or(least.min_score),
            min_size: args.min_syn_size.unwrap_or(least.min_size),
            min_ali: args.min_syn_ali.unwrap_or(least.min_ali),
            max_far: args.max_far.unwrap_or(least.max_far),
        }
    }
}

/// Filter records by predicate.
#[derive(Debug, clap::Args)]
pub struct Args {
    /// Input file (`-` for stdin).
    pub input: String,
    /// Output file (`-` for stdout).
    #[arg(long, short, default_value = "-")]
    pub output: String,
    /// Keep only records of this kind (`fill` or `gap`).
    #[arg(long)]
    pub kind: Option<String>,
    /// Minimum score.
    #[arg(long)]
    pub min_score: Option<f64>,
    /// Maximum score.
    #[arg(long)]
    pub max_score: Option<f64>,
    /// Minimum aligned bases.
    #[arg(long)]
    pub min_ali: Option<u32>,
    /// Maximum aligned bases.
    #[arg(long)]
    pub max_ali: Option<u32>,
    /// Comma-separated list of accepted `type` values.
    #[arg(long, value_delimiter = ',')]
    pub r#type: Vec<String>,
    /// Comma-separated list of accepted chain ids.
    #[arg(long, value_delimiter = ',')]
    pub chain_id: Vec<u64>,
    /// Comma-separated list of accepted query names.
    #[arg(long, value_delimiter = ',')]
    pub query_name: Vec<String>,
    /// Comma-separated list of refused query names.
    #[arg(long, value_delimiter = ',')]
    pub not_query_name: Vec<String>,
    /// Comma-separated list of accepted reference names.
    #[arg(long, value_delimiter = ',')]
    pub reference_name: Vec<String>,
    /// Comma-separated list of refused reference names.
    #[arg(long, value_delimiter = ',')]
    pub not_reference_name: Vec<String>,
    /// Refuse sequences named `*_random` or `chrU*`, on both sides.
    #[arg(long)]
    pub no_random: bool,
    /// Refuse sequences with `_hap` or `_alt` in the name, on both sides.
    #[arg(long)]
    pub no_hap: bool,
    /// Accepted strand (`+` or `-`).
    #[arg(long)]
    pub strand: Option<char>,
    /// Minimum depth.
    #[arg(long)]
    pub min_depth: Option<u16>,
    /// Maximum depth.
    #[arg(long)]
    pub max_depth: Option<u16>,
    /// Restrict to records overlapping `START-END`.
    #[arg(long)]
    pub region: Option<String>,
    /// Restrict to records overlapping `START-END` on the query.
    #[arg(long)]
    pub query_region: Option<String>,
    /// Restrict to records that start in `START-END` on the reference.
    #[arg(long)]
    pub reference_start: Option<String>,
    /// Restrict to records that end in `START-END` on the reference.
    #[arg(long)]
    pub reference_end: Option<String>,
    /// Restrict to records that start in `START-END` on the query.
    #[arg(long)]
    pub query_start: Option<String>,
    /// Restrict to records that end in `START-END` on the query.
    #[arg(long)]
    pub query_end: Option<String>,
    /// Minimum size on the reference.
    #[arg(long)]
    pub min_reference_size: Option<u32>,
    /// Minimum size on the query.
    #[arg(long)]
    pub min_query_size: Option<u32>,
    /// Minimum size of a gap on the reference.
    #[arg(long)]
    pub min_gap: Option<u32>,
    /// Keep syntenic fills (UCSC netFilter -syn).
    #[arg(long, groups = ["synteny", "by_threshold"])]
    pub syn: bool,
    /// Keep fills that are not syntenic (UCSC netFilter -nonsyn).
    #[arg(long, groups = ["synteny", "by_threshold"])]
    pub nonsyn: bool,
    /// Keep syntenic fills of genomes as close as human and chimp (UCSC netFilter -chimpSyn).
    #[arg(long, group = "synteny")]
    pub chimp_syn: bool,
    #[command(flatten)]
    pub thresholds: ThresholdArgs,
    /// Judge and write as UCSC netFilter: gaps pass the bounds on scores and bases.
    #[arg(long)]
    pub ucsc: bool,
    /// Tree-reshaping policy.
    #[arg(long, value_enum, default_value_t = TreePolicyArg::Prune)]
    pub tree_policy: TreePolicyArg,
}

pub fn run(args: Args, ctx: &Ctx) -> CliResult<ExitCode> {
    let mut files = Files::default();
    files.input([&args.input])?;
    files.output("--output", [&args.output])?;
    let predicate = build_predicate(&args)?;
    let policy: TreeFilterPolicy = args.tree_policy.into();
    if predicate.ucsc {
        if policy != TreeFilterPolicy::Prune {
            return Err("--syn, --nonsyn, --chimp-syn and --ucsc need --tree-policy prune".into());
        }
        let text = read_text(&args.input)?;
        let net = Synteny::filtered(text.as_bytes(), reader_options(ctx), &predicate);
        return write_edited(net, &args.output, ctx);
    }

    let reader = read_input(&args.input, ctx)?;
    let mut out = Output::create(&args.output, ctx.gzip)?;
    {
        let mut writer = Writer::new(&mut out);
        for net in reader
            .nets()
            .filter(|net| predicate.matches_reference(net.reference_name_bytes()))
        {
            let filtered = net.filter(&predicate, policy);
            writer.write_net(filtered.as_ref())?;
        }
    }
    out.finish()?;
    Ok(ExitCode::SUCCESS)
}

fn build_predicate(args: &Args) -> CliResult<NetPredicate> {
    let mut p = NetPredicate::new();

    if let Some(kind) = &args.kind {
        let k = match kind.as_str() {
            "fill" => NodeKind::Fill,
            "gap" => NodeKind::Gap,
            other => return Err(format!("unknown kind `{other}`").into()),
        };
        p.kinds = Some([k].into_iter().collect());
    }
    p.min_score = args.min_score;
    p.max_score = args.max_score;
    p.min_ali = args.min_ali;
    p.max_ali = args.max_ali;
    if !args.r#type.is_empty() {
        p.types = Some(args.r#type.iter().map(|t| t.as_bytes().to_vec()).collect());
    }
    if !args.chain_id.is_empty() {
        p.chain_ids = Some(args.chain_id.iter().copied().collect::<HashSet<_>>());
    }
    let names = |names: &[String]| {
        let bytes = names.iter().map(|n| n.as_bytes().to_vec());
        (!names.is_empty()).then(|| bytes.collect())
    };
    p.query_names = names(&args.query_name);
    p.not_query_names = names(&args.not_query_name);
    p.reference_names = names(&args.reference_name);
    p.not_reference_names = names(&args.not_reference_name);
    p.no_random = args.no_random;
    p.no_haplotypes = args.no_hap;
    if let Some(strand) = args.strand {
        p.strand = Some(match strand {
            '+' => Strand::Forward,
            '-' => Strand::Reverse,
            other => return Err(format!("invalid strand `{other}`").into()),
        });
    }
    if args.chimp_syn {
        p.synteny = Some(SyntenyRule::Chimp);
    } else if args.syn {
        p.synteny = Some(SyntenyRule::Syntenic((&args.thresholds).into()));
    } else if args.nonsyn {
        p.synteny = Some(SyntenyRule::NonSyntenic((&args.thresholds).into()));
    }
    p.ucsc = args.ucsc || p.synteny.is_some();
    p.min_depth = args.min_depth;
    p.max_depth = args.max_depth;
    let range = |region: &Option<String>| -> CliResult<Option<NetRange>> {
        let Some(region) = region else {
            return Ok(None);
        };
        let (start, end) = region.split_once('-').ok_or("region must be START-END")?;
        let range = NetRange::new(start.trim().parse()?, end.trim().parse()?);
        Ok(Some(range))
    };
    p.reference_overlap = range(&args.region)?;
    p.query_overlap = range(&args.query_region)?;
    p.reference_start = range(&args.reference_start)?;
    p.reference_end = range(&args.reference_end)?;
    p.query_start = range(&args.query_start)?;
    p.query_end = range(&args.query_end)?;
    p.min_reference_size = args.min_reference_size;
    p.min_query_size = args.min_query_size;
    p.min_gap = args.min_gap;

    Ok(p)
}
