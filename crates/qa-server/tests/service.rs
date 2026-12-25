//! The real run service behind the web API: start, status, report, cancel, and the limits.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, missing_docs)]

mod common;

use std::time::Duration;

use qa_server::pipeline::RunOptions;
use qa_server::runs::{RunService, StartError, StartRun};
use qa_server::service::LiveRuns;

use common::{doc, env, temp_dir};

fn service(name: &str, slots: usize) -> LiveRuns {
    let mut template = RunOptions::new(String::new());
    template.env = env();
    template.no_ai = true;
    LiveRuns::new(template, temp_dir(name), slots)
}

fn request(doc: String) -> StartRun {
    StartRun {
        doc,
        url: None,
        no_ai: true,
        code: None,
    }
}

#[tokio::test]
async fn c5_a_run_is_started_watched_and_reported() {
    let runs = service("live", 2);
    // A live address with no code: rejected at once, with no request sent.
    let id = runs
        .start(request(doc("http://example.invalid/", "read")))
        .unwrap();
    assert!(qa_server::store::is_run_id(&id));
    let mut status = runs.status(&id).unwrap();
    for _ in 0..60 {
        if status.state != "running" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
        status = runs.status(&id).unwrap();
    }
    assert_eq!(status.state, "rejected", "{status:?}");
    assert!(status.note.unwrap().contains("proof of ownership"));
    for _ in 0..40 {
        if runs.report(&id).is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert!(runs.report(&id).unwrap().starts_with("<!doctype html>"));
    assert!(runs.status(&id).unwrap().report_ready);
    assert!(!runs.cancel(&id), "a finished run can't be cancelled");
}

#[tokio::test]
async fn c5_4_too_many_runs_at_once_is_busy() {
    let runs = service("busy", 0);
    assert_eq!(
        runs.start(request(doc("http://example.invalid/", "read"))),
        Err(StartError::Busy)
    );
}

#[tokio::test]
async fn c5_1_a_bad_document_is_invalid_and_ids_cannot_be_paths() {
    let runs = service("invalid", 1);
    let error = runs
        .start(request("not a test document".to_owned()))
        .unwrap_err();
    assert!(
        matches!(&error, StartError::Invalid(m) if m.contains("line")),
        "{error:?}"
    );
    for bad in ["../x", "a/b", "", "nope"] {
        assert_eq!(runs.status(bad), None, "{bad:?}");
        assert_eq!(runs.report(bad), None);
        assert!(!runs.cancel(bad));
    }
}
