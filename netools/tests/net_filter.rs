// Copyright (c) 2026 Alejandro Gonzales-Irribarren <alejandrxgzi@gmail.com>
// Distributed under the terms of the GNU General Public License v3.0.

//! `netools filter` in the place of UCSC's `netFilter`. The answers here are those of
//! `netFilter`: the ignored tests ask it again, with its path in `NETFILTER`.
#![cfg(feature = "cli")]

use std::fmt::Write as _;
use std::io::Write as _;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

/// Runs a program with `net` as its standard input, and gives its output or its error.
fn run(program: &str, args: &[&str], net: &str) -> Result<String, String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // A program that stops early does not read everything.
    let _ = child.stdin.take().unwrap().write_all(net.as_bytes());
    let output = child.wait_with_output().unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    if output.status.success() {
        Ok(text(output.stdout))
    } else {
        Err(text(output.stderr))
    }
}

/// `netools filter` with 1 and with 3 threads.
fn filter(args: &str, net: &str) -> Result<String, String> {
    let [one, three] = ["1", "3"].map(|threads| {
        let mut all = vec!["--threads", threads, "filter", "-"];
        all.extend(args.split_whitespace());
        run(env!("CARGO_BIN_EXE_netools"), &all, net)
    });
    assert_eq!(one, three, "{args}\n{net}");
    one
}

fn net_filter(args: &str, net: &str) -> Result<String, String> {
    let program = std::env::var("NETFILTER").expect("the path of netFilter in NETFILTER");
    let args: Vec<&str> = args.split_whitespace().chain(["stdin"]).collect();
    run(&program, &args, net)
}

/// Where the records of a net start on the reference.
fn starts(net: &str) -> Vec<usize> {
    net.lines()
        .filter(|line| line.starts_with(' '))
        .map(|line| line.split_whitespace().nth(1).unwrap().parse().unwrap())
        .collect()
}

/// The thresholds of `--syn` in the order of its options.
const DEFAULTS: [u32; 5] = [300_000, 200_000, 20_000, 10_000, 200_000];
const OTHERS: [u32; 5] = [700, 90, 60, 50, 40];
const OURS: [&str; 5] = [
    "--min-top-score",
    "--min-syn-score",
    "--min-syn-size",
    "--min-syn-ali",
    "--max-far",
];
const THEIRS: [&str; 5] = [
    "-minTopScore",
    "-minSynScore",
    "-minSynSize",
    "-minSynAli",
    "-maxFar",
];

/// Fills around every threshold, one value away from it and at it, and whether they are
/// syntenic. Each is given by type, score, size, aligned bases and `qFar`.
fn around([top, score, size, ali, far]: [u32; 5]) -> Vec<(String, bool)> {
    let fill = |kind: &str, score: u32, size: u32, ali: u32, far: Option<u32>, syntenic: bool| {
        let far = far.map_or(String::new(), |far| format!(" qOver 0 qFar {far}"));
        let fill = format!("{size} q + 5 7 id 3 score {score} ali {ali}{far} type {kind}");
        (fill, syntenic)
    };
    let mut fills = Vec::new();
    // Large ones of any type. `far` alone would not do.
    for kind in ["top", "syn", "inv", "nonSyn", "odd"] {
        let is_top = kind == "top";
        let far = (!is_top).then_some(far + 1);
        fills.push(fill(kind, score, size, ali, far, true));
        fills.push(fill(kind, score + 1, size + 1, ali + 1, far, true));
        fills.push(fill(kind, score - 1, 9 * size, 9 * ali, far, false));
        fills.push(fill(kind, 9 * top, size - 1, 9 * ali, far, is_top));
        fills.push(fill(kind, 9 * top, 9 * size, ali - 1, far, is_top));
    }
    for (more, syntenic) in [(top - 1, false), (top, true), (top + 1, true)] {
        fills.push(fill("top", more, 1, 1, None, syntenic));
        fills.push(fill("nonSyn", more, 1, 1, None, false));
    }
    for kind in ["syn", "inv", "odd"] {
        for (far, syntenic) in [(0, true), (far - 1, true), (far, true), (far + 1, false)] {
            fills.push(fill(kind, 1, 1, 1, Some(far), syntenic));
        }
        fills.push(fill(kind, 1, 1, 1, None, true));
    }
    fills.push(fill("top", 1, 1, 1, Some(0), false));
    fills.push(fill("nonSyn", 1, 1, 1, Some(0), false));
    // Without a score and without aligned bases they are 0.
    fills.push(("5 q + 5 7 id 3 type top".into(), false));
    fills.push((format!("{size} q + 5 7 id 3 ali {ali} type top"), false));
    fills.push((format!("{size} q + 5 7 id 3 score {score} type top"), false));
    // These are gaps.
    fills.push(("5 q + 5 7".into(), true));
    fills.push(("5 q + 5 7 id 0 type nonSyn".into(), true));
    fills
}

/// One section with these fills, and where those start that `choose` takes.
fn net_of(fills: &[(String, bool)], choose: impl Fn(&str, bool) -> bool) -> (String, Vec<usize>) {
    let mut net = "net r 9000000\n".to_owned();
    for (start, (fill, _)) in fills.iter().enumerate() {
        writeln!(net, " fill {start} {fill}").unwrap();
    }
    let starts = fills.iter().enumerate();
    let starts = starts.filter(|(_, (fill, syntenic))| choose(fill, *syntenic));
    (net, starts.map(|(start, _)| start).collect())
}

/// The options for thresholds that are not the defaults.
fn thresholds(names: [&str; 5], between: &str, values: [u32; 5]) -> String {
    names
        .iter()
        .zip(values)
        .map(|(name, value)| format!(" {name}{between}{value}"))
        .collect()
}

#[test]
fn synteny_around_every_threshold() {
    for (values, options) in [
        (DEFAULTS, String::new()),
        (OTHERS, thresholds(OURS, " ", OTHERS)),
    ] {
        let fills = around(values);
        let (net, syntenic) = net_of(&fills, |_, syntenic| syntenic);
        let kept = filter(&format!("--syn{options}"), &net).unwrap();
        assert_eq!(starts(&kept), syntenic, "{net}");
        let is_gap = |fill: &str| !fill.contains(" id ") || fill.contains(" id 0 ");
        let (net, others) = net_of(&fills, |fill, syntenic| !syntenic || is_gap(fill));
        let kept = filter(&format!("--nonsyn{options}"), &net).unwrap();
        assert_eq!(starts(&kept), others, "{net}");
    }
}

/// Fills around the borders of `--chimp-syn`.
fn chimp_fills() -> Vec<(String, bool)> {
    let mut fills = Vec::new();
    for (kind, far, least) in [
        ("top", 0, 50),
        ("nonSyn", 0, 50),
        ("syn", 0, 15),
        ("syn", 999, 15),
        ("inv", 1000, 15),
        ("odd", 1000, 15),
        ("syn", 1001, 50),
        ("inv", 1001, 50),
    ] {
        for ali in [least - 1, least, least + 1] {
            let fill = format!("9 q + 5 7 id 3 score 9 ali {ali} qFar {far} type {kind}");
            fills.push((fill, ali >= least));
        }
    }
    fills.push(("9 q + 5 7 id 3 score 9 ali 15 type syn".into(), true));
    fills.push(("9000000 q + 5 7 id 3 score 9000000 type top".into(), false));
    fills.push(("9 q + 5 7".into(), true));
    fills
}

#[test]
fn chimp_synteny_around_every_threshold() {
    let (net, near) = net_of(&chimp_fills(), |_, near| near);
    let kept = filter("--chimp-syn", &net).unwrap();
    assert_eq!(starts(&kept), near, "{net}");
}

/// Two sections with a fill that fails around one that passes, and more that the
/// writer changes.
const NESTED: &str = "#a\nnet chr1 1000\n fill 1 90 q + 0 90 id 1 score 299999 ali 80 type top\n  \
     gap 11 40 q + 10 40\n   fill 12 9 q + 11 9 id 2 score 9 ali 9 qFar 0 qOver 9 qDup 0 type syn\n \
     fill 101 90 q + 100 90 id 3 score 300000.5 ali 80 qDup 0 type top tN 1 qN 2 mine 3\n#b\n  \
     gap 111 40 q + 110 40 tN 0 qN 0\n   \
     fill 112 9 z - 11 9 id 4 score 9 ali 9 type nonSyn\n    gap 113 1 z - 12 1\n     \
     fill 113 1 z - 12 1 id 5 score 1 ali 1 qFar 0 type syn\n   \
     fill 122 9 q - 121 9 id 6 score 8.5 ali 9 qFar 0 qOver 9 type inv\n  \
     gap 160 1 q + 159 0\nnet chr2 1000\n fill 1 9 q + 0 9 id 7 score 9 ali 9 type top\n  \
     gap 2 1 q + 1 1\nnet chr3 1000\n fill 5 9 q + 0 9 id 8 type syn\nnet chr4 1000\n";

#[test]
fn what_is_in_a_fill_that_fails_is_gone() {
    let syn = "net chr1 1000\n \
               fill 101 90 q + 100 90 id 3 score 300000 ali 80 qDup 0 type top tN 1 qN 2\n  \
               gap 111 40 q + 110 40 tN 0 qN 0\n   \
               fill 122 9 q - 121 9 id 6 score 8 ali 9 qOver 9 qFar 0 type inv\n  \
               gap 160 1 q + 159 0\nnet chr3 1000\n fill 5 9 q + 0 9 id 8 type syn\n";
    assert_eq!(filter("--syn", NESTED).unwrap(), syn);
    let nonsyn = "net chr1 1000\n fill 1 90 q + 0 90 id 1 score 299999 ali 80 type top\n  \
                  gap 11 40 q + 10 40\nnet chr2 1000\n fill 1 9 q + 0 9 id 7 score 9 ali 9 \
                  type top\n  gap 2 1 q + 1 1\n";
    assert_eq!(filter("--nonsyn", NESTED).unwrap(), nonsyn);
}

/// Nothing makes nothing, and a fill that is judged needs a type.
#[test]
fn nothing_and_no_type() {
    for net in ["", "#a\n", "net chr1 1000\n"] {
        for args in ["--syn", "--nonsyn", "--chimp-syn", "--ucsc --min-score 5"] {
            assert_eq!(filter(args, net).unwrap(), "", "{net}");
        }
    }
    let net = "net chr1 1000\n fill 1 90 q + 0 90 id 1 score 9 ali 9 type top\n  \
               gap 11 40 q + 10 40\n   fill 12 9 q + 11 9 id 2 score 400000 ali 9\n";
    // The fill around the one without a type fails here.
    assert_eq!(filter("--syn", net).unwrap(), "");
    for args in ["--nonsyn", "--syn --min-top-score 9", "--chimp-syn"] {
        let net = net.replace("ali 9 type", "ali 90 type");
        let error = filter(args, &net).unwrap_err();
        assert!(
            error.contains("no `type`") && error.contains("line 4,"),
            "{args}: {error}"
        );
    }
}

/// For the other options: at every border a record below, at and above it. The gaps
/// start at 1000 and more.
const PLACES: &str = "net chr1 5000\n fill 99 100 q + 199 50 id 1 score 99 ali 49 type top\n \
     fill 100 100 q + 200 50 id 2 score 100 ali 50 type syn\n \
     fill 101 100 z - 201 50 id 3 score 101 ali 51 type inv\n \
     fill 102 99 q_alt + 202 49 id 4 type nonSyn\n \
     fill 103 100 q_hap1 + 100 101 id 5 score 100.5 ali 1 type syn\n \
     fill 104 96 q_random - 101 99 id 6 score 1 ali 1 type syn\n \
     fill 105 95 chrUn_9 - 100 99 id 7 score 1 ali 1\n \
     gap 1000 9 q + 199 0\n gap 1001 10 z - 0 5\n gap 1002 11 q + 0 5\n \
     fill 2000 100 q + 0 100 id 8 score 500 ali 500 type top\n  \
     gap 2001 9 q + 0 9\n   fill 2002 5 q + 0 5 id 9 score 500 ali 500 type syn\n  \
     gap 2020 10 q + 0 9\n   fill 2021 5 q + 0 5 id 9 score 500 ali 500 type syn\n\
     net chr2 9\n fill 1 9 q + 0 9 id 1 score 500 ali 500 type top\n\
     net chr2_random 9\n fill 2 9 q + 0 9 id 1 score 500 ali 500 type top\n\
     net chr2_hap 9\n fill 3 9 q + 0 9 id 1 score 500 ali 500 type top\n\
     net chrU 9\n fill 4 9 q + 0 9 id 1 score 500 ali 500 type top\n";
/// Options of `netools filter`, those of `netFilter`, and where the records start.
#[rustfmt::skip]
const SAME: &[(&str, &str, &[usize])] = &[
    ("--min-score 100", "-minScore=100", &[100, 101, 103, 1000, 1001, 1002, 2000, 2001, 2002, 2020, 2021, 1, 2, 3, 4]),
    ("--max-score 100", "-maxScore=100", &[99, 100, 102, 104, 105, 1000, 1001, 1002]),
    ("--min-ali 50", "-minAli=50", &[100, 101, 1000, 1001, 1002, 2000, 2001, 2002, 2020, 2021, 1, 2, 3, 4]),
    ("--max-ali 50", "-maxAli=50", &[99, 100, 102, 103, 104, 105, 1000, 1001, 1002]),
    ("--min-reference-size 100", "-minSizeT=100", &[99, 100, 101, 103, 1000, 1001, 1002, 2000, 2001, 2020]),
    ("--min-query-size 50", "-minSizeQ=50", &[99, 100, 101, 103, 104, 105, 1000, 1001, 1002, 2000, 2001, 2020]),
    ("--min-gap 10", "-minGap=10", &[99, 100, 101, 102, 103, 104, 105, 1001, 1002, 2000, 2020, 2021, 1, 2, 3, 4]),
    ("--query-name q", "-q=q", &[99, 100, 1000, 1002, 2000, 2001, 2002, 2020, 2021, 1, 2, 3, 4]),
    ("--query-name q,z", "-q=q,z", &[99, 100, 101, 1000, 1001, 1002, 2000, 2001, 2002, 2020, 2021, 1, 2, 3, 4]),
    ("--not-query-name q", "-notQ=q", &[101, 102, 103, 104, 105, 1001]),
    ("--not-query-name z,q_alt", "-notQ=z,q_alt", &[99, 100, 103, 104, 105, 1000, 1002, 2000, 2001, 2002, 2020, 2021, 1, 2, 3, 4]),
    ("--reference-name chr2", "-t=chr2", &[1]),
    ("--reference-name chr1,chrU", "-t=chr1,chrU", &[99, 100, 101, 102, 103, 104, 105, 1000, 1001, 1002, 2000, 2001, 2002, 2020, 2021, 4]),
    ("--not-reference-name chr1", "-notT=chr1", &[1, 2, 3, 4]),
    ("--type top", "-type=top", &[99, 2000, 1, 2, 3, 4]),
    ("--type syn,inv", "-type=syn -type=inv", &[100, 101, 103, 104]),
    ("--kind fill", "-fill", &[99, 100, 101, 102, 103, 104, 105, 2000, 1, 2, 3, 4]),
    ("--kind gap", "-gap", &[1000, 1001, 1002]),
    ("--no-random", "-noRandom", &[99, 100, 101, 102, 103, 1000, 1001, 1002, 2000, 2001, 2002, 2020, 2021, 1, 3]),
    ("--no-hap", "-noHap", &[99, 100, 101, 104, 105, 1000, 1001, 1002, 2000, 2001, 2002, 2020, 2021, 1, 2, 4]),
    ("--reference-start 100-4294967295", "-tStartMin=100", &[100, 101, 102, 103, 104, 105, 1000, 1001, 1002, 2000, 2001, 2002, 2020, 2021]),
    ("--reference-start 0-100", "-tStartMax=100", &[99, 1000, 1001, 1002, 1, 2, 3, 4]),
    ("--reference-start 100-102", "-tStartMin=100 -tStartMax=102", &[100, 101, 1000, 1001, 1002]),
    ("--query-end 249-251", "-qEndMin=249 -qEndMax=251", &[99, 100, 1000, 1001, 1002]),
    ("--reference-end 200-4294967295", "-tEndMin=200", &[100, 101, 102, 103, 104, 105, 1000, 1001, 1002, 2000, 2001, 2002, 2020, 2021]),
    ("--reference-end 0-200", "-tEndMax=200", &[99, 1000, 1001, 1002, 1, 2, 3, 4]),
    ("--query-start 200-4294967295", "-qStartMin=200", &[100, 101, 102, 1000, 1001, 1002]),
    ("--query-start 0-200", "-qStartMax=200", &[99, 103, 104, 105, 1000, 1001, 1002, 2000, 2001, 2002, 2020, 2021, 1, 2, 3, 4]),
    ("--query-end 250-4294967295", "-qEndMin=250", &[100, 101, 102, 1000, 1001, 1002]),
    ("--query-end 0-250", "-qEndMax=250", &[99, 103, 104, 105, 1000, 1001, 1002, 2000, 2001, 2002, 2020, 2021, 1, 2, 3, 4]),
    ("--region 100-200", "-tOverlapStart=101 -tOverlapEnd=200", &[99, 100, 101, 102, 103, 104, 105, 1000, 1001, 1002]),
    ("--region 199-201", "-tOverlapStart=200 -tOverlapEnd=201", &[100, 101, 102, 103, 104, 105, 1000, 1001, 1002]),
    ("--query-region 200-250", "-qOverlapStart=201 -qOverlapEnd=250", &[99, 100, 101, 102, 103, 1000, 1001, 1002]),
    ("--syn --min-score 500 --min-gap 10", "-syn -minScore=500 -minGap=10", &[1001, 1002]),
];

#[test]
fn other_options() {
    for &(ours, theirs, answer) in SAME {
        let kept = filter(&format!("--ucsc {ours}"), PLACES).unwrap();
        assert_eq!(starts(&kept), answer, "{ours} for {theirs}");
    }
}

#[test]
fn options_that_do_not_go_together() {
    for args in [
        "--syn --nonsyn",
        "--nonsyn --chimp-syn",
        "--max-far 5",
        "--ucsc --min-top-score 5",
        "--chimp-syn --min-syn-ali 5",
        "--syn --tree-policy promote",
        "--ucsc --tree-policy retain-ancestors",
    ] {
        assert!(filter(args, PLACES).is_err(), "{args}");
    }
}

/// Compares an answer with that of `netFilter`, or that both have none.
#[track_caller]
fn same(ours: &str, theirs: &str, net: &str) -> Result<String, String> {
    let (answer, expected) = (filter(ours, net), net_filter(theirs, net));
    match &expected {
        Ok(expected) => assert_eq!(answer.as_ref(), Ok(expected), "{theirs}\n{net}"),
        Err(error) => assert!(answer.is_err(), "{theirs}: {error}\n{net}{answer:?}"),
    }
    expected
}

#[test]
#[ignore = "needs netFilter"]
fn the_answers_are_those_of_net_filter() {
    let theirs = thresholds(THEIRS, "=", OTHERS);
    for (values, ours, theirs) in [
        (DEFAULTS, String::new(), String::new()),
        (OTHERS, thresholds(OURS, " ", OTHERS), theirs),
    ] {
        let (net, _) = net_of(&around(values), |_, _| true);
        for (rule, name) in [("--syn", "-syn"), ("--nonsyn", "-nonsyn")] {
            let kept = same(
                &(rule.to_owned() + &ours),
                &(name.to_owned() + &theirs),
                &net,
            );
            assert!(starts(&kept.unwrap()).len() > 10);
        }
    }
    let (net, _) = net_of(&chimp_fills(), |_, _| true);
    assert!(starts(&same("--chimp-syn", "-chimpSyn", &net).unwrap()).len() > 10);
    for (ours, theirs) in [("--syn", "-syn"), ("--nonsyn", "-nonsyn")] {
        same(ours, theirs, NESTED).unwrap();
    }
    for &(ours, theirs, answer) in SAME {
        let kept = same(&format!("--ucsc {ours}"), theirs, PLACES).unwrap();
        assert_eq!(starts(&kept), answer);
    }
}

struct Random(u64);

impl Random {
    fn below(&mut self, end: usize) -> usize {
        self.0 = self.0.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(11);
        (self.0 >> 33) as usize % end
    }

    fn one<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.below(of.len())]
    }

    /// One of these numbers, or one next to it or far above.
    fn near(&mut self, numbers: &[u32]) -> u32 {
        let number = self.one(numbers);
        self.one(&[number - 1, number, number, number + 1, 9 * number])
    }
}

/// A net with everything that a condition looks at, near these thresholds.
fn random_net(random: &mut Random, [top, score, size, ali, far]: [u32; 5]) -> String {
    let mut net = random.one(&["", "#a\n", "\n"]).to_owned();
    // A type is missing in few nets, since `netFilter` stops there.
    let untyped = random.one(&[usize::MAX, usize::MAX, usize::MAX, 9]);
    for section in 0..random.below(9).min(3) {
        let name = random.one(&["r", "r", "r", "r_random", "chrUn_r", "r_hap", "r_alt1"]);
        writeln!(net, "net {name}{section} 99999").unwrap();
        let mut depth = 0;
        // `netFilter` does not read a section without a record in front of another one.
        for number in 0..1 + random.below(12) {
            // Fills and gaps take turns, as a rule.
            let is_fill = (depth % 2 == 0) != (random.below(20) == 0);
            let kind = if is_fill { "fill" } else { "gap" };
            let query = random.one(&["q", "q", "q", "z", "q_alt2", "z_random", "chrUn_q"]);
            let strand = random.one(&["+", "-"]);
            let indent = depth + 1;
            write!(
                net,
                "{:indent$}{kind} {}",
                "",
                100 * number + random.below(3)
            )
            .unwrap();
            write!(net, " {} {query} {strand}", random.near(&[size, 7, 100])).unwrap();
            write!(
                net,
                " {} {}",
                random.near(&[100, 200]),
                random.near(&[size, 100])
            )
            .unwrap();
            if is_fill {
                let types = ["top", "syn", "inv", "nonSyn", "syn", "odd"];
                let kind = if depth == 0 {
                    "top"
                } else {
                    random.one(&types)
                };
                let id = if random.below(30) == 0 { 0 } else { number + 1 };
                let fraction = random.one(&["", "", ".25", ".5", ".75"]);
                for (often, key, value) in [
                    (30, "id", id.to_string()),
                    (
                        20,
                        "score",
                        format!("{}{fraction}", random.near(&[top, score, 100])),
                    ),
                    (20, "ali", random.near(&[ali, 15, 50, 100]).to_string()),
                    (4, "qOver", random.near(&[100]).to_string()),
                    (8, "qFar", random.near(&[far, 1000, 1]).to_string()),
                    (4, "qDup", random.near(&[100]).to_string()),
                    (untyped, "type", kind.to_owned()),
                ] {
                    if random.below(often) != 0 {
                        write!(net, " {key} {value}").unwrap();
                    }
                }
            }
            for key in ["tN", "qN", "tR", "qTrf", "mine"] {
                if random.below(4) == 0 {
                    write!(net, " {key} {}", random.below(9)).unwrap();
                }
            }
            net.push('\n');
            depth = random.below(depth + 2);
        }
    }
    net
}

/// A random net and options for it: the output of `netFilter` with them, if there is one,
/// and without.
fn random_case(seed: u64) -> (Result<String, String>, String) {
    let mut random = Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
    let values = random.one(&[DEFAULTS, OTHERS]);
    let net = random_net(&mut random, values);
    let rule = random.one(&[
        ("--syn", "-syn"),
        ("--syn", "-syn"),
        ("--nonsyn", "-nonsyn"),
        ("--chimp-syn", "-chimpSyn"),
        ("--ucsc", ""),
    ]);
    let (mut ours, mut theirs) = (rule.0.to_owned(), rule.1.to_owned());
    if values == OTHERS && ["--syn", "--nonsyn"].contains(&rule.0) {
        ours += &thresholds(OURS, " ", values);
        theirs += &thresholds(THEIRS, "=", values);
    }
    for _ in 0..random.one(&[0, 0, 1, 2]) {
        let more = random.one(SAME);
        // An option can be given once.
        let is_new = !ours.contains(more.0.split(' ').next().unwrap());
        if is_new && !more.0.contains("--syn") {
            ours = format!("{ours} {}", more.0);
            theirs = format!("{theirs} {}", more.1);
        }
    }
    (same(&ours, &theirs, &net), net_filter("", &net).unwrap())
}

/// Random nets, as many as `NETS` says, with synteny rules and other options.
#[test]
#[ignore = "needs netFilter"]
fn random_nets_become_what_net_filter_makes_of_them() {
    let count = std::env::var("NETS").map_or(2000, |count| count.parse().unwrap());
    // Changed and not empty, empty, not changed, refused.
    let seen = [const { AtomicU64::new(0) }; 4];
    std::thread::scope(|scope| {
        for first in 0..4 {
            let seen = &seen;
            scope.spawn(move || {
                for seed in (first..count).step_by(4) {
                    let kind = match random_case(seed) {
                        (Ok(kept), _) if kept.is_empty() => 1,
                        (Ok(kept), all) if kept == all => 2,
                        (Ok(_), _) => 0,
                        (Err(_), _) => 3,
                    };
                    seen[kind].fetch_add(1, Ordering::Relaxed);
                }
            });
        }
    });
    println!("changed, empty, not changed, refused: {seen:?}");
    assert!(
        seen.iter()
            .all(|nets| nets.load(Ordering::Relaxed) > count / 100)
    );
}
