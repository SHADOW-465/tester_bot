//! Tests for the double-click launcher (docs/specs/windows-installer.md, criterion 3.3).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, missing_docs)]

use std::process::Command;

#[test]
fn exits_2_when_qa_is_missing_beside_it() {
    // cargo builds qa next to qa-app, so run a copy in an empty folder
    let dir = std::env::temp_dir().join(format!("qa-launcher-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let launcher = dir.join(format!("qa-app{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(env!("CARGO_BIN_EXE_qa-app"), &launcher).unwrap();

    let status = Command::new(&launcher)
        .env("QA_APP_NO_DIALOG", "1")
        .status()
        .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(status.code(), Some(2));
}
