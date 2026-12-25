//! Rule packs: load, check, hash and select.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use qa_core::doc::{normalize, sha256_hex};
use qa_core::types::{AgentKind, Profile, RunMode, Severity, Tier};
use serde::{Deserialize, Serialize};

use crate::profile::packs_for;

/// Every pack name, in the order they are loaded.
pub const PACKS: [&str; 6] = ["base", "auth", "ugc", "commerce", "api", "access"];

const BUNDLED: [(&str, &str); 6] = [
    ("base", include_str!("../../../rules/base.yaml")),
    ("auth", include_str!("../../../rules/auth.yaml")),
    ("ugc", include_str!("../../../rules/ugc.yaml")),
    ("commerce", include_str!("../../../rules/commerce.yaml")),
    ("api", include_str!("../../../rules/api.yaml")),
    ("access", include_str!("../../../rules/access.yaml")),
];

/// One rule. Code runs its check; the rule only says what is checked and how much it matters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    /// For example `HDR-01`.
    pub id: String,
    /// The pack it belongs to, which is also its file's name.
    pub pack: String,
    /// The agent that plans around it: functional or security.
    pub agent: AgentKind,
    /// The name of the check that the runner performs.
    pub check: String,
    /// How much a failure matters, before the tier adjusts it.
    pub severity: Severity,
    /// The run modes it may run in.
    pub modes: Vec<RunMode>,
    /// The lowest tier it applies at.
    pub min_tier: Tier,
    /// What the check looks for, in words.
    pub evidence: String,
}

/// Rule packs that could not be loaded.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RulesError {
    /// A file could not be read.
    #[error("cannot read {path}")]
    Read {
        /// The file.
        path: PathBuf,
    },
    /// One or more packs are malformed. Every problem is listed.
    #[error("the rule packs have problems:\n{}", .0.join("\n"))]
    Invalid(Vec<String>),
}

/// The loaded rules, with each pack's hash for `run.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleSet {
    /// Every rule of every pack, in pack order.
    pub rules: Vec<Rule>,
    /// Pack name to the SHA-256 of its normalized text.
    pub hashes: BTreeMap<String, String>,
    /// True if `--rules-dir` replaced any bundled pack (the `CUSTOM RULES` banner).
    pub custom: bool,
}

impl RuleSet {
    /// The packs that ship with the tool.
    ///
    /// # Errors
    /// Only if a bundled pack is broken, which the tests rule out.
    pub fn bundled() -> Result<Self, RulesError> {
        Self::load(None)
    }

    /// The bundled packs, each replaced by `<rules_dir>/<pack>.yaml` when that file exists.
    ///
    /// # Errors
    /// If a file can't be read, a pack is malformed, or `rules_dir` holds a YAML file
    /// that isn't a known pack.
    pub fn load(rules_dir: Option<&Path>) -> Result<Self, RulesError> {
        let mut problems = Vec::new();
        let mut overrides = BTreeMap::new();
        if let Some(dir) = rules_dir {
            let entries = fs::read_dir(dir).map_err(|_| RulesError::Read {
                path: dir.to_path_buf(),
            })?;
            for entry in entries.flatten() {
                let path = entry.path();
                let extension = path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .map(str::to_ascii_lowercase);
                if !matches!(extension.as_deref(), Some("yaml" | "yml")) {
                    continue;
                }
                let stem = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default();
                if extension.as_deref() != Some("yaml") || !PACKS.contains(&stem) {
                    problems.push(format!(
                        "{}: not a rule pack; name it one of {}.yaml",
                        path.display(),
                        PACKS.join(".yaml, ")
                    ));
                    continue;
                }
                let bytes = fs::read(&path).map_err(|_| RulesError::Read { path: path.clone() })?;
                overrides.insert(stem.to_owned(), bytes);
            }
        }

        let custom = !overrides.is_empty();
        let mut rules = Vec::new();
        let mut hashes = BTreeMap::new();
        for (pack, bundled) in BUNDLED {
            let bytes = overrides
                .get(pack)
                .map_or(bundled.as_bytes(), Vec::as_slice);
            let Ok(text) = std::str::from_utf8(bytes) else {
                problems.push(format!("{pack}: not UTF-8 text"));
                continue;
            };
            let text = normalize(text);
            hashes.insert(pack.to_owned(), sha256_hex(text.as_bytes()));
            match serde_yaml_ng::from_str::<Vec<Rule>>(&text) {
                Ok(found) => {
                    for rule in &found {
                        problems.extend(check_rule(pack, rule));
                    }
                    rules.extend(found);
                }
                Err(error) => problems.push(format!("{pack}: {error}")),
            }
        }

        let mut seen = BTreeSet::new();
        for rule in &rules {
            if !seen.insert(rule.id.as_str()) {
                problems.push(format!("{}: the ID is used more than once", rule.id));
            }
        }
        if problems.is_empty() {
            Ok(Self {
                rules,
                hashes,
                custom,
            })
        } else {
            Err(RulesError::Invalid(problems))
        }
    }

    /// The rule with this ID.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Rule> {
        self.rules.iter().find(|rule| rule.id == id)
    }

    /// The rules that apply: in one of the profile's packs, allowed in `mode`,
    /// and with `min_tier` at or below the profile's tier.
    #[must_use]
    pub fn select(&self, profile: &Profile, mode: RunMode) -> Vec<&Rule> {
        let packs = packs_for(&profile.app_types);
        self.rules
            .iter()
            .filter(|rule| packs.contains(rule.pack.as_str()))
            .filter(|rule| rule.modes.contains(&mode))
            .filter(|rule| rule.min_tier <= profile.tier)
            .collect()
    }
}

/// True for IDs like `HDR-01` or `A11Y-01`: capitals and digits, a dash, then at least two digits.
#[must_use]
pub(crate) fn is_rule_id(token: &str) -> bool {
    let Some((head, number)) = token.split_once('-') else {
        return false;
    };
    head.bytes().next().is_some_and(|b| b.is_ascii_uppercase())
        && head
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        && number.len() >= 2
        && number.bytes().all(|b| b.is_ascii_digit())
}

fn check_rule(pack: &str, rule: &Rule) -> Vec<String> {
    let mut problems = Vec::new();
    let mut problem = |text: &str| problems.push(format!("{pack}: {}: {text}", rule.id));
    if !is_rule_id(&rule.id) {
        problem("IDs look like HDR-01");
    }
    if rule.pack != pack {
        problem(&format!(
            "pack is {:?} but the file is {pack}.yaml",
            rule.pack
        ));
    }
    if rule.agent == AgentKind::Report {
        problem("agent must be functional or security");
    }
    if rule.check.trim().is_empty() {
        problem("check is empty");
    }
    if rule.evidence.trim().is_empty() {
        problem("evidence is empty");
    }
    let full = rule.modes.iter().filter(|m| **m == RunMode::Full).count();
    let read = rule.modes.len() - full;
    if rule.modes.is_empty() || full > 1 || read > 1 {
        problem("modes must list full, read or both, once each");
    }
    problems
}

#[cfg(test)]
mod tests {
    use qa_core::types::{AppType, Factor};

    use super::*;

    fn profile(types: &[AppType], tier: Tier) -> Profile {
        Profile {
            app_types: types.iter().copied().collect(),
            factors: BTreeSet::<Factor>::new(),
            score: 0,
            tier,
        }
    }

    /// A bundled pack as LF text, whatever line endings the checkout has.
    fn bundled(index: usize) -> String {
        normalize(BUNDLED[index].1)
    }

    fn ids(rules: &[&Rule]) -> Vec<String> {
        rules.iter().map(|rule| rule.id.clone()).collect()
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("qa-rules-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn c1_1_all_six_packs_load() {
        let set = RuleSet::bundled().unwrap();
        assert!(!set.custom);
        assert_eq!(set.hashes.len(), 6);
        for pack in PACKS {
            assert!(
                set.rules.iter().any(|rule| rule.pack == pack),
                "{pack} is empty"
            );
            assert_eq!(set.hashes[pack].len(), 64);
        }
        for id in [
            "HDR-01", "HDR-02", "HDR-03", "HDR-04", "HDR-05", "HDR-06", "TLS-01", "EXP-01",
            "MIX-01", "LNK-01", "CON-01", "A11Y-01", "CK-01", "AUTH-01", "AUTH-02", "AUTH-03",
            "XSS-01", "COM-01", "API-01", "API-02", "API-03", "ACC-01", "DEP-01", "DEP-02",
            "SEC-01",
        ] {
            assert!(set.get(id).is_some(), "{id} is missing");
        }
        let functional = set
            .rules
            .iter()
            .filter(|r| r.agent == AgentKind::Functional)
            .count();
        assert_eq!(functional, 14);
    }

    #[test]
    fn c1_2_unknown_and_missing_fields_are_errors() {
        let dir = temp_dir("fields");
        let base = bundled(0);
        fs::write(
            dir.join("base.yaml"),
            base.replacen("  min_tier: L1", "  min_tier: L1\n  extra: 1", 1),
        )
        .unwrap();
        let error = RuleSet::load(Some(&dir)).unwrap_err().to_string();
        assert!(error.contains("unknown field `extra`"), "{error}");
        fs::write(
            dir.join("base.yaml"),
            base.replacen("  check: header_csp\n", "", 1),
        )
        .unwrap();
        let error = RuleSet::load(Some(&dir)).unwrap_err().to_string();
        assert!(error.contains("missing field `check`"), "{error}");
    }

    #[test]
    fn c1_3_every_problem_is_reported() {
        let dir = temp_dir("problems");
        let base = bundled(0)
            .replacen("id: HDR-01", "id: hdr1", 1)
            .replacen("\n  pack: base", "\n  pack: auth", 1)
            .replacen("agent: security", "agent: report", 1)
            .replacen("check: header_hsts", "check: \"  \"", 1)
            .replacen("modes: [full, read]", "modes: []", 1)
            .replacen("id: HDR-06", "id: HDR-05", 1);
        fs::write(dir.join("base.yaml"), base).unwrap();
        let error = RuleSet::load(Some(&dir)).unwrap_err().to_string();
        for expected in [
            "hdr1: IDs look like HDR-01",
            "pack is \"auth\" but the file is base.yaml",
            "agent must be functional or security",
            "HDR-02: check is empty",
            "modes must list full, read or both",
            "HDR-05: the ID is used more than once",
        ] {
            assert!(error.contains(expected), "missing {expected:?} in {error}");
        }
    }

    #[test]
    fn c1_3_repeated_modes_are_errors() {
        let dir = temp_dir("modes");
        fs::write(
            dir.join("ugc.yaml"),
            bundled(2).replacen("modes: [full]", "modes: [full, full]", 1),
        )
        .unwrap();
        let error = RuleSet::load(Some(&dir)).unwrap_err().to_string();
        assert!(error.contains("XSS-01: modes must list"), "{error}");
    }

    #[test]
    fn c1_4_write_probes_are_full_mode_only() {
        let set = RuleSet::bundled().unwrap();
        for id in ["XSS-01", "COM-01"] {
            assert_eq!(set.get(id).unwrap().modes, [RunMode::Full], "{id}");
        }
    }

    #[test]
    fn c1_5_hashes_ignore_bom_and_line_endings() {
        let dir = temp_dir("hash");
        let crlf = format!("\u{feff}{}", bundled(1).replace('\n', "\r\n"));
        fs::write(dir.join("auth.yaml"), crlf).unwrap();
        let custom = RuleSet::load(Some(&dir)).unwrap();
        let bundled = RuleSet::bundled().unwrap();
        assert_eq!(custom.hashes, bundled.hashes);
        assert_eq!(custom.rules, bundled.rules);
    }

    #[test]
    fn c1_6_rules_dir_replaces_a_pack_and_flags_custom() {
        let dir = temp_dir("custom");
        fs::write(dir.join("notes.txt"), "ignored").unwrap();
        fs::write(
            dir.join("access.yaml"),
            bundled(5).replace("severity: high", "severity: critical"),
        )
        .unwrap();
        let set = RuleSet::load(Some(&dir)).unwrap();
        assert!(set.custom);
        assert_eq!(set.get("ACC-01").unwrap().severity, Severity::Critical);
        assert_ne!(
            set.hashes["access"],
            RuleSet::bundled().unwrap().hashes["access"]
        );
        assert_eq!(
            set.hashes["base"],
            RuleSet::bundled().unwrap().hashes["base"]
        );
    }

    #[test]
    fn c1_6_unknown_yaml_files_are_errors() {
        for name in ["bsae.yaml", "base.yml"] {
            let dir = temp_dir("unknown");
            fs::write(dir.join(name), "[]").unwrap();
            let error = RuleSet::load(Some(&dir)).unwrap_err().to_string();
            assert!(error.contains("not a rule pack"), "{name}: {error}");
        }
        let missing = std::env::temp_dir().join("qa-rules-does-not-exist");
        assert!(matches!(
            RuleSet::load(Some(&missing)),
            Err(RulesError::Read { .. })
        ));
    }

    #[test]
    fn c1_7_select_by_pack_mode_and_tier() {
        let set = RuleSet::bundled().unwrap();
        let static_site = ids(&set.select(&profile(&[AppType::Static], Tier::L1), RunMode::Read));
        assert!(
            static_site
                .iter()
                .all(|id| set.get(id).unwrap().pack == "base")
        );
        assert_eq!(static_site.len(), 15);

        let saas_read = ids(&set.select(&profile(&[AppType::Saas], Tier::L2), RunMode::Read));
        assert!(saas_read.contains(&"AUTH-01".to_owned()));
        assert!(
            !saas_read.contains(&"AUTH-02".to_owned()),
            "AUTH-02 needs full mode"
        );
        assert!(
            !saas_read.contains(&"XSS-01".to_owned()),
            "ugc is not a saas pack"
        );

        let shop_full = ids(&set.select(&profile(&[AppType::Shop], Tier::L3), RunMode::Full));
        for id in ["COM-01", "CART-02", "LOGIN-01", "HDR-01"] {
            assert!(shop_full.contains(&id.to_owned()), "{id}");
        }

        let mut tiered = set.clone();
        tiered.rules[0].min_tier = Tier::L3;
        let l2 = ids(&tiered.select(&profile(&[AppType::Static], Tier::L2), RunMode::Read));
        assert!(!l2.contains(&"HDR-01".to_owned()));
        let l3 = ids(&tiered.select(&profile(&[AppType::Static], Tier::L3), RunMode::Read));
        assert!(l3.contains(&"HDR-01".to_owned()));
    }
}
