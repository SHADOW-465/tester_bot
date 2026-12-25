//! Verdicts: what each check's outcome means at this tier. Code decides; agents never do.

use std::collections::BTreeSet;

use qa_core::doc::Section;
use qa_core::types::{CaseId, Priority, Severity, Tier, Verdict, VerdictStatus};
use serde::{Deserialize, Serialize};

use crate::pack::{Rule, RuleSet, is_rule_id};

/// Content-Security-Policy.
const CSP: &str = "HDR-01";
/// Strict-Transport-Security.
const HSTS: &str = "HDR-02";

/// What the runner saw when it ran a case.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// Every assert held.
    Passed,
    /// An assert failed.
    Failed,
    /// The guard refused a step.
    Blocked,
    /// Not run, for example because of the mode.
    Skipped,
    /// Code can't decide; a person should look.
    NeedsReview,
}

/// One case's result from the runner, before the verdict engine judges it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    /// The case.
    pub case_id: CaseId,
    /// The rule it checks, if any.
    pub rule_id: Option<String>,
    /// The doc requirement it checks, if any, with its priority.
    pub requirement: Option<(String, Priority)>,
    /// What happened.
    pub outcome: Outcome,
    /// What was seen.
    pub evidence: String,
}

/// What a verdict means for the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Impact {
    /// Nothing to fix: passed, blocked, skipped or needs a look.
    None,
    /// Failed, but below the tier's threshold, so the run still passes.
    Warning,
    /// Failed at or above the threshold: the run fails.
    Fail,
    /// Failed, but the owner already listed it as a known bug.
    Known,
}

/// A rule's severity at this tier. Missing security headers (`HDR-*`) follow the tier table:
/// a warning at L1, a failure for CSP and HSTS at L2, and a failure for every header at L3.
#[must_use]
pub fn severity_at(rule: &Rule, tier: Tier) -> Severity {
    if !rule.id.starts_with("HDR-") {
        return rule.severity;
    }
    match tier {
        Tier::L2 if rule.id == CSP || rule.id == HSTS => rule.severity.max(Severity::High),
        // A warning: below every tier's threshold.
        Tier::L1 | Tier::L2 => Severity::Low,
        Tier::L3 => rule.severity.max(Severity::Medium),
    }
}

/// A failed requirement's severity. It fails the run exactly when the tier requires the
/// requirement's priority to be covered: P0 at every tier, P1 from L2, P2 at L3.
#[must_use]
pub const fn requirement_severity(priority: Priority) -> Severity {
    match priority {
        Priority::P0 => Severity::Critical,
        Priority::P1 => Severity::High,
        Priority::P2 => Severity::Medium,
    }
}

/// Rule and requirement IDs that the doc's "Out of scope and known bugs" section (`S7`)
/// mentions. Pass `DocModel::sections`.
#[must_use]
pub fn known_ids(sections: &[Section]) -> BTreeSet<String> {
    sections
        .iter()
        .filter(|section| section.id == "S7")
        .flat_map(|section| {
            section
                .text
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
                .filter(|token| is_rule_id(token))
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The verdict for one finding. An unknown rule ID gets no severity, which counts as a failure.
#[must_use]
pub fn decide(finding: &Finding, rules: &RuleSet, tier: Tier, known: &BTreeSet<String>) -> Verdict {
    let id = finding
        .rule_id
        .clone()
        .or_else(|| finding.requirement.as_ref().map(|(id, _)| id.clone()));
    let (status, severity) = match finding.outcome {
        Outcome::Passed => (VerdictStatus::Pass, None),
        Outcome::Blocked => (VerdictStatus::Blocked, None),
        Outcome::Skipped => (VerdictStatus::Skipped, None),
        Outcome::NeedsReview => (VerdictStatus::NeedsReview, None),
        Outcome::Failed => {
            let severity = match (&finding.rule_id, &finding.requirement) {
                (Some(rule_id), _) => rules.get(rule_id).map(|rule| severity_at(rule, tier)),
                (None, Some((_, priority))) => Some(requirement_severity(*priority)),
                (None, None) => None,
            };
            let is_known = id.as_ref().is_some_and(|id| known.contains(id));
            let status = if is_known {
                VerdictStatus::Known
            } else {
                VerdictStatus::Fail
            };
            (status, severity)
        }
    };
    Verdict {
        case_id: finding.case_id.clone(),
        status,
        rule_id: id,
        severity,
        evidence: finding.evidence.clone(),
    }
}

/// What a verdict means for the run at this tier. Matches `qa_core::verify::overall_status`:
/// a failure without a severity counts as over the threshold.
#[must_use]
pub fn impact(verdict: &Verdict, tier: Tier) -> Impact {
    match verdict.status {
        VerdictStatus::Known => Impact::Known,
        VerdictStatus::Fail => {
            if verdict.severity.is_none_or(|s| s >= tier.fail_threshold()) {
                Impact::Fail
            } else {
                Impact::Warning
            }
        }
        VerdictStatus::Pass
        | VerdictStatus::Blocked
        | VerdictStatus::Skipped
        | VerdictStatus::NeedsReview => Impact::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> RuleSet {
        RuleSet::bundled().unwrap()
    }

    fn finding(rule: Option<&str>, req: Option<(&str, Priority)>, outcome: Outcome) -> Finding {
        Finding {
            case_id: CaseId::try_from("ST-01".to_owned()).unwrap(),
            rule_id: rule.map(str::to_owned),
            requirement: req.map(|(id, p)| (id.to_owned(), p)),
            outcome,
            evidence: "seen".to_owned(),
        }
    }

    fn judge(rule: &str, tier: Tier) -> Impact {
        let verdict = decide(
            &finding(Some(rule), None, Outcome::Failed),
            &rules(),
            tier,
            &BTreeSet::new(),
        );
        impact(&verdict, tier)
    }

    #[test]
    fn c3_1_missing_csp_warns_at_l1_and_fails_at_l3() {
        assert_eq!(judge("HDR-01", Tier::L1), Impact::Warning);
        assert_eq!(judge("HDR-01", Tier::L3), Impact::Fail);
    }

    #[test]
    fn c3_1_header_table() {
        for (rule, l1, l2, l3) in [
            ("HDR-01", Impact::Warning, Impact::Fail, Impact::Fail),
            ("HDR-02", Impact::Warning, Impact::Fail, Impact::Fail),
            ("HDR-03", Impact::Warning, Impact::Warning, Impact::Fail),
            ("HDR-04", Impact::Warning, Impact::Warning, Impact::Fail),
            ("HDR-05", Impact::Warning, Impact::Warning, Impact::Fail),
            ("HDR-06", Impact::Warning, Impact::Warning, Impact::Fail),
        ] {
            assert_eq!(
                [
                    judge(rule, Tier::L1),
                    judge(rule, Tier::L2),
                    judge(rule, Tier::L3)
                ],
                [l1, l2, l3],
                "{rule}"
            );
        }
    }

    #[test]
    fn c3_2_other_rules_use_their_own_severity() {
        assert_eq!(
            judge("EXP-01", Tier::L1),
            Impact::Fail,
            "critical fails everywhere"
        );
        assert_eq!(
            judge("CK-01", Tier::L1),
            Impact::Warning,
            "high is below L1's critical"
        );
        assert_eq!(judge("CK-01", Tier::L2), Impact::Fail);
        assert_eq!(judge("MIX-01", Tier::L2), Impact::Warning);
        assert_eq!(judge("MIX-01", Tier::L3), Impact::Fail);
        assert_eq!(
            judge("LNK-01", Tier::L3),
            Impact::Warning,
            "low never fails a run"
        );
        let unknown = decide(
            &finding(Some("NOPE-01"), None, Outcome::Failed),
            &rules(),
            Tier::L1,
            &BTreeSet::new(),
        );
        assert_eq!(unknown.severity, None);
        assert_eq!(impact(&unknown, Tier::L1), Impact::Fail);
    }

    #[test]
    fn c3_3_requirement_priority_matches_tier_coverage() {
        for (priority, l1, l2, l3) in [
            (Priority::P0, Impact::Fail, Impact::Fail, Impact::Fail),
            (Priority::P1, Impact::Warning, Impact::Fail, Impact::Fail),
            (Priority::P2, Impact::Warning, Impact::Warning, Impact::Fail),
        ] {
            let got = [Tier::L1, Tier::L2, Tier::L3].map(|tier| {
                let f = finding(None, Some(("FR-01", priority)), Outcome::Failed);
                impact(&decide(&f, &rules(), tier, &BTreeSet::new()), tier)
            });
            assert_eq!(got, [l1, l2, l3], "{priority:?}");
            for tier in [Tier::L1, Tier::L2, Tier::L3] {
                assert_eq!(tier.requires(priority), got[tier as usize] == Impact::Fail);
            }
        }
    }

    #[test]
    fn c3_4_known_bugs() {
        let section = |id: &str, text: &str| Section {
            id: id.to_owned(),
            title: String::new(),
            text: text.to_owned(),
        };
        let sections = [
            section(
                "S3",
                "- FR-01 [P0] Given a user, when they log in, then it works\n",
            ),
            section(
                "S7",
                "- FR-02: deleting twice shows an error.\n- Missing X-Frame-Options (HDR-04), fixed next release\n",
            ),
        ];
        let known = known_ids(&sections);
        assert_eq!(
            known,
            BTreeSet::from(["FR-02".to_owned(), "HDR-04".to_owned()])
        );

        let verdict = decide(
            &finding(Some("HDR-04"), None, Outcome::Failed),
            &rules(),
            Tier::L3,
            &known,
        );
        assert_eq!(verdict.status, VerdictStatus::Known);
        assert_eq!(impact(&verdict, Tier::L3), Impact::Known);
        let req = decide(
            &finding(None, Some(("FR-02", Priority::P0)), Outcome::Failed),
            &rules(),
            Tier::L1,
            &known,
        );
        assert_eq!(req.status, VerdictStatus::Known);
        let passed = decide(
            &finding(Some("HDR-04"), None, Outcome::Passed),
            &rules(),
            Tier::L3,
            &known,
        );
        assert_eq!(
            passed.status,
            VerdictStatus::Pass,
            "only failures become known"
        );
        let other = decide(
            &finding(Some("HDR-01"), None, Outcome::Failed),
            &rules(),
            Tier::L3,
            &known,
        );
        assert_eq!(other.status, VerdictStatus::Fail);
    }

    #[test]
    fn c3_5_other_outcomes_keep_their_status() {
        for (outcome, status) in [
            (Outcome::Passed, VerdictStatus::Pass),
            (Outcome::Blocked, VerdictStatus::Blocked),
            (Outcome::Skipped, VerdictStatus::Skipped),
            (Outcome::NeedsReview, VerdictStatus::NeedsReview),
        ] {
            let verdict = decide(
                &finding(Some("EXP-01"), None, outcome),
                &rules(),
                Tier::L3,
                &BTreeSet::new(),
            );
            assert_eq!((verdict.status, verdict.severity), (status, None));
            assert_eq!(impact(&verdict, Tier::L3), Impact::None);
            assert_eq!(verdict.rule_id.as_deref(), Some("EXP-01"));
            assert_eq!(verdict.evidence, "seen");
        }
    }

    #[test]
    fn c3_6_impact_matches_overall_status() {
        use qa_core::types::{OverallStatus, Profile, RunRecord, RunState};
        use qa_core::verify::overall_status;
        for tier in [Tier::L1, Tier::L2, Tier::L3] {
            for rule in ["HDR-01", "HDR-03", "CK-01", "MIX-01", "EXP-01", "LNK-01"] {
                let verdict = decide(
                    &finding(Some(rule), None, Outcome::Failed),
                    &rules(),
                    tier,
                    &BTreeSet::new(),
                );
                let run = RunRecord {
                    run_id: "r".into(),
                    doc_hash: "h".into(),
                    state: RunState::Completed,
                    profile: Profile {
                        app_types: BTreeSet::new(),
                        factors: BTreeSet::new(),
                        score: 0,
                        tier,
                    },
                    verdicts: vec![verdict.clone()],
                    blocked_hosts: vec![],
                    pages_crawled: 1,
                    doc_coverage_incomplete: false,
                    custom_roles: false,
                    custom_rules: false,
                };
                let run_fails = overall_status(&run) == OverallStatus::FailedTierThreshold;
                assert_eq!(
                    impact(&verdict, tier) == Impact::Fail,
                    run_fails,
                    "{rule} at {tier:?}"
                );
            }
        }
    }
}
