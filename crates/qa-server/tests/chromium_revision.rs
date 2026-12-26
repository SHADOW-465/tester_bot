//! Tests for docs/specs/windows-installer.md, criterion 2.8: Chromium counts as installed only at
//! the revision the bundled Playwright runs.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, missing_docs)]

use std::path::PathBuf;

use qa_server::setup::{SetupOptions, has_wanted_chromium};

fn options(name: &str, wanted: Option<&str>, installed: &[&str]) -> (SetupOptions, PathBuf) {
    let root = std::env::temp_dir().join(format!("qa-revision-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let core = root.join("node_modules").join("playwright-core");
    std::fs::create_dir_all(&core).unwrap();
    if let Some(revision) = wanted {
        let json = format!(
            r#"{{"browsers":[{{"name":"chromium","revision":"1"}},{{"name":"chromium-headless-shell","revision":"{revision}"}}]}}"#
        );
        std::fs::write(core.join("browsers.json"), json).unwrap();
    }
    let mut options = SetupOptions::from_env();
    options.playwright_cli = core.join("cli.js");
    options.playwright_dir = root.join("ms-playwright");
    for folder in installed {
        std::fs::create_dir_all(options.playwright_dir.join(folder)).unwrap();
    }
    (options, root)
}

#[test]
fn an_older_revision_does_not_count() {
    let (options, root) = options("old", Some("1260"), &["chromium_headless_shell-1248"]);
    assert!(!has_wanted_chromium(&options));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn the_wanted_revision_counts() {
    let (options, root) = options("new", Some("1260"), &["chromium_headless_shell-1260"]);
    assert!(has_wanted_chromium(&options));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn without_browsers_json_any_chromium_counts() {
    let (options, root) = options("none", None, &["chromium-1234"]);
    assert!(has_wanted_chromium(&options));
    std::fs::remove_dir_all(root).unwrap();
}
