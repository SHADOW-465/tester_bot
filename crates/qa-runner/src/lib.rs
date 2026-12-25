//! Runs the browser work and the fixed checks. Code decides every result; the AI never does.
//!
//! - [`sidecar`]: the Node Playwright sidecar, driven with JSON lines over stdio
//! - [`cases`]: functional cases, then the saved login, then security cases
//! - [`crawl`]: the crawler and the signals `qa-rules` profiles the app from
//! - [`local`]: dependency (OSV) and secret (gitleaks) checks on the owner's project folder
//! - [`report`]: the `report.html` code writes when there is no AI, or the report agent fails twice
//! - [`checks`]: the fixed checks (`HDR-01..06`, `CK-01`, `EXP-01`, `TLS-01`, `MIX-01`, `LNK-01`, `CON-01`, `A11Y-01`)

pub mod cases;
pub mod checks;
pub mod crawl;
pub mod local;
pub mod report;
pub mod sidecar;

pub use cases::{Env, process_env, run_case, run_cases};
pub use checks::fixed_checks;
pub use crawl::{CrawlLimits, CrawlResult, PageInfo, crawl};
pub use report::fallback_report;
pub use sidecar::{RunnerError, Sidecar, SidecarOptions};
