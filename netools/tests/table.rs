// Copyright (c) 2026 Alejandro Gonzales-Irribarren <alejandrxgzi@gmail.com>
// Distributed under the terms of the GNU General Public License v3.0.

//! `--table` against the way over text files: the chains and the `--net-info` that
//! `netools subset` writes, read again and put into a table by chaintools.
#![cfg(all(feature = "cli", feature = "table"))]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

use chaintools::table::{Layer, Part, Table, Writer, read_net_info};
use chaintools::{StreamItem, StreamingReader};

fn fixture(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/ucsc")
        .join(name);
    path.to_str().unwrap().to_owned()
}

/// A folder that goes away with the test.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("netools-table-{}-{n}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn path(&self, name: &str) -> String {
        self.0.join(name).to_str().unwrap().to_owned()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn netools(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_netools"))
        .args(["--log-level", "error"])
        .args(args)
        .env("RUST_MIN_STACK", "200000")
        .output()
        .unwrap()
}

#[track_caller]
fn run(args: &[&str]) -> Vec<u8> {
    let output = netools(args);
    assert!(output.status.success(), "{args:?}: {output:?}");
    output.stdout
}

/// Puts chains and their net information into a table, all in one part.
fn two_step(chains: &[u8], info: &str, path: &str) -> Vec<u8> {
    let info = read_net_info(&std::fs::read(info).unwrap()).unwrap();
    let (mut part, mut infos) = (Part::default(), info.chains.into_iter());
    let mut reader = StreamingReader::new(chains);
    while let Some(item) = reader.next_item().unwrap() {
        match item {
            StreamItem::MetaLine(line) => part.comment(&line),
            StreamItem::Header(header) => {
                let blocks = reader.read_blocks(header.offset).unwrap();
                part.chain(&header, &blocks).unwrap();
                let (id, info) = infos.next().unwrap();
                assert_eq!(id, header.id);
                part.net(info);
            }
        }
    }
    assert!(infos.next().is_none());
    let mut writer = Writer::new(Layer::Net);
    writer.net_comments(info.comments);
    writer.add(part);
    writer.finish(Path::new(path)).unwrap();
    std::fs::read(path).unwrap()
}

#[test]
fn table_of_subset_is_the_one_of_its_text() {
    let folder = Folder::new();
    let [info, text, direct] =
        ["info.tsv", "text.parquet", "direct.parquet"].map(|n| folder.path(n));
    for (set, net) in [
        ("", "noted.net"),
        ("crowded/", "syntenic.net"),
        ("zeros/", "syntenic.net"),
    ] {
        let file = |name: &str| fixture(&format!("{set}{name}"));
        let (net, chain, best) = (file(net), file("in.chain"), file("rbest.ref.chain"));
        let cases: [&[&str]; 4] = [
            &[],
            &["--rbest-chains", &best],
            &["--rbest-chains", &best, "--split-on-rbest"],
            &["--type", "nonSyn"],
        ];
        for case in cases {
            let subset = [&["subset", &net, &chain, "--split-on-insert"], case].concat();
            let chains = run(&[&subset, &["--net-info", &info][..]].concat());
            let expected = two_step(&chains, &info, &text);
            for threads in ["1", "3"] {
                let more = ["--table", &direct, "--threads", threads];
                assert!(run(&[&subset, &more[..]].concat()).is_empty());
                assert!(
                    std::fs::read(&direct).unwrap() == expected,
                    "{set} {case:?}"
                );
            }
            // The chains as text at the same time.
            let more = ["--table", &direct, "-o", "-"];
            assert!(run(&[&subset, &more[..]].concat()) == chains);
            assert!(
                std::fs::read(&direct).unwrap() == expected,
                "{set} {case:?}"
            );
        }
    }
}

#[test]
fn a_table_has_all_of_many_chains() {
    // More than the threads take at a time, more than once.
    let n = 1000;
    let (mut net, mut chains) = ("net r 90000\n".to_owned(), String::new());
    for i in 0..n {
        let (id, start) = (n - i, 10 + 70 * i);
        let (end, size) = (start + 50, 90_000);
        // Not every NET has the types of `netSyntenic`.
        let kind = [" type top", "", " type syn"][i % 3];
        net += &format!(" fill {start} 50 q + {start} 50 id {id} score {i} ali 45{kind}\n");
        let sides = format!("r {size} + {start} {end} q {size} + {start} {end}");
        chains += &format!("chain {i} {sides} {id}\n20 5 5\n25\n\n");
    }
    let folder = Folder::new();
    let paths = [
        "a.net",
        "a.chain",
        "info.tsv",
        "text.parquet",
        "direct.parquet",
    ];
    let [net_path, chain, info, text, direct] = paths.map(|name| folder.path(name));
    std::fs::write(&net_path, net).unwrap();
    std::fs::write(&chain, chains).unwrap();
    let subset = ["subset", &net_path, &chain, "--split-on-insert"];
    let out = run(&[&subset[..], &["--net-info", &info]].concat());
    let expected = two_step(&out, &info, &text);
    run(&[&subset[..], &["--table", &direct]].concat());
    assert!(std::fs::read(&direct).unwrap() == expected);
    let table = Table::open(Path::new(&direct)).unwrap();
    assert_eq!(table.chains().unwrap().len(), n);
}

#[test]
fn table_of_rbest_is_the_one_of_its_text() {
    let folder = Folder::new();
    for set in ["", "crowded/", "zeros/"] {
        let file = |name: &str| fixture(&format!("{set}{name}"));
        let [over, r, q] = ["over.chain", "r.sizes", "q.sizes"].map(file);
        let [net, chain, info, text] =
            ["r.net", "r.chain", "info.tsv", "text.parquet"].map(|name| folder.path(name));
        let rbest = ["rbest", &over, "--reference-sizes", &r, "--query-sizes", &q];
        run(&[
            &rbest[..],
            &["--reference-net", &net, "--reference-chain", &chain],
        ]
        .concat());
        let subset = ["subset", &net, &chain, "--split-on-insert"];
        let more = ["--rbest-chains", &chain, "--net-info", &info];
        let chains = run(&[&subset[..], &more].concat());
        let expected = two_step(&chains, &info, &text);

        let store = folder.path("store");
        run(&[&rbest[..], &["--table", &store, "--species", "qry"]].concat());
        let path = folder.0.join("store/sp=qry/net_chains.parquet");
        assert!(std::fs::read(&path).unwrap() == expected, "{set}");
        let table = Table::open(&path).unwrap().chains().unwrap();
        assert!(table.len() > 10);
        assert!((0..table.len()).all(|n| table.net(n).unwrap().is_rbest == Some(true)));
    }
}

#[test]
fn what_table_refuses() {
    let folder = Folder::new();
    let [parquet, other] = ["x.parquet", "x.tsv"].map(|name| folder.path(name));
    let (net, chain) = (fixture("noted.net"), fixture("in.chain"));
    let subset = ["subset", &net, &chain];
    let split = "--split-on-insert";
    let cases: [(&[&str], &str); 6] = [
        // Parts of chains that share bases of the reference.
        (&["--table", &parquet], "not provided:\n  --split-on-insert"),
        (&[split, "--table", &other], ".parquet"),
        (&[split, "--table", &parquet, "--species", "a"], "folder"),
        (
            &[split, "--table", &other, "--species", "../a"],
            "species name",
        ),
        (&[split, "--species", "a"], "--table"),
        (&[split, "--table", &parquet, "-o", &parquet], "--output"),
    ];
    for (case, message) in cases {
        let output = netools(&[&subset, case].concat());
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(
            !output.status.success() && output.stdout.is_empty(),
            "{case:?}"
        );
        assert!(error.contains(message), "{case:?}: {error}");
    }
    assert!(std::fs::read_dir(&folder.0).unwrap().next().is_none());

    // A comment of the NET has to be text there, and is not changed.
    let text = [b"# caf\xe9\n", &std::fs::read(&net).unwrap()[..]].concat();
    let net = folder.path("latin.net");
    std::fs::write(&net, text).unwrap();
    let output = netools(&["subset", &net, &chain, split, "--table", &parquet]);
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(
        !output.status.success() && error.contains("UTF-8"),
        "{error}"
    );
    assert!(!Path::new(&parquet).exists());
}
