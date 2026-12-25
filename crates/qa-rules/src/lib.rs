//! Code decides how strict a run is and whether it failed. The AI never does.
//!
//! - [`profile`]: app types, risk factors, score and tier from the doc and the crawl
//! - [`pack`]: the YAML rule packs in `rules/`, their hashes, and which rules apply
//! - [`verdict`]: each check's outcome turned into a verdict with a tier-aware severity

pub mod pack;
pub mod profile;
pub mod verdict;

pub use pack::{PACKS, Rule, RuleSet, RulesError};
pub use profile::{Observed, Signal, TierPolicy, profile};
pub use verdict::{Finding, Impact, Outcome, decide, impact, known_ids};
