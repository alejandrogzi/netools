// Copyright (c) 2026 Alejandro Gonzales-Irribarren <alejandrxgzi@gmail.com>
// Distributed under the terms of the GNU General Public License v3.0.

//! Output against the answers of the UCSC programs in `tests/fixtures/ucsc`,
//! byte for byte.
#![cfg(feature = "cli")]

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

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
}

/// Compares a file that a command wrote besides its standard output.
#[track_caller]
fn same_file(args: &[&str], option: &str, answer: &str) {
    let folder = Folder::new();
    let path = folder.0.join(answer);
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
    let (net, chain) = (fixture("syntenic.net"), fixture("in.chain"));
    let subset = ["subset", &net, &chain];
    let with = |more: &[&'static str]| [&subset, more].concat();
    same(&subset, "subset.chain");
    same(&with(&["--split-on-insert"]), "subset.split.chain");
    same(&with(&["--whole-chains"]), "subset.whole.chain");
    same(&with(&["--type", "nonSyn"]), "subset.nonSyn.chain");
    same_file(&subset, "--gap-out", "subset.gaps");
}

#[test]
fn rbest_is_do_recip_best() {
    let (over, r, q) = (
        fixture("over.chain"),
        fixture("r.sizes"),
        fixture("q.sizes"),
    );
    let rbest = ["rbest", &over, "--reference-sizes", &r, "--query-sizes", &q];
    let (all, net) = (fixture("in.chain"), fixture("syntenic.net"));
    let from_net = [&["rbest", &all, "--net", &net], &rbest[2..]].concat();
    for args in [rbest.as_slice(), &from_net] {
        same_file(args, "--query-net", "rbest.qry.net");
        same_file(args, "--query-chain", "rbest.qry.chain");
        same_file(args, "--reference-chain", "rbest.ref.chain");
        same_file(args, "--reference-net", "rbest.ref.net");
    }
}

#[test]
fn convert_is_net_to_axt_axt_sort_and_axt_to_maf() {
    let (net, chain) = (fixture("syntenic.net"), fixture("in.chain"));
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
