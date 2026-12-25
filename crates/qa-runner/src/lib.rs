//! Browser sidecar adapter, crawler and fixed checks. Stub: built in issue #9.
//!
//! - [`report`]: the `report.html` code writes when there is no AI, or the report agent fails twice

pub mod report;

pub use report::fallback_report;
