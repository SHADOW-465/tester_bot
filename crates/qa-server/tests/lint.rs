//! Tests for `qa lint-doc` (criterion 4.2 of docs/specs/qa-server.md).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, missing_docs)]

use std::path::{Path, PathBuf};

use qa_server::lint::lint_doc;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}

fn read_normalized(name: &str) -> String {
    qa_core::doc::normalize(&std::fs::read_to_string(fixture(name)).unwrap())
}

#[test]
fn c4_2_good_document_prints_ok_and_its_hash() {
    let expected = qa_core::doc::parse(read_normalized("good-doc.md").as_bytes())
        .unwrap()
        .hash;
    let out = lint_doc(&fixture("good-doc.md"));
    assert!(out.ok, "{}", out.text);
    assert!(out.text.starts_with("OK"), "{}", out.text);
    assert!(out.text.contains(&expected), "{}", out.text);
}

#[test]
fn c4_2_crlf_checkout_gives_the_same_hash() {
    let text = read_normalized("good-doc.md");
    let dir = std::env::temp_dir().join(format!("qa-lint-crlf-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("qa-doc.md");
    std::fs::write(&path, text.replace('\n', "\r\n")).unwrap();
    let crlf = lint_doc(&path);
    std::fs::remove_dir_all(&dir).unwrap();
    let lf = lint_doc(&fixture("good-doc.md"));
    assert!(crlf.ok, "{}", crlf.text);
    assert_eq!(crlf.text, lf.text);
}

#[test]
fn c4_2_bad_document_lists_every_problem_with_its_line_number() {
    let problems = qa_core::doc::parse(read_normalized("bad-doc.md").as_bytes())
        .unwrap_err()
        .0;
    assert!(
        problems.len() > 1,
        "the fixture should have several problems"
    );
    let out = lint_doc(&fixture("bad-doc.md"));
    assert!(!out.ok);
    for problem in &problems {
        let line = format!("line {}: {}", problem.line, problem.message);
        assert!(
            out.text.contains(&line),
            "missing `{line}` in:\n{}",
            out.text
        );
    }
    assert!(!out.text.contains("Document hash"), "{}", out.text);
}

#[test]
fn c4_2_unreadable_file_is_not_ok_and_says_why() {
    let path = fixture("no-such-file.md");
    let out = lint_doc(&path);
    assert!(!out.ok);
    assert!(out.text.contains("Cannot read"), "{}", out.text);
    assert!(out.text.contains("no-such-file.md"), "{}", out.text);
}
