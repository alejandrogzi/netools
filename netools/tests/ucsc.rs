// Copyright (c) 2026 Alejandro Gonzales-Irribarren <alejandrxgzi@gmail.com>
// Distributed under the terms of the GNU General Public License v3.0.

//! Output against the answers of the UCSC programs in `tests/fixtures/ucsc`,
//! byte for byte.
#![cfg(feature = "cli")]

use std::path::PathBuf;
use std::process::Command;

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

#[test]
fn comments_come_first() {
    let folder = std::env::temp_dir().join(format!("netools-ucsc-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let input = folder.join("in.net");
    std::fs::write(
        &input,
        "##a=1\nnet r 90\n fill 1 9 q + 5 9 id 1 score 2.5 ali 9 mine 4\n#b\nnet s 9\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_netools"))
        .args(["syntenic", input.to_str().unwrap()])
        .output()
        .unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "##a=1\n#b\nnet r 90\n fill 1 9 q + 5 9 id 1 score 2 ali 9 qDup 0 type top\nnet s 9\n"
    );
}
