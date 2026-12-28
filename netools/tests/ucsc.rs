// Copyright (c) 2026 Alejandro Gonzales-Irribarren <alejandrxgzi@gmail.com>
// Distributed under the terms of the GNU General Public License v3.0.

//! Output against the answers of the UCSC programs in `tests/fixtures/ucsc`,
//! byte for byte.
#![cfg(feature = "cli")]

use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use netools::Strand;
use netools::align::{ChainSet, Piece, PlacedBlock, PlacedChain, Side};

fn fixture(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/ucsc")
        .join(name);
    path.to_str().unwrap().to_owned()
}

/// Runs a command that writes to standard output, with 1 and with 3 threads,
/// and compares it with the answer of the UCSC program.
#[track_caller]
fn same(args: &[&str], answer: &str) {
    let expected = std::fs::read(fixture(answer)).unwrap();
    assert!(!expected.is_empty());
    for threads in ["1", "3"] {
        let output = Command::new(env!("CARGO_BIN_EXE_netools"))
            .args(["--threads", threads, "--log-level", "error"])
            // The threads have to do with a small stack: a large one is no help if they
            // take work from each other and nothing keeps the calls short.
            .env("RUST_MIN_STACK", "200000")
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        if output.stdout != expected {
            let (ours, theirs) = (
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&expected),
            );
            let line = ours
                .lines()
                .zip(theirs.lines())
                .position(|(a, b)| a != b)
                .unwrap_or_else(|| ours.lines().count().min(theirs.lines().count()));
            panic!(
                "{answer} differs at line {}, {threads} threads\nnetools: {:?}\nUCSC:    {:?}",
                line + 1,
                ours.lines().nth(line),
                theirs.lines().nth(line)
            );
        }
    }
}

#[test]
fn syntenic_is_net_syntenic() {
    same(&["syntenic", &fixture("raw.net")], "syntenic.net");
    // Query-side nets have gaps that reach out of their fills.
    same(&["syntenic", &fixture("q.raw.net")], "q.syntenic.net");
    // What is there already is counted again, not added up.
    same(&["syntenic", &fixture("syntenic.net")], "syntenic.net");
    // Has fills with a score of 0.
    for set in ["crowded", "zeros"] {
        let raw = fixture(&format!("{set}/raw.net"));
        same(&["syntenic", &raw], &format!("{set}/syntenic.net"));
    }
}

#[test]
fn filter_is_net_filter() {
    let thresholds = [
        ["--min-top-score", "3000"],
        ["--min-syn-score", "2000"],
        ["--min-syn-size", "100"],
        ["--min-syn-ali", "60"],
        ["--max-far", "5"],
    ];
    for (raw, syntenic, answer) in [
        ("raw.net", "noted.net", "syn.net"),
        ("crowded/raw.net", "crowded/syntenic.net", "crowded/syn.net"),
    ] {
        let (raw, syntenic) = (fixture(raw), fixture(syntenic));
        for args in [
            ["filter", "--syn", &syntenic],
            ["syntenic", "--filter", &raw],
        ] {
            same(&[&args, thresholds.as_flattened()].concat(), answer);
        }
    }
}

/// Compares a file that a command wrote besides its standard output.
#[track_caller]
fn same_file(args: &[&str], option: &str, answer: &str) {
    let folder = Folder::new();
    let path = folder.0.join(Path::new(answer).file_name().unwrap());
    let output = Command::new(env!("CARGO_BIN_EXE_netools"))
        .args(args)
        .args([option, path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let expected = std::fs::read_to_string(fixture(answer)).unwrap();
    assert!(!expected.is_empty());
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        expected,
        "{answer}"
    );
}

/// A folder of its own for each test, removed at the end.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let next = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("netools-ucsc-{}-{next}", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn subset_is_net_chain_subset() {
    let (net, chain) = (fixture("noted.net"), fixture("in.chain"));
    let subset = ["subset", &net, &chain];
    let with = |more: &[&'static str]| [&subset, more].concat();
    same(&subset, "subset.chain");
    same(&with(&["--split-on-insert"]), "subset.split.chain");
    same(&with(&["--whole-chains"]), "subset.whole.chain");
    same(&with(&["--type", "nonSyn"]), "subset.nonSyn.chain");
    same_file(&subset, "--gap-out", "subset.gaps");
    // Has a part with another score if it is multiplied before it is divided.
    let [net, chain] = ["syntenic.net", "in.chain"].map(|name| fixture(&format!("crowded/{name}")));
    same(&["subset", &net, &chain], "crowded/subset.chain");
    // Has blocks of 0 bases, also at the ends of the chains and of the parts.
    let [net, chain] = ["syntenic.net", "in.chain"].map(|name| fixture(&format!("zeros/{name}")));
    let subset = ["subset", &net, &chain];
    same(&subset, "zeros/subset.chain");
    let split = [&subset[..], &["--split-on-insert"]].concat();
    same(&split, "zeros/subset.split.chain");
}

/// `netools net` with blocks of 0 bases: a random set, and small chains where a rule of
/// its own decides. Where `chainNet` ends with a failed assertion this is an error.
#[test]
fn net_is_chain_net_with_blocks_of_0_bases() {
    let folder = Folder::new();
    let path = |name: &str| folder.0.join(name).to_str().unwrap().to_owned();
    let (r, q) = (path("r.net"), path("q.net"));
    let net = |chain: &str, sizes: [&str; 2], min_fill: u32| {
        let output = Command::new(env!("CARGO_BIN_EXE_netools"))
            .args(["net", "--chain", chain, "--reference-sizes", sizes[0]])
            .args(["--query-sizes", sizes[1], "--min-space", "1"])
            .args(["--min-score", "0", "--min-fill", &min_fill.to_string()])
            .args(["--reference-net", &r, "--query-net", &q])
            .output()
            .unwrap();
        let nets = [&r, &q].map(|path| std::fs::read_to_string(path).unwrap_or_default());
        let error = String::from_utf8(output.stderr).unwrap();
        output.status.success().then_some(nets).ok_or(error)
    };
    let [chain, r_sizes, q_sizes] =
        ["in.chain", "r.sizes", "q.sizes"].map(|name| fixture(&format!("zeros/{name}")));
    let nets = net(&chain, [&r_sizes, &q_sizes], 0).unwrap();
    for (net, answer) in nets.iter().zip(["raw.net", "q.raw.net"]) {
        let answer = std::fs::read_to_string(fixture(&format!("zeros/{answer}"))).unwrap();
        assert!(answer.len() > 3000 && *net == answer);
    }

    std::fs::write(path("r.sizes"), "r\t300\n").unwrap();
    std::fs::write(path("q.sizes"), "q\t400\n").unwrap();
    let cases = [
        // Blocks of 0 at both ends, and two gaps that touch.
        (
            0,
            "chain 5000 r 300 + 10 97 q 400 + 10 99 1\n0 5 5\n0 30 30\n20 3 0\n0 4 9\n20 5 5\n0\n\nchain 100 r 300 + 50 250 q 400 + 150 350 2\n200\n\n",
            Some(
                "net r 300\n fill 15 77 q + 15 79 id 1 score 5000 ali 40\n  gap 10 5 q + 10 5\n  gap 15 30 q + 15 30\n  gap 65 3 q + 65 0\n   fill 65 3 q + 165 3 id 2 score 2 ali 3\n  gap 68 4 q + 65 9\n   fill 68 4 q + 168 4 id 2 score 2 ali 4\n  gap 92 5 q + 94 5\n   fill 92 5 q + 192 5 id 2 score 2 ali 5\n fill 97 153 q + 197 153 id 2 score 76 ali 153\nnet q 400\n fill 15 79 r + 15 77 id 1 score 5000 ali 40\n  gap 10 5 r + 10 5\n  gap 15 30 r + 15 30\n  gap 65 9 r + 68 4\n  gap 94 5 r + 92 5\n fill 150 200 r + 50 200 id 2 score 100 ali 200\n",
            ),
        ),
        // The same on the other strand.
        (
            0,
            "chain 5000 r 300 + 10 97 q 400 - 10 99 1\n0 5 5\n0 30 30\n20 3 0\n0 4 9\n20 5 5\n0\n\nchain 100 r 300 + 50 250 q 400 + 150 350 2\n200\n\n",
            Some(
                "net r 300\n fill 15 77 q - 306 79 id 1 score 5000 ali 40\n  gap 10 5 q - 385 5\n  gap 15 30 q - 355 30\n  gap 65 3 q - 335 0\n   fill 65 3 q + 165 3 id 2 score 2 ali 3\n  gap 68 4 q - 326 9\n   fill 68 4 q + 168 4 id 2 score 2 ali 4\n  gap 92 5 q - 301 5\n   fill 92 5 q + 192 5 id 2 score 2 ali 5\n fill 97 153 q + 197 153 id 2 score 76 ali 153\nnet q 400\n fill 150 151 r + 50 151 id 2 score 76 ali 151\n fill 306 79 r - 15 77 id 1 score 5000 ali 40\n  gap 301 5 r - 72 25\n   fill 301 5 r + 201 5 id 2 score 2 ali 5\n  gap 326 9 r - 68 24\n   fill 326 9 r + 226 9 id 2 score 4 ali 9\n  gap 355 30 r - 15 50\n  gap 385 5 r - 10 5\n",
            ),
        ),
        // A fill of nothing else is written with 0 bases.
        (
            0,
            "chain 9000 r 300 + 10 150 q 400 + 10 50 1\n20 100 0\n20\n\nchain 4000 r 300 + 15 150 q 400 + 60 195 2\n5 20 20\n0 10 10\n0 7 7\n0 6 6\n0 67 67\n20\n\nchain 100 r 300 + 50 250 q 400 + 150 350 3\n200\n\n",
            Some(
                "net r 300\n fill 10 140 q + 10 40 id 1 score 9000 ali 40\n  gap 30 100 q + 30 0\n   fill 50 7 q + 95 7 id 2 score 0 ali 0\n    gap 40 10 q + 85 10\n    gap 50 7 q + 95 7\n     fill 50 7 q + 150 7 id 3 score 4 ali 7\n    gap 57 6 q + 102 6\n     fill 57 6 q + 157 6 id 3 score 3 ali 6\n   fill 63 67 q + 163 67 id 3 score 34 ali 67\n fill 150 100 q + 250 100 id 3 score 50 ali 100\nnet q 400\n fill 10 40 r + 10 140 id 1 score 9000 ali 40\n fill 60 135 r + 15 135 id 2 score 4000 ali 25\n  gap 65 20 r + 20 20\n  gap 85 10 r + 40 10\n  gap 95 7 r + 50 7\n  gap 102 6 r + 57 6\n  gap 108 67 r + 63 67\n   fill 150 25 r + 50 25 id 3 score 12 ali 25\n fill 195 155 r + 95 155 id 3 score 78 ali 155\n",
            ),
        ),
        // With a smallest size it is not, but its place is taken.
        (
            1,
            "chain 9000 r 300 + 10 150 q 400 + 10 50 1\n20 100 0\n20\n\nchain 4000 r 300 + 15 150 q 400 + 60 195 2\n5 20 20\n0 10 10\n0 7 7\n0 6 6\n0 67 67\n20\n\nchain 100 r 300 + 50 250 q 400 + 150 350 3\n200\n\n",
            Some(
                "net r 300\n fill 10 140 q + 10 40 id 1 score 9000 ali 40\n  gap 30 100 q + 30 0\n   fill 63 67 q + 163 67 id 3 score 34 ali 67\n fill 150 100 q + 250 100 id 3 score 50 ali 100\nnet q 400\n fill 10 40 r + 10 140 id 1 score 9000 ali 40\n fill 60 135 r + 15 135 id 2 score 4000 ali 25\n  gap 65 20 r + 20 20\n  gap 85 10 r + 40 10\n  gap 95 7 r + 50 7\n  gap 102 6 r + 57 6\n  gap 108 67 r + 63 67\n   fill 150 25 r + 50 25 id 3 score 12 ali 25\n fill 195 155 r + 95 155 id 3 score 78 ali 155\n",
            ),
        ),
        // A chain without a base takes its place too.
        (
            0,
            "chain 5000 r 300 + 60 78 q 400 + 60 78 1\n0 5 5\n0 6 6\n0 7 7\n0\n\nchain 100 r 300 + 50 250 q 400 + 150 350 2\n200\n\n",
            Some(
                "net r 300\n fill 50 10 q + 150 10 id 2 score 5 ali 10\n fill 78 172 q + 178 172 id 2 score 86 ali 172\nnet q 400\n fill 150 200 r + 50 200 id 2 score 100 ali 200\n",
            ),
        ),
        // One block of 0 alone in a space is no fill if a size is asked for.
        (
            1,
            "chain 9000 r 300 + 10 150 q 400 + 10 50 1\n20 100 0\n20\n\nchain 4000 r 300 + 15 160 q 400 + 60 205 2\n5 20 20\n0 100 100\n20\n\nchain 100 r 300 + 50 250 q 400 + 150 350 3\n200\n\n",
            Some(
                "net r 300\n fill 10 140 q + 10 40 id 1 score 9000 ali 40\n  gap 30 100 q + 30 0\n   fill 50 80 q + 150 80 id 3 score 40 ali 80\n fill 150 10 q + 195 10 id 2 score 1600 ali 10\n fill 160 90 q + 260 90 id 3 score 45 ali 90\nnet q 400\n fill 10 40 r + 10 140 id 1 score 9000 ali 40\n fill 60 145 r + 15 145 id 2 score 4000 ali 25\n  gap 65 20 r + 20 20\n  gap 85 100 r + 40 100\n   fill 150 35 r + 50 35 id 3 score 18 ali 35\n fill 205 145 r + 105 145 id 3 score 72 ali 145\n",
            ),
        ),
        // Without that `chainNet` stops.
        (
            0,
            "chain 9000 r 300 + 10 150 q 400 + 10 50 1\n20 100 0\n20\n\nchain 4000 r 300 + 15 160 q 400 + 60 205 2\n5 20 20\n0 100 100\n20\n\nchain 100 r 300 + 50 250 q 400 + 150 350 3\n200\n\n",
            None,
        ),
        // Nothing inside the borders of a fill: it stops.
        (
            1,
            "chain 9000 r 300 + 10 150 q 400 + 10 50 1\n20 100 0\n20\n\nchain 4000 r 300 + 15 160 q 400 + 60 205 2\n5 20 20\n0 60 60\n0 40 40\n20\n\nchain 100 r 300 + 50 250 q 400 + 150 350 3\n200\n\n",
            None,
        ),
        // On the other strand it goes on if the fill is not written.
        (
            21,
            "chain 9000 r 300 + 10 170 q 400 + 10 70 1\n30 100 0\n30\n\nchain 4000 r 300 + 15 175 q 400 - 60 220 2\n5 30 30\n0 60 60\n0 45 45\n20\n\nchain 100 r 300 + 50 250 q 400 + 150 350 3\n200\n\n",
            Some(
                "net r 300\n fill 10 160 q + 10 60 id 1 score 9000 ali 60\n  gap 40 100 q + 40 0\n   fill 110 30 q + 210 30 id 3 score 15 ali 30\n fill 170 80 q + 270 80 id 3 score 40 ali 80\nnet q 400\n fill 10 60 r + 10 160 id 1 score 9000 ali 60\n fill 150 30 r + 50 30 id 3 score 15 ali 30\n fill 180 160 r - 15 160 id 2 score 4000 ali 25\n  gap 200 45 r - 110 65\n   fill 200 45 r + 100 45 id 3 score 22 ali 45\n  gap 245 60 r - 50 60\n   fill 245 60 r + 145 60 id 3 score 30 ali 60\n  gap 305 30 r - 15 35\n   fill 305 30 r + 205 30 id 3 score 15 ali 30\n",
            ),
        ),
        // It counts 2 bases for each of the 4 blocks to see whether that is so.
        (
            8,
            "chain 9000 r 300 + 10 170 q 400 + 10 70 1\n30 100 0\n30\n\nchain 4000 r 300 + 15 175 q 400 - 60 220 2\n5 30 30\n0 60 60\n0 45 45\n20\n\nchain 100 r 300 + 50 250 q 400 + 150 350 3\n200\n\n",
            None,
        ),
        // But not on the NET of the query.
        (
            12,
            "chain 9000 r 300 + 100 120 q 400 + 0 20 1\n20\n\nchain 4000 r 300 + 10 50 q 400 - 337 400 2\n0 30 30\n0 8 31\n2\n\nchain 100 r 300 + 50 250 q 400 + 150 350 3\n200\n\n",
            None,
        ),
        // The same for a chain without a base: `chainNet` writes a fill at 2147483647.
        (
            1,
            "chain 9000 r 300 + 107 147 q 400 - 23 63 1\n40\n\nchain 5000 r 300 + 92 97 q 400 - 22 32 2\n0 5 10\n0\n\n",
            None,
        ),
        // Blocks of 0 at one place of the reference, but not of the query: it goes on.
        (
            8,
            "chain 9000 r 300 + 5 25 q 400 - 7 27 1\n20\n\nchain 5000 r 300 + 174 184 q 400 - 166 171 2\n0 5 0\n0 0 5\n0 5 0\n0\n\n",
            Some(
                "net r 300\n fill 5 20 q - 373 20 id 1 score 9000 ali 20\nnet q 400\n fill 373 20 r - 5 20 id 1 score 9000 ali 20\n",
            ),
        ),
        // Blocks of 0 at one place of the query: it stops.
        (
            1,
            "chain 9000 r 300 + 10 150 q 400 + 10 50 1\n20 100 0\n20\n\nchain 4000 r 300 + 15 150 q 400 + 60 188 2\n5 20 20\n0 10 10\n0 7 0\n0 6 6\n0 67 67\n20\n\nchain 100 r 300 + 50 250 q 400 + 150 350 3\n200\n\n",
            None,
        ),
    ];
    for (min_fill, chain, answer) in cases {
        std::fs::write(path("in.chain"), chain).unwrap();
        let sizes = [&*path("r.sizes"), &path("q.sizes")];
        match (net(&path("in.chain"), sizes, min_fill), answer) {
            (Ok(nets), Some(answer)) => assert_eq!(nets.concat(), answer, "{chain}"),
            (Err(error), None) => assert!(error.contains("a block of 0 bases"), "{error}"),
            (nets, answer) => panic!("{chain}{nets:?} instead of {answer:?}"),
        }
    }
}

#[test]
fn rbest_is_do_recip_best() {
    // In the crowded set many chains take bases that others have, and which of them
    // `chainPreNet` leaves out decides about the NETs.
    // The third one has blocks of 0 bases.
    let sets = [
        ("", "noted.net"),
        ("crowded/", "syntenic.net"),
        ("zeros/", "syntenic.net"),
    ];
    for (set, net) in sets {
        let file = |name: &str| fixture(&format!("{set}{name}"));
        let (over, r, q) = (file("over.chain"), file("r.sizes"), file("q.sizes"));
        let rbest = ["rbest", &over, "--reference-sizes", &r, "--query-sizes", &q];
        let (all, net) = (file("in.chain"), file(net));
        let from_net = [&["rbest", &all, "--net", &net], &rbest[2..]].concat();
        for args in [rbest.as_slice(), &from_net] {
            for (option, answer) in [
                ("--query-net", "rbest.qry.net"),
                ("--query-chain", "rbest.qry.chain"),
                ("--reference-chain", "rbest.ref.chain"),
                ("--reference-net", "rbest.ref.net"),
            ] {
                same_file(args, option, &format!("{set}{answer}"));
            }
        }
    }
}

#[test]
fn convert_is_net_to_axt_axt_sort_and_axt_to_maf() {
    let (net, chain) = (fixture("noted.net"), fixture("in.chain"));
    for kind in ["2bit", "fa"] {
        let (r, q) = (fixture(&format!("r.{kind}")), fixture(&format!("q.{kind}")));
        let convert = ["convert", &net, &chain, "-r", &r, "-q", &q, "--to"];
        let with = |more: &[&'static str]| [&convert, more].concat();
        same(&with(&["axt"]), "net.axt");
        same(&with(&["axt", "--sort"]), "net.sorted.axt");
        same(&with(&["axt", "--no-split"]), "net.nosplit.axt");
        same(&with(&["axt", "--max-gap", "20"]), "net.gap20.axt");
        let prefixes = [
            "maf",
            "--reference-prefix",
            "ref.",
            "--query-prefix",
            "qry.",
        ];
        same(&with(&prefixes), "net.maf");
    }
    // Blocks of 0 bases, one of them an alignment of its own.
    let [net, chain, r, q] = ["syntenic.net", "in.chain", "r.2bit", "q.2bit"]
        .map(|name| fixture(&format!("zeros/{name}")));
    let convert = ["convert", &net, &chain, "-r", &r, "-q", &q, "--to"];
    let with = |more: &[&'static str]| [&convert, more].concat();
    same(&with(&["axt"]), "zeros/net.axt");
    same(&with(&["axt", "--no-split"]), "zeros/net.nosplit.axt");
    same(&with(&["maf"]), "zeros/net.maf");
    let paf = output(&with(&["paf"]));
    assert!(paf.lines().count() > 30 && !paf.contains("cg:Z:\t") && !paf.contains("cg:Z:\n"));
}

/// BED comes from the NET alone.
#[test]
fn convert_to_bed_is_net_to_bed() {
    let to_bed = |net: &str, more: &[&str], answer: &str| {
        same(&[&["convert", net, "--to", "bed"], more].concat(), answer);
    };
    let net = fixture("noted.net");
    to_bed(&net, &[], "net.bed");
    to_bed(&net, &["--max-gap", "20"], "net.gap20.bed");
    let both = ["--max-gap", "5", "--min-fill", "30"];
    to_bed(&fixture("q.syntenic.net"), &both, "q.gap5.fill30.bed");

    // Gaps that reach out of a fill, have no bases, or lie over each other; and a gap at
    // the top with a fill in it: the depth decides, not the word. The last section with
    // records ends inside of two fills.
    let folder = Folder::new();
    let net = folder.0.join("in.net");
    std::fs::write(
        &net,
        "net r 1000\n fill 10 50 q + 20 90 id 1\n  gap 5 10 q + 40 10\n  gap 20 0 q + 40 10\n   \
         fill 20 0 z + 1 0 id 9\n  gap 30 10 q + 1 1\n   fill 32 7 y - 1 1 id 2\n    gap 33 3 y - 1 1\n  \
         gap 35 25 q + 1 1\n#x\n gap 100 9 w + 1 1\n  fill 102 3 v + 1 1 id 4\n \
         fill 200 80 q + 1 80 id 5\n  gap 220 50 q + 20 50\n   fill 230 20 x + 1 20 id 6\nnet s 9\n",
    )
    .unwrap();
    let convert = ["convert", net.to_str().unwrap(), "--to", "bed"];
    for (more, answer) in [
        (
            "",
            "10-60 5-15 20-20 20-20 30-40 32-39 33-36 35-60 100-109 102-105 200-280 220-270 230-250",
        ),
        (
            "--max-gap 0",
            "10-5q 15-20q 20-20z 20-30q 32-33y 36-39y 40-35q 60-60q 100-102w 105-109w 200-220q 230-250x 270-280q",
        ),
        (
            "--max-gap 10",
            "10-5q 20-20z 15-30q 32-39y 40-35q 60-60q 100-109w 200-220q 230-250x 270-280q",
        ),
        ("--min-fill 8", "10-60q 100-109w 230-250x 200-280q"),
        (
            "--min-fill 7 --max-gap 3",
            "10-5q 15-30q 32-33y 36-39y 40-35q 60-60q 100-102w 105-109w 200-220q 230-250x 270-280q",
        ),
    ] {
        let more: Vec<&str> = more.split_whitespace().collect();
        let bed = output(&[&convert, &more[..]].concat());
        let lines = bed.lines().map(|line| {
            let fields: Vec<&str> = line.split('\t').collect();
            assert!(fields[0] == "r" && fields.len() == if more.is_empty() { 3 } else { 4 });
            format!(
                "{}-{}{}",
                fields[1],
                fields[2],
                fields.get(3).unwrap_or(&"")
            )
        });
        assert_eq!(lines.collect::<Vec<_>>().join(" "), answer, "{more:?}");
    }

    // What the other formats need is needed there, and is wrong here.
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_netools"))
            .args(args)
            .output()
            .unwrap();
        (
            output.status.success(),
            String::from_utf8(output.stderr).unwrap(),
        )
    };
    let [net, chain, r, q] = ["noted.net", "in.chain", "r.2bit", "q.2bit"].map(fixture);
    let genomes = ["-r", &r, "-q", &q];
    for (args, problem) in [
        (vec!["--to", "maf", "-r", &r, "-q", &q], "<CHAIN>"),
        (vec![&chain, "--to", "axt", "-r", &r], "--query"),
        (vec!["--to", "bed", "--sort"], "the NET alone"),
        (
            [&[&chain, "--to", "bed"], &genomes[..]].concat(),
            "the NET alone",
        ),
        (
            [&[&chain, "--to", "paf", "--min-fill", "1"], &genomes[..]].concat(),
            "for BED",
        ),
    ] {
        let (ok, error) = run(&[&["convert", net.as_str()], &args[..]].concat());
        assert!(!ok && error.contains(problem), "{args:?}: {error}");
    }
}

/// The sequences of a FASTA file.
fn fasta(name: &str) -> HashMap<String, String> {
    let text = std::fs::read_to_string(fixture(name)).unwrap();
    let records = text.split('>').skip(1);
    records
        .map(|record| {
            let (name, bases) = record.split_once('\n').unwrap();
            (name.to_owned(), bases.replace('\n', ""))
        })
        .collect()
}

fn output(args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_netools"))
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

/// The alignments that the lines of a PAF file and the genomes give, in the layout
/// of an AXT file.
fn paf_to_axt(paf: &str) -> String {
    let (references, queries) = (fasta("r.fa"), fasta("q.fa"));
    let mut axt = String::new();
    for (n, line) in paf.lines().enumerate() {
        let fields: Vec<&str> = line.split('\t').collect();
        let number = |field: usize| fields[field].parse::<usize>().unwrap();
        let (q_size, mut q_start, mut q_end) = (number(1), number(2), number(3));
        let (r_start, r_end) = (number(7), number(8));
        assert_eq!(references[fields[5]].len(), number(6));
        assert_eq!(queries[fields[0]].len(), q_size);
        let reference = &references[fields[5]][r_start..r_end];
        let mut query = queries[fields[0]][q_start..q_end].to_owned();
        if fields[4] == "-" {
            (q_start, q_end) = (q_size - q_end, q_size - q_start);
            let complement = |base| match base {
                'A' => 'T',
                'C' => 'G',
                'G' => 'C',
                'T' => 'A',
                'a' => 't',
                'c' => 'g',
                'g' => 'c',
                't' => 'a',
                other => other,
            };
            query = query.chars().rev().map(complement).collect();
        }
        let tag = |name: &str| {
            let mut tags = fields[12..].iter();
            tags.find_map(|tag| tag.strip_prefix(name)).unwrap()
        };
        let (mut rows, mut at) = ([String::new(), String::new()], (0, 0));
        let (mut matches, mut columns) = (0, 0);
        for op in tag("cg:Z:").split_inclusive(|c: char| !c.is_ascii_digit()) {
            let (length, op) = op.split_at(op.len() - 1);
            let length: usize = length.parse().unwrap();
            let left = if op == "I" { 0 } else { length };
            let right = if op == "D" { 0 } else { length };
            let (left, right) = (&reference[at.0..][..left], &query[at.1..][..right]);
            for (a, b) in left.bytes().zip(right.bytes()) {
                assert_eq!(a.eq_ignore_ascii_case(&b), op == "=");
            }
            assert!("=XID".contains(op));
            matches += if op == "=" { length } else { 0 };
            columns += length;
            at = (at.0 + left.len(), at.1 + right.len());
            rows[0].push_str(if op == "I" { "" } else { left });
            rows[0].push_str(&"-".repeat(length - left.len()));
            rows[1].push_str(right);
            rows[1].push_str(&"-".repeat(length - right.len()));
        }
        assert_eq!(at, (reference.len(), query.len()));
        assert_eq!((matches, columns), (number(9), number(10)));
        writeln!(
            axt,
            "{n} {} {} {r_end} {} {} {q_end} {} {}\n{}\n{}\n",
            fields[5],
            r_start + 1,
            fields[0],
            q_start + 1,
            fields[4],
            tag("AS:i:"),
            rows[0],
            rows[1]
        )
        .unwrap();
    }
    axt
}

#[test]
fn paf_is_the_axt_in_other_words() {
    let (net, chain) = (fixture("noted.net"), fixture("in.chain"));
    let (r, q) = (fixture("r.2bit"), fixture("q.2bit"));
    let convert = [
        "convert",
        &net,
        &chain,
        "-r",
        &r,
        "-q",
        &q,
        "--to",
        "paf",
        "--max-gap",
    ];
    for (gap, answer) in [("100", "net.axt"), ("20", "net.gap20.axt")] {
        let paf = output(&[&convert, &[gap, "--chain-id"][..]].concat());
        // PAF has no comments.
        let expected = std::fs::read_to_string(fixture(answer)).unwrap();
        let lines = expected.split_inclusive('\n');
        let expected: String = lines.filter(|line| !line.starts_with('#')).collect();
        assert_eq!(paf_to_axt(&paf), expected);
        assert!(paf.lines().all(|line| line.contains("\tci:i:")));
    }

    let prefixes = ["--reference-prefix", "r.", "--query-prefix", "q."];
    let args = [&convert[..9], &prefixes, &["--left-align", "canonical"]].concat();
    same(&args, "canonical.paf");
    let plain = output(&[&convert[..9], &prefixes].concat());
    let canonical = std::fs::read_to_string(fixture("canonical.paf")).unwrap();
    let differ = plain.lines().zip(canonical.lines()).filter(|(a, b)| a != b);
    assert_eq!((plain.lines().count(), differ.count()), (91, 8));
}

/// A fill of a NET: where it is, its level from 1 on, and its line.
struct Fill {
    name: String,
    start: u32,
    end: u32,
    level: usize,
    line: String,
}

impl Fill {
    fn all(net: &str) -> Vec<Self> {
        let text = std::fs::read_to_string(fixture(net)).unwrap();
        let mut name = String::new();
        let mut fills = Vec::new();
        for line in text.lines() {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields[0] == "net" {
                name = fields[1].to_owned();
            }
            if fields[0] == "fill" {
                let start = fields[1].parse().unwrap();
                fills.push(Fill {
                    name: name.clone(),
                    start,
                    end: start + fields[2].parse::<u32>().unwrap(),
                    // Gaps are between them.
                    level: line.find("fill").unwrap().div_ceil(2),
                    line: line.to_owned(),
                });
            }
        }
        fills
    }

    fn value(&self, key: &str) -> &str {
        let mut fields = self.line.split_whitespace().skip_while(|f| *f != key);
        fields.nth(1).unwrap()
    }
}

#[test]
fn net_info_tells_of_every_chain() {
    let folder = Folder::new();
    let path = folder.0.join("info.tsv");
    let info = path.to_str().unwrap();
    let (net, chain) = (fixture("noted.net"), fixture("in.chain"));
    let rbest = fixture("rbest.ref.net");
    let subset = ["subset", &net, &chain, "--split-on-insert", "--net-info"];
    let with_rbest = [&subset, &[info, "--rbest-net", &rbest][..]].concat();
    let chains = output(&with_rbest);
    let lines = std::fs::read_to_string(info).unwrap();
    let mut lines = lines.lines();
    let header = "#chain\tid\tnet_level\tsyn_class\tis_rbest\tfill_score";
    assert_eq!(lines.next(), Some(header));
    // The comments of the net, in its order.
    let text = std::fs::read_to_string(&net).unwrap();
    let comments: Vec<&str> = text.lines().filter(|line| line.starts_with('#')).collect();
    assert!(comments.len() == 9 && lines.by_ref().take(9).eq(comments));

    let (fills, best) = (Fill::all("syntenic.net"), Fill::all("rbest.ref.net"));
    let headers = chains.lines().filter(|line| line.starts_with("chain "));
    let headers: Vec<Vec<&str>> = headers.map(|line| line.split(' ').collect()).collect();
    let (mut levels, mut bests) = (HashSet::new(), HashSet::new());
    for (n, header) in headers.iter().enumerate() {
        let [start, end] = [5, 6].map(|n: usize| header[n].parse::<u32>().unwrap());
        let is_of = |fill: &&Fill| {
            fill.name == header[2]
                && fill.value("id") == header[12]
                && fill.start <= start
                && end <= fill.end
        };
        // The fills of one chain do not overlap.
        let of: Vec<&Fill> = fills.iter().filter(is_of).collect();
        let [fill] = of[..] else {
            panic!("{} fills for {header:?}", of.len());
        };
        // No part here is spread over several fills of the best net.
        let is_best = best.iter().any(|fill| is_of(&fill));
        levels.insert(fill.level);
        bests.insert(is_best);
        let wanted = format!(
            "{n}\t{}\t{}\t{}\t{}\t{}",
            header[12],
            fill.level,
            fill.value("type"),
            u8::from(is_best),
            fill.value("score")
        );
        assert_eq!(lines.next(), Some(wanted.as_str()));
    }
    assert_eq!(lines.next(), None);
    assert!(headers.len() == 82 && levels.len() == 2 && bests.len() == 2);

    // Fills of other types count for the level, also if they are not taken.
    let rows = |path: &Path| -> Vec<String> {
        let text = std::fs::read_to_string(path).unwrap();
        let rows = text.lines().filter(|line| line.contains("\tnonSyn\t"));
        // All but the number of the chain in the output.
        rows.map(|line| line.split_once('\t').unwrap().1.to_owned())
            .collect()
    };
    let all = rows(&path);
    output(&[&with_rbest, &["--type", "nonSyn"][..]].concat());
    assert!(all.len() > 5 && rows(&path) == all);

    // Without the best net nobody knows, and a NET without types has none.
    output(&[&subset, &[info][..]].concat());
    let lines = std::fs::read_to_string(info).unwrap();
    let rows = |line: &&str| !line.starts_with('#');
    let mut unknown = lines.lines().filter(rows);
    assert!(unknown.all(|line| line.contains("\t.\t")));
    let raw = fixture("raw.net");
    output(&["subset", &raw, &chain, "--net-info", info]);
    let lines = std::fs::read_to_string(info).unwrap();
    let mut unknown = lines.lines().filter(rows);
    assert!(unknown.all(|line| line.contains("\t.\t.\t")));
    assert!(lines.lines().filter(rows).count() > 60);
}

/// The pairs of aligned bases of each chain of a file.
fn pairs(chains: &str) -> Vec<HashSet<String>> {
    let mut all: Vec<HashSet<String>> = Vec::new();
    let (mut names, mut at) = (String::new(), [0_u64; 2]);
    for line in chains.lines().filter(|line| !line.starts_with('#')) {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if let ["chain", _, r, _, _, r_start, _, q, _, strand, q_start, ..] = fields[..] {
            names = format!("{r} {q} {strand}");
            at = [r_start, q_start].map(|start| start.parse().unwrap());
            all.push(HashSet::new());
            continue;
        }
        let sizes: Vec<u64> = fields.iter().map(|size| size.parse().unwrap()).collect();
        if let Some(&size) = sizes.first() {
            let pairs = (0..size).map(|n| format!("{names} {} {}", at[0] + n, at[1] + n));
            all.last_mut().unwrap().extend(pairs);
            for (at, gap) in at.iter_mut().zip(sizes.get(1..).unwrap_or(&[]).iter()) {
                *at += size + gap;
            }
        }
    }
    all
}

/// With the reciprocal best chains the column is_rbest is about bases: what
/// `--split-on-rbest` flags aligns the pairs that they do, no more and no less.
#[test]
fn is_rbest_selects_the_reciprocal_best_chains() {
    let folder = Folder::new();
    let info = folder.0.join("info.tsv");
    let info = info.to_str().unwrap();
    let flags = || -> Vec<bool> {
        let lines = std::fs::read_to_string(info).unwrap();
        let rows = lines.lines().filter(|line| !line.starts_with('#'));
        rows.enumerate()
            .map(|(n, line)| {
                let fields: Vec<&str> = line.split('\t').collect();
                assert!(fields.len() == 6 && fields[0] == n.to_string(), "{line}");
                fields[4] == "1"
            })
            .collect()
    };
    for (set, net) in [("", "noted.net"), ("crowded/", "syntenic.net")] {
        let file = |name: &str| fixture(&format!("{set}{name}"));
        let (net, chain, best) = (file(net), file("in.chain"), file("rbest.ref.chain"));
        let subset = ["subset", &net, &chain, "--split-on-insert"];
        let plain = output(&subset);
        let wanted = pairs(&std::fs::read_to_string(&best).unwrap());
        let wanted: HashSet<String> = wanted.into_iter().flatten().collect();
        let exact = ["--net-info", info, "--rbest-chains", &best];

        // The parts stay; one is flagged if all of its pairs are there.
        let chains = output(&[&subset, &exact[..]].concat());
        assert!(chains == plain);
        let whole = flags();
        let parts = pairs(&chains);
        assert!(
            whole.iter().eq(&parts
                .iter()
                .map(|part| part.is_subset(&wanted))
                .collect::<Vec<_>>())
        );

        // Cut, but only where a part is of both kinds: the others are as before.
        let chains = output(&[&subset, &exact[..], &["--split-on-rbest"]].concat());
        let runs = pairs(&chains);
        let cut = flags();
        assert!(runs.len() == cut.len() && runs.iter().all(|run| !run.is_empty()));
        let of = |kind: bool| {
            let runs = runs
                .iter()
                .zip(&cut)
                .filter(move |(_, flag)| **flag == kind);
            runs.flat_map(|(run, _)| run)
        };
        assert!(of(true).count() == wanted.len() && of(true).all(|pair| wanted.contains(pair)));
        assert!(of(false).all(|pair| !wanted.contains(pair)));
        let (before, after) = (parts.iter().flatten(), runs.iter().flatten());
        assert!(before.clone().count() == after.clone().count());
        assert!(before.collect::<HashSet<_>>() == after.collect::<HashSet<_>>());
        let mut mixed = 0;
        for (part, text) in parts.iter().zip(plain.split_inclusive("\n\n")) {
            if part.is_subset(&wanted) || part.is_disjoint(&wanted) {
                assert!(chains.contains(text), "{text}");
            } else {
                mixed += 1;
            }
        }
        assert!(mixed > 5 && runs.len() > parts.len() + mixed / 2);
    }

    // The same two bases: the id and one of the places are not enough.
    let write = |name: &str, text: &str| {
        let path = folder.0.join(name);
        std::fs::write(&path, text).unwrap();
        path.to_str().unwrap().to_owned()
    };
    let chain = write("one.chain", "chain 90 r 50 + 0 30 q 60 + 0 30 1\n30\n\n");
    let net = write(
        "one.net",
        "net r 50\n fill 0 30 q + 0 30 id 1 score 90 ali 30\n",
    );
    for (best, wanted) in [
        ("r 50 + 5 25 q 60 + 5 25 1\n20", "0-5 0,5-25 1,25-30 0"),
        ("r 50 + 0 30 q 60 + 0 31 1\n9 0 1\n21", "0-9 1,9-30 0"),
        (
            "r 50 + 0 30 q 60 + 0 30 1\n9 2 2\n0 1 1\n18",
            "0-9 1,9-12 0,12-30 1",
        ),
        ("r 50 + 0 30 q 60 + 1 31 1\n30", "0-30 0"),
        ("r 50 + 0 30 q 60 - 0 30 1\n30", "0-30 0"),
        ("r 50 + 0 30 p 60 + 0 30 1\n30", "0-30 0"),
        ("s 50 + 0 30 q 60 + 0 30 1\n30", "0-30 0"),
        ("r 50 + 0 30 q 60 + 0 30 2\n30", "0-30 0"),
    ] {
        let best = write("best.chain", &format!("chain 90 {best}\n\n"));
        let chains = output(&[
            "--log-level",
            "error",
            "subset",
            &net,
            &chain,
            "--split-on-rbest",
            "--rbest-chains",
            &best,
            "--net-info",
            info,
        ]);
        let headers = chains.lines().filter(|line| line.starts_with("chain "));
        let places = headers.map(|line| {
            let fields: Vec<&str> = line.split(' ').collect();
            format!("{}-{}", fields[5], fields[6])
        });
        let runs: Vec<String> = places
            .zip(flags())
            .map(|(place, flag)| format!("{place} {}", u8::from(flag)))
            .collect();
        assert_eq!(runs.join(","), wanted, "{best}");
    }

    // A part of one kind keeps the blocks of 0 bases at its ends.
    let text = "chain 90 r 50 + 0 30 q 60 + 0 30 1\n0\t2\t2\n26\t2\t2\n0\n\n";
    let chain = write("zeros.chain", text);
    let subset = ["subset", &net, &chain, "--net-info", info];
    let split = ["--split-on-rbest", "--rbest-chains", &chain];
    assert_eq!(output(&[&subset[..], &split].concat()), text);
    assert_eq!(flags(), [true]);

    // Reciprocal best chains of something else.
    let (net, chain) = (fixture("noted.net"), fixture("in.chain"));
    let best = fixture("crowded/rbest.ref.chain");
    let run = |more: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_netools"))
            .args(["subset", &net, &chain])
            .args(more)
            .output()
            .unwrap();
        let error = String::from_utf8(output.stderr).unwrap();
        (output.status.success(), error)
    };
    for (best, missing) in [(&best, "1587 of the 1587"), (&chain, "3022 of the 8040")] {
        let (ok, warning) = run(&["--net-info", info, "--rbest-chains", best]);
        assert!(ok && warning.contains(missing), "{warning}");
    }
    for wrong in [
        &["--rbest-chains", &best][..],
        &["--net-info", info, "--rbest-net", &net, "--split-on-rbest"],
        &[
            "--net-info",
            info,
            "--rbest-net",
            &net,
            "--rbest-chains",
            &best,
        ],
    ] {
        assert!(!run(wrong).0, "{wrong:?}");
    }
}

/// Where `--split-on-rbest` cuts in a gap of the reference, the part before the cut
/// keeps the gap, so that no base between them is lost.
#[test]
fn a_cut_in_a_gap_of_the_reference_keeps_the_gap() {
    let folder = Folder::new();
    let write = |name: &str, text: &str| {
        let path = folder.0.join(name);
        std::fs::write(&path, text).unwrap();
        path.to_str().unwrap().to_owned()
    };
    // The best chain has the first block. What its part and that of the others are.
    for (blocks, first, second) in [
        (
            "40\t10\t0\n50",
            "10 60 10 50\n40\t10\t0\n0",
            "60 110 50 100\n50",
        ),
        (
            "26\t2\t2\n72",
            "10 38 10 38\n26\t2\t2\n0",
            "38 110 38 110\n72",
        ),
        // A gap of the query alone has no base of the reference.
        ("40\t0\t10\n50", "10 50 10 50\n40", "50 100 60 110\n50"),
        // Blocks of 0 bases in the gap divide it.
        (
            "40\t5\t0\n0\t5\t3\n50",
            "10 60 10 53\n40\t5\t0\n0\t5\t3\n0",
            "60 110 53 103\n50",
        ),
        (
            "40\t0\t3\n0\t5\t0\n50",
            "10 55 10 53\n40\t0\t3\n0\t5\t0\n0",
            "55 105 53 103\n50",
        ),
        (
            "40\t5\t0\n0\t0\t3\n50",
            "10 55 10 50\n40\t5\t0\n0",
            "55 105 53 103\n50",
        ),
    ] {
        for strand in ["+", "-"] {
            let part = |of: &str, score: u32| {
                let (range, blocks) = of.split_once('\n').unwrap();
                let at: Vec<&str> = range.split(' ').collect();
                let (r, q) = (at[..2].join(" "), at[2..].join(" "));
                format!("chain {score} r 200 + {r} q 200 {strand} {q} 7\n{blocks}\n\n")
            };
            let end = |of: &str, n: usize| -> u32 {
                let range = of.split('\n').next().unwrap();
                range.split(' ').nth(n).unwrap().parse().unwrap()
            };
            let (r_end, q_end) = (end(second, 1), end(second, 3));
            let all = part(&format!("10 {r_end} 10 {q_end}\n{blocks}"), 1000);
            let size: u32 = blocks.split('\t').next().unwrap().parse().unwrap();
            let best = part(&format!("10 {0} 10 {0}\n{size}", 10 + size), 1000);
            let (all, best) = (write("all.chain", &all), write("best.chain", &best));
            let r_size = r_end - 10;
            let net = write(
                "in.net",
                &format!("net r 200\n fill 10 {r_size} q {strand} 10 90 id 7 score 1000 ali 90\n"),
            );
            let (info, gaps) = (folder.0.join("info.tsv"), folder.0.join("gaps.tsv"));
            let chains = output(&[
                "subset",
                &net,
                &all,
                "--split-on-insert",
                "--rbest-chains",
                &best,
                "--split-on-rbest",
                "--net-info",
                info.to_str().unwrap(),
                "--gap-out",
                gaps.to_str().unwrap(),
            ]);
            // The score is for the blocks, as it is without the gap.
            let score = |size: u32| (1000.0 * f64::from(size) / f64::from(r_size)).round() as u32;
            let inside = blocks.split('\n').next_back().unwrap().parse().unwrap();
            assert_eq!(
                chains,
                part(first, score(size)) + &part(second, score(inside)),
                "{blocks:?}"
            );
            let info = std::fs::read_to_string(info).unwrap();
            assert!(
                info.ends_with("\n0\t7\t1\t.\t1\t1000\n1\t7\t1\t.\t0\t1000\n"),
                "{info}"
            );
            let lines = chains.lines().filter_map(|line| line.split_once('\t'));
            let written: String = lines.map(|(_, gap)| format!("{gap}\n")).collect();
            assert_eq!(std::fs::read_to_string(gaps).unwrap(), written);
        }
    }
}

/// What a chain says of each base of the reference that it spans: the base of the
/// query that is aligned with it, or how many the query has in this gap.
fn states(chain: &PlacedChain) -> Vec<(u32, Result<u32, u32>)> {
    let mut all = Vec::new();
    let next = chain.blocks.iter().skip(1).map(Some).chain([None]);
    for (block, next) in chain.blocks.iter().zip(next) {
        all.extend((0..block.size).map(|n| (block.reference + n, Ok(block.query + n))));
        if let Some(next) = next {
            let bases = next.query - (block.query + block.size);
            let gap = block.reference + block.size..next.reference;
            all.extend(gap.map(|at| (at, Err(bases))));
        }
    }
    all
}

/// The parts that [`ChainSet::runs`] cuts say of each base what the part says that
/// they are made from: random chains with blocks of 0 bases and gaps of all kinds.
#[test]
fn runs_say_of_each_base_what_the_whole_says() {
    let mut state = 1_u64;
    let mut random = move |below: u32| {
        // The numbers of Knuth's MMIX.
        state = state.wrapping_mul(6_364_136_223_846_793_005);
        state = state.wrapping_add(1_442_695_040_888_963_407);
        ((state >> 33) % u64::from(below)) as u32
    };
    let side = |name: &[u8], strand, range| Side {
        name: name.into(),
        size: 1000,
        strand,
        range,
    };
    // How many cuts are in a gap of the reference, and how many are not.
    let (mut in_gap, mut others) = (0, 0);
    for set in 0..3000 {
        let strand = [Strand::Forward, Strand::Reverse][random(2) as usize];
        let (mut r, mut q) = (random(9), random(9));
        let mut blocks = Vec::new();
        for _ in 0..1 + random(12) {
            let size = [0, 1, 2, 5, 9][random(5) as usize];
            blocks.push(PlacedBlock {
                reference: r,
                query: q,
                size,
            });
            let gap = [
                (0, 1 + random(4)),
                (1 + random(4), 0),
                (1 + random(4), 1 + random(4)),
            ];
            let (dr, dq) = gap[random(3) as usize];
            (r, q) = (r + size + dr, q + size + dq);
        }
        let ends = |blocks: &[PlacedBlock]| {
            let (first, last) = (blocks[0], blocks[blocks.len() - 1]);
            let end = (last.reference + last.size, last.query + last.size);
            (first.reference..end.0, first.query..end.1)
        };
        let chain = |blocks: Vec<PlacedBlock>| {
            let (reference, query) = ends(&blocks);
            PlacedChain {
                id: 7,
                score: 12345,
                reference: side(b"r", Strand::Forward, reference),
                query: side(b"q", strand, query),
                blocks,
            }
        };
        // The best chain has some stretches of these blocks, or others next to them.
        let mut best = Vec::new();
        for block in &blocks {
            let (mut at, end) = (0, block.size);
            while at < end {
                let size = 1 + random(end - at);
                let shift = u32::from(size > 1 && random(8) == 0);
                if random(3) > 0 {
                    best.push(PlacedBlock {
                        reference: block.reference + at,
                        query: block.query + at + shift,
                        size: size - shift,
                    });
                }
                at += size;
            }
        }
        let all = chain(blocks);
        let range = all.reference.range.clone();
        if best.is_empty() || range.is_empty() {
            continue;
        }
        let best = ChainSet::new(vec![chain(best)]).unwrap();
        let start = (range.start + random(12)).saturating_sub(6);
        let piece = Piece {
            chain_id: 7,
            stretch: start..start + 1 + random(range.len() as u32 + 6),
            run: None,
            net_level: 1,
            syn_class: None,
            fill_score: 1,
        };
        let chains = ChainSet::new(vec![all]).unwrap();
        let Ok(whole) = chains.cut(&piece, b"r") else {
            continue;
        };
        let runs = chains.runs(&piece, b"r", &best).unwrap();
        let parts: Vec<PlacedChain> = runs
            .iter()
            .map(|run| chains.cut(&run.piece, b"r").unwrap())
            .collect();
        if let [part] = parts.as_slice() {
            assert_eq!(*part, whole);
            // Nothing is between these places.
            let (start, end) = (whole.reference.range.start, whole.reference.range.end);
            for (start, end) in [(start, start), (end, start)] {
                let run = Some(Range { start, end });
                let piece = Piece {
                    run,
                    ..piece.clone()
                };
                assert!(chains.cut(&piece, b"r").is_err());
            }
        }
        let of_parts: Vec<_> = parts.iter().flat_map(states).collect();
        assert_eq!(of_parts, states(&whole), "set {set}: {parts:?}");

        let wanted: HashSet<_> = best.chains().iter().flat_map(states).collect();
        let is_base = |state: &(u32, Result<u32, u32>)| state.1.is_ok();
        for (run, part) in runs.iter().zip(&parts) {
            let ranges = (part.reference.range.clone(), part.query.range.clone());
            assert_eq!(ranges, ends(&part.blocks));
            let bases: Vec<_> = states(part).into_iter().filter(is_base).collect();
            assert_eq!(bases.len() as u64, run.bases);
            assert!(bases.iter().all(|pair| wanted.contains(pair) == run.held));
            assert!(!run.held || run.bases > 0);
        }
        for two in parts.windows(2) {
            assert!(two[0].query.range.end <= two[1].query.range.start);
            let blocks = &two[0].blocks;
            let last = blocks[blocks.len() - 1];
            let filled = blocks.iter().rfind(|block| block.size > 0).unwrap();
            let gap = two[1].reference.range.start - (filled.reference + filled.size);
            // Without a base of the reference in the gap the part ends with a base.
            assert_eq!(last.size == 0, gap > 0);
            *(if gap > 0 { &mut in_gap } else { &mut others }) += 1;
        }
    }
    assert!(in_gap > 1000 && others > 1000, "{in_gap} {others}");
}

/// A fill that ends where the next block of its chain begins, with a gap of the
/// query alone between: the answers are those of the UCSC programs too.
#[test]
fn a_fill_ends_where_the_next_block_begins() {
    let folder = Folder::new();
    let write = |name: &str, text: &str| {
        let path = folder.0.join(name);
        std::fs::write(&path, text).unwrap();
        path.to_str().unwrap().to_owned()
    };
    let chain = write(
        "in.chain",
        "chain 5000 r 60 + 0 60 q 62 + 0 62 1\n20\t0\t5\n20\t3\t0\n17\n\n",
    );
    let net = write(
        "in.net",
        "net r 60\n fill 0 20 q + 0 20 id 1 score 900 ali 20\n \
         fill 20 23 q + 25 20 id 1 score 700 ali 20\n fill 43 7 q + 45 7 id 1 score 700 ali 7\n",
    );
    let r = write(
        "r.fa",
        ">r\nCCGTAATGCCTTTCCCTAACAGAGTTTTTCGAACTCGTGTTGTCGAGCGACGGAATTAGA\n",
    );
    let q = write(
        "q.fa",
        ">q\nCCGTAATGCCTTTCCCTAACGATTAAGAGTTTTTCGAACTCGTGTCGAGCGACGGAATTAGA\n",
    );
    assert_eq!(
        output(&["subset", &net, &chain]),
        "chain 1667 r 60 + 0 20 q 62 + 0 20 1\n20\n\n\
         chain 1667 r 60 + 20 40 q 62 + 25 45 1\n20\n\n\
         chain 583 r 60 + 43 50 q 62 + 45 52 1\n7\n\n"
    );
    assert_eq!(
        output(&["convert", &net, &chain, "-r", &r, "-q", &q, "--to", "axt"]),
        "0 r 1 20 q 1 20 + 1910\nCCGTAATGCCTTTCCCTAAC\nCCGTAATGCCTTTCCCTAAC\n\n\
         1 r 21 40 q 26 45 + 1892\nAGAGTTTTTCGAACTCGTGT\nAGAGTTTTTCGAACTCGTGT\n\n\
         2 r 44 50 q 46 52 + 682\nCGAGCGA\nCGAGCGA\n\n"
    );
}

/// Alignments that begin at the same base come out in the reverse of their order,
/// as from `axtSort`. A usual NET has none: this one is two in one file.
#[test]
fn alignments_with_the_same_start() {
    let folder = Folder::new();
    let write = |name: &str, text: &str| {
        let path = folder.0.join(name);
        std::fs::write(&path, text).unwrap();
        path.to_str().unwrap().to_owned()
    };
    let chain = write(
        "in.chain",
        "chain 5000 r 20 + 0 20 q 30 + 0 20 1\n20\n\nchain 900 r 20 + 0 15 q 30 - 3 18 2\n15\n\n\
         chain 800 r 20 + 0 12 q 30 + 18 30 3\n12\n\n",
    );
    let net = write(
        "in.net",
        "net r 20\n fill 0 20 q + 0 20 id 1\n fill 0 15 q - 12 15 id 2\n\
         net r 20\n fill 0 12 q + 18 12 id 3\n",
    );
    let r = write("r.fa", ">r\nCCGTAATGCCTTTCCCTAAC\n");
    let q = write("q.fa", ">q\nCCGTAATGCCTTTCCCTAACGATTAAGAGT\n");
    let args = [
        "convert", &net, &chain, "-r", &r, "-q", &q, "--to", "axt", "--sort",
    ];
    let axt = output(&args);
    let heads: Vec<&str> = axt.lines().step_by(4).collect();
    assert_eq!(heads.len(), 3);
    assert!(heads[0].starts_with("0 r 1 12 q 19 30 + "), "{axt}");
    assert!(heads[1].starts_with("1 r 1 15 q 4 18 - "), "{axt}");
    assert!(heads[2].starts_with("2 r 1 20 q 1 20 + "), "{axt}");
}

#[test]
fn comments_come_first() {
    let folder = Folder::new();
    let input = folder.0.join("in.net");
    std::fs::write(
        &input,
        "##a=1\nnet r 90\n fill 1 9 q + 5 9 id 1 score 2.5 ali 9 mine 4\n#b\nnet s 9\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_netools"))
        .args(["syntenic", input.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "##a=1\n#b\nnet r 90\n fill 1 9 q + 5 9 id 1 score 2 ali 9 qDup 0 type top\nnet s 9\n"
    );
}

/// An empty NET is no error, and a wrong one is.
#[test]
fn nothing_in_nothing_out() {
    let folder = Folder::new();
    let write = |name: &str, text: &str| {
        let path = folder.0.join(name);
        std::fs::write(&path, text).unwrap();
        path.to_str().unwrap().to_owned()
    };
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_netools"))
            .args(args)
            .output()
            .unwrap();
        let text = |bytes: &[u8]| String::from_utf8(bytes.to_vec()).unwrap();
        (
            output.status.success(),
            text(&output.stdout),
            text(&output.stderr),
        )
    };
    let chain = "#c\nchain 90 r 90 + 0 9 q 50 - 5 14 1\n9\n\n";
    let chain = write("in.chain", chain);
    let (r, q) = (
        write("r.fa", &format!(">r\n{}\n", "ACG".repeat(30))),
        write("q.fa", &format!(">q\n{}\n", "ACGTa".repeat(10))),
    );
    let subset = |net: &str| run(&["subset", &write("in.net", net), &chain]);
    let convert = |net: &str, to: &str| {
        let net = write("in.net", net);
        run(&["convert", &net, &chain, "-r", &r, "-q", &q, "--to", to])
    };

    let empty = write("empty.net", "");
    assert_eq!(run(&["syntenic", &empty]), (true, "".into(), "".into()));
    assert_eq!(subset(""), (true, "#c\n".into(), "".into()));
    assert_eq!(convert("", "axt"), (true, "".into(), "".into()));
    let (_, maf, _) = convert("net r 90\n", "maf");
    assert_eq!(maf, "##maf version=1 scoring=blastz\n");
    // Without a section `netToAxt` passes on the comments too.
    let note = "# a note\n";
    assert_eq!(convert(note, "axt"), (true, note.into(), "".into()));
    let (_, noted, _) = convert(note, "maf");
    assert_eq!(noted, maf + note);

    for (net, problem) in [
        ("net r 90\n fill 0 9 q - 36 9 id 2\n", "uses chain 2"),
        (
            "net r 90\n fill 9 9 q - 36 9 id 1\n",
            "no block in its fill r:9-18",
        ),
        (
            "net s 90\n fill 0 9 q - 36 9 id 1\n",
            "no block in its fill s:0-9",
        ),
        ("fill 0 9 q - 36 9 id 1\n", "line 1"),
    ] {
        for (ok, _, message) in [subset(net), convert(net, "paf")] {
            assert!(!ok, "{net}");
            assert!(message.contains(problem), "{message}");
        }
    }
    let output = run(&[
        "subset",
        "--skip-missing",
        &write("in.net", "net r 90\n fill 0 9 q - 36 9 id 2\n"),
        &chain,
    ]);
    assert_eq!(output, (true, "#c\n".into(), "".into()));

    // A genome that is not the one of the chains.
    let wrong = write("wrong.fa", ">r\nACGTACGTACGT\n");
    let net = write("in.net", "net r 90\n fill 0 9 q - 36 9 id 1\n");
    let (ok, _, message) = run(&[
        "convert", &net, &chain, "-r", &wrong, "-q", &q, "--to", "axt",
    ]);
    assert!(!ok && message.contains("size mismatch"), "{message}");
}
