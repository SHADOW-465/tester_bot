//! Integration tests covering `RolePack` verification, Read-Before-Work gates,
//! Rig agent retries/degradation, offline cassette replay, and Axum microservices.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, missing_docs)]

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use qa_agents::{
    AgentBackend, AgentClient, AgentError, AgentInitError, AgentOrchestrator,
    AgentServiceEndpoints, CrawlMap, CrawledPage, FunctionalAgent, FunctionalPlan,
    FunctionalPlanOutcome, FunctionalPlanRequest, HeaderCookieFacts, HttpAgentClient,
    InProcessAgentClient, LoadedRolePack, ReportAgent, ReportOutcome, ReportRequest, RolePackStore,
    RuleSummary, SecurityAgent, SecurityPlan, SecurityPlanOutcome, SecurityPlanRequest,
    agents_router, functional_router, merge_req_coverage, render_fallback_html, report_router,
    security_router, validate_functional_plan, validate_report_output, validate_security_plan,
};
use qa_core::config::{AgentModelConfig, Provider};
use qa_core::doc::{DocModel, parse};
use qa_core::types::{
    AgentKind, Banner, BlockedHost, BlockedRequest, CaseId, CaseMode, CoverageRow, CoverageStatus,
    DocAck, FunctionalCase, FunctionalStep, Method, PageAuth, Priority, Profile, ROLE_FILES,
    ReportAck, ReportFinding, ReportOutput, ReportSummary, ReqCoverage, RoleAck, RunMode,
    RunRecord, RunState, SectionSummary, SecurityCase, SecurityStep, Severity, SeverityCounts,
    StatusCounts, Tier, Verdict, VerdictStatus,
};
use qa_core::verify::{DISCLAIMER, overall_status};
use qa_llm::{
    BudgetLimits, CassetteRecorder, ModelHub, Redactor, load_effect_log, save_effect_log,
};
use rig::completion::Usage;
use rig::effect::model_key;
use rig::handlers::Handlers;
use rig::serve::adapters::ModelAdapter;
use rig::test_utils::{MockCompletionModel, MockTurn};
use serde_json::json;
use tokio::net::TcpListener;

const SAMPLE_DOC: &str = r#"---
app: My Notes
version: 1.10
base_url: http://localhost:3000
mode: full
app_type: saas
factors: login, pii
allowed_hosts: localhost:3000, *.supabase.co
test_accounts:
  user: TEST_USER_EMAIL, TEST_USER_PASS
---
# My Notes test document

## 1. Overview
Notes for registered users.

## 2. Routes
| Path | Login |
| :- | :- |
| /dashboard | yes |

## 3. Functional requirements
- FR-01 [P0] Given a registered user, when they log in, then /dashboard shows "My notes".
- FR-02 [P2] Given a note, when it is deleted, then it is gone.

## 4. Security requirements
- SR-01 [P0] /dashboard and /api/notes need a login.

## 5. Data rules
- DR-01 [P1] Note title is 1 to 120 characters.

## 6. Outside services
Supabase for storage.

## 7. Out of scope and known bugs
- FR-02: deleting twice shows an error.
"#;

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "qa-agents-test-{label}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn roles_source_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("roles")
}

fn copy_roles_dir(dst: &Path, crlf_with_bom: bool) {
    let src = roles_source_dir();
    let transform = |raw: &str| {
        let lf = raw
            .strip_prefix('\u{feff}')
            .unwrap_or(raw)
            .replace("\r\n", "\n");
        if crlf_with_bom {
            format!("\u{feff}{}", lf.replace('\n', "\r\n"))
        } else {
            lf
        }
    };
    let team = std::fs::read_to_string(src.join("TEAM_SOUL.md")).unwrap();
    std::fs::write(dst.join("TEAM_SOUL.md"), transform(&team)).unwrap();

    for agent_dir in ["functional", "security", "report"] {
        let out_agent = dst.join(agent_dir);
        std::fs::create_dir_all(&out_agent).unwrap();
        for file in ROLE_FILES.iter().copied().filter(|f| *f != "TEAM_SOUL.md") {
            let content = std::fs::read_to_string(src.join(agent_dir).join(file)).unwrap();
            std::fs::write(out_agent.join(file), transform(&content)).unwrap();
        }
    }
}

fn sample_doc() -> DocModel {
    parse(SAMPLE_DOC.as_bytes()).unwrap()
}

fn profile_for(doc: &DocModel, tier: Tier) -> Profile {
    Profile {
        app_types: doc.front.app_type.iter().copied().collect(),
        factors: doc.front.factors.iter().copied().collect(),
        score: 50,
        tier,
    }
}

fn valid_role_ack(agent: AgentKind, pack: &LoadedRolePack) -> RoleAck {
    RoleAck {
        agent,
        role_pack_hash: pack.role_pack_hash().to_owned(),
        files_read: ROLE_FILES.iter().map(|s| (*s).to_owned()).collect(),
        ready: true,
    }
}

fn valid_sections() -> Vec<SectionSummary> {
    (1..=7)
        .map(|i| SectionSummary {
            id: format!("S{i}"),
            summary: format!("Concise overview for section {i} covered by QA plan."),
        })
        .collect()
}

fn valid_functional_doc_ack(pack: &LoadedRolePack, doc: &DocModel) -> DocAck {
    let mut map = BTreeMap::new();
    map.insert(
        "FR-01".to_owned(),
        ReqCoverage::TestIds(vec!["FT-LOGIN-01".to_owned()]),
    );
    map.insert(
        "FR-02".to_owned(),
        ReqCoverage::TestIds(vec!["FT-DEL-01".to_owned()]),
    );
    map.insert(
        "DR-01".to_owned(),
        ReqCoverage::NotTestable("Checked by backend unit test suite.".to_owned()),
    );
    map.insert(
        "SR-01".to_owned(),
        ReqCoverage::NotTestable("Handled by security planner agent.".to_owned()),
    );
    DocAck {
        role_pack_hash: pack.role_pack_hash().to_owned(),
        doc_hash: doc.hash.clone(),
        sections: valid_sections(),
        map,
    }
}

fn valid_security_doc_ack(pack: &LoadedRolePack, doc: &DocModel) -> DocAck {
    let mut map = BTreeMap::new();
    map.insert(
        "SR-01".to_owned(),
        ReqCoverage::TestIds(vec!["ST-AUTH-01".to_owned()]),
    );
    map.insert(
        "FR-01".to_owned(),
        ReqCoverage::NotTestable("Covered by functional planner.".to_owned()),
    );
    map.insert(
        "FR-02".to_owned(),
        ReqCoverage::NotTestable("Covered by functional planner.".to_owned()),
    );
    map.insert(
        "DR-01".to_owned(),
        ReqCoverage::NotTestable("Checked by data validation suite.".to_owned()),
    );
    DocAck {
        role_pack_hash: pack.role_pack_hash().to_owned(),
        doc_hash: doc.hash.clone(),
        sections: valid_sections(),
        map,
    }
}

fn sample_functional_cases() -> Vec<FunctionalCase> {
    vec![
        FunctionalCase {
            id: CaseId::try_from("FT-LOGIN-01".to_owned()).unwrap(),
            agent: AgentKind::Functional,
            source: "FR-01".to_owned(),
            priority: Priority::P0,
            mode: CaseMode::Both,
            steps: vec![
                FunctionalStep::Goto {
                    target: "/login".to_owned(),
                },
                FunctionalStep::Fill {
                    target: "input[name=email]".to_owned(),
                    value: "${TEST_USER_EMAIL}".to_owned(),
                },
                FunctionalStep::Fill {
                    target: "input[name=password]".to_owned(),
                    value: "${TEST_USER_PASS}".to_owned(),
                },
                FunctionalStep::Click {
                    target: "button[type=submit]".to_owned(),
                },
                FunctionalStep::AssertUrl {
                    value: "/dashboard".to_owned(),
                },
                FunctionalStep::AssertText {
                    value: "My notes".to_owned(),
                    target: None,
                },
            ],
        },
        FunctionalCase {
            id: CaseId::try_from("FT-DEL-01".to_owned()).unwrap(),
            agent: AgentKind::Functional,
            source: "FR-02".to_owned(),
            priority: Priority::P2,
            mode: CaseMode::Read,
            steps: vec![
                FunctionalStep::Goto {
                    target: "/dashboard".to_owned(),
                },
                FunctionalStep::AssertNoConsoleErrors {},
            ],
        },
    ]
}

fn sample_security_cases() -> Vec<SecurityCase> {
    vec![SecurityCase {
        id: CaseId::try_from("ST-AUTH-01".to_owned()).unwrap(),
        agent: AgentKind::Security,
        source: "SR-01".to_owned(),
        priority: Priority::P0,
        mode: CaseMode::Both,
        steps: vec![
            SecurityStep::Goto {
                target: "/dashboard".to_owned(),
                auth: Some(PageAuth::None),
            },
            SecurityStep::AssertStatus {
                expected: vec![302, 401, 403],
            },
        ],
    }]
}

fn functional_req(doc: &DocModel, tier: Tier, mode: RunMode) -> FunctionalPlanRequest {
    FunctionalPlanRequest {
        doc_raw: SAMPLE_DOC.to_owned(),
        doc: doc.clone(),
        profile: profile_for(doc, tier),
        mode,
        allowed_hosts: doc.front.allowed_hosts.clone(),
        crawl_map: CrawlMap {
            pages: vec![CrawledPage {
                url: "http://localhost:3000/dashboard".to_owned(),
                status: 200,
                ..CrawledPage::default()
            }],
            discovered_routes: vec!["/".to_owned(), "/login".to_owned(), "/dashboard".to_owned()],
            third_party_hosts: vec![],
        },
        rules: vec![RuleSummary {
            id: "FUN-CONSOLE-01".to_owned(),
            pack: "base".to_owned(),
            agent: AgentKind::Functional,
            check: "Zero uncaught console errors on routes".to_owned(),
            severity: Severity::Medium,
            modes: vec![CaseMode::Both],
            min_tier: Tier::L1,
        }],
    }
}

fn security_req(doc: &DocModel, tier: Tier, mode: RunMode) -> SecurityPlanRequest {
    SecurityPlanRequest {
        doc_raw: SAMPLE_DOC.to_owned(),
        doc: doc.clone(),
        profile: profile_for(doc, tier),
        mode,
        base_url: doc.front.base_url.clone(),
        allowed_hosts: doc.front.allowed_hosts.clone(),
        is_staging: false,
        crawl_map: CrawlMap::default(),
        header_cookie_facts: HeaderCookieFacts::default(),
        rules: vec![RuleSummary {
            id: "AUTH-01".to_owned(),
            pack: "auth".to_owned(),
            agent: AgentKind::Security,
            check: "Protected routes reject unauthenticated access".to_owned(),
            severity: Severity::High,
            modes: vec![CaseMode::Both],
            min_tier: Tier::L1,
        }],
    }
}

fn sample_run_record(doc: &DocModel, custom_roles: bool) -> RunRecord {
    RunRecord {
        run_id: "20261225T120000Z-demo".to_owned(),
        doc_hash: doc.hash.clone(),
        state: RunState::Completed,
        profile: profile_for(doc, Tier::L3),
        verdicts: vec![
            Verdict {
                case_id: CaseId::try_from("FT-LOGIN-01".to_owned()).unwrap(),
                status: VerdictStatus::Pass,
                rule_id: None,
                severity: None,
                evidence: "Redirected to /dashboard and rendered My notes".to_owned(),
            },
            Verdict {
                case_id: CaseId::try_from("ST-AUTH-01".to_owned()).unwrap(),
                status: VerdictStatus::Fail,
                rule_id: Some("AUTH-01".to_owned()),
                severity: Some(Severity::High),
                evidence: "GET /dashboard returned HTTP 200 without session".to_owned(),
            },
        ],
        blocked_hosts: vec![BlockedRequest {
            host: "analytics.thirdparty.test".to_owned(),
            url: "https://analytics.thirdparty.test/collect".to_owned(),
            method: "POST".to_owned(),
            layer: "filter".to_owned(),
            reason: "host not in allowed_hosts".to_owned(),
        }],
        pages_crawled: 4,
        doc_coverage_incomplete: false,
        custom_roles,
        custom_rules: false,
    }
}

fn valid_report_req(doc: &DocModel, custom_roles: bool, secrets: Vec<String>) -> ReportRequest {
    let run = sample_run_record(doc, custom_roles);
    let mut req_mapping = BTreeMap::new();
    req_mapping.insert(
        "FR-01".to_owned(),
        ReqCoverage::TestIds(vec!["FT-LOGIN-01".to_owned()]),
    );
    req_mapping.insert(
        "SR-01".to_owned(),
        ReqCoverage::TestIds(vec!["ST-AUTH-01".to_owned()]),
    );
    ReportRequest {
        doc_raw: SAMPLE_DOC.to_owned(),
        doc: doc.clone(),
        run,
        req_mapping,
        pages: vec![],
        local_checks_summary: vec!["osv: 0 critical, gitleaks: clean".to_owned()],
        model_usage: None,
        rule_pack_hashes: BTreeMap::new(),
        role_pack_hashes: BTreeMap::new(),
        secrets,
    }
}

fn valid_report_output(req: &ReportRequest, pack: &LoadedRolePack) -> ReportOutput {
    let run = &req.run;
    let html_body = render_fallback_html(req, false);
    let mut banners = Vec::new();
    if run.custom_roles {
        banners.push(Banner::CustomRoles);
    }
    ReportOutput {
        role_ack: valid_role_ack(AgentKind::Report, pack),
        ack: ReportAck {
            role_pack_hash: pack.role_pack_hash().to_owned(),
            run_id: run.run_id.clone(),
            doc_hash: run.doc_hash.clone(),
            verdict_count: run.verdicts.len(),
            cited_case_ids: run
                .verdicts
                .iter()
                .map(|v| v.case_id.as_str().to_owned())
                .collect(),
            self_eval_passed: true,
        },
        summary: ReportSummary {
            overall_status: overall_status(run),
            tier: run.profile.tier,
            tier_fail_threshold: run.profile.tier.fail_threshold(),
            headline: "1 High finding on protected route access".to_owned(),
            counts: StatusCounts {
                pass: 1,
                fail: 1,
                known: 0,
                needs_review: 0,
                blocked: 0,
                skipped: 0,
            },
            severity_counts: SeverityCounts {
                critical: 0,
                high: 1,
                medium: 0,
                low: 0,
                info: 0,
            },
            banners,
            pages_crawled: run.pages_crawled,
            blocked_requests: run.blocked_hosts.len(),
        },
        coverage_matrix: vec![
            CoverageRow {
                req_id: "FR-01".to_owned(),
                priority: Priority::P0,
                description: "Login flow".to_owned(),
                case_ids: vec!["FT-LOGIN-01".to_owned()],
                status: CoverageStatus::Pass,
                note: "Verified".to_owned(),
            },
            CoverageRow {
                req_id: "SR-01".to_owned(),
                priority: Priority::P0,
                description: "Dashboard auth gate".to_owned(),
                case_ids: vec!["ST-AUTH-01".to_owned()],
                status: CoverageStatus::Fail,
                note: "Unauthenticated HTTP 200".to_owned(),
            },
        ],
        findings: vec![ReportFinding {
            case_id: "ST-AUTH-01".to_owned(),
            status: VerdictStatus::Fail,
            severity: Some(Severity::High),
            rule_id: Some("AUTH-01".to_owned()),
            title: "Unauthenticated access to /dashboard".to_owned(),
            explanation: "Route returned 200 instead of redirecting or returning 401/403."
                .to_owned(),
            evidence: "GET /dashboard -> 200".to_owned(),
            fix: "Enforce session middleware before serving /dashboard.".to_owned(),
        }],
        blocked_hosts: vec![BlockedHost {
            host: "analytics.thirdparty.test".to_owned(),
            method: "POST".to_owned(),
            layer: "filter".to_owned(),
            count: 1,
            reason: "host not in allowed_hosts".to_owned(),
            guidance: "Remove third-party script or allowlist in qa-doc.md.".to_owned(),
        }],
        not_checked: vec!["Cross-user IDOR requires two accounts.".to_owned()],
        html_body,
    }
}

fn usage(input: u64, output: u64) -> Usage {
    let mut u = Usage::new();
    u.input_tokens = Some(input);
    u.output_tokens = Some(output);
    u.total_tokens = Some(input + output);
    u
}

fn model_cfg(provider: Provider, model: &str) -> AgentModelConfig {
    AgentModelConfig {
        provider,
        model: model.to_owned(),
        fallback_model: None,
        temperature: Some(0.1),
        max_tokens: Some(4096),
    }
}

fn mock_backend(
    configs: HashMap<AgentKind, AgentModelConfig>,
    turns: HashMap<AgentKind, Vec<MockTurn>>,
    recorder: Option<&CassetteRecorder>,
) -> AgentBackend {
    let handlers = Handlers::default();
    for (agent, agent_turns) in turns {
        let key = model_key(&format!("qa/{agent}"));
        let mock = MockCompletionModel::from_turns(agent_turns);
        handlers
            .register(key, ModelAdapter::new(agent.to_string(), mock))
            .unwrap();
    }
    if let Some(rec) = recorder {
        handlers.record_to(rec.recorder());
    }
    AgentBackend::CustomHandlers {
        handlers,
        configs,
        telemetries: HashMap::new(),
        redactor: Redactor::new(),
        recorder: None,
    }
}

#[test]
fn ac1_1_2_3_role_pack_loading_missing_empty_crlf_and_custom_roles() {
    let bundled = RolePackStore::bundled();
    assert!(!bundled.is_custom());
    for agent in AgentKind::ALL {
        let pack = bundled.for_agent(agent);
        assert_eq!(pack.manifest.files.len(), ROLE_FILES.len());
        assert_eq!(pack.role_pack_hash().len(), 64);
        assert!(!pack.custom_roles);
        let preamble = pack.system_preamble();
        assert!(preamble.contains(pack.role_pack_hash()));
        for file in ROLE_FILES {
            let body = pack.contents.get(file).unwrap();
            assert_ne!(body.trim(), "");
            assert!(!body.contains('\r'));
            assert!(preamble.contains(&format!("BEGIN ROLE FILE: {file}")));
        }
    }

    // CRLF + UTF-8 BOM normalization matches bundled SHA-256 without flagging CUSTOM ROLES.
    let crlf_dir = TempDirGuard::new("crlf-bom");
    copy_roles_dir(crlf_dir.path(), true);
    let crlf_store = RolePackStore::from_roles_dir(crlf_dir.path()).unwrap();
    assert!(!crlf_store.is_custom());
    for agent in AgentKind::ALL {
        assert_eq!(
            crlf_store.for_agent(agent).role_pack_hash(),
            bundled.for_agent(agent).role_pack_hash()
        );
    }

    // Editing one role file flips custom_roles = true only for that agent.
    std::fs::write(
        crlf_dir.path().join("functional").join("principles.md"),
        "Custom local principle\n",
    )
    .unwrap();
    let edited = RolePackStore::from_roles_dir(crlf_dir.path()).unwrap();
    assert!(edited.is_custom());
    assert!(edited.for_agent(AgentKind::Functional).custom_roles);
    assert!(!edited.for_agent(AgentKind::Security).custom_roles);
    assert!(!edited.for_agent(AgentKind::Report).custom_roles);

    // Missing or empty TEAM_SOUL.md fails immediately before any LLM call.
    let missing_team = TempDirGuard::new("missing-team");
    copy_roles_dir(missing_team.path(), false);
    std::fs::remove_file(missing_team.path().join("TEAM_SOUL.md")).unwrap();
    assert!(matches!(
        RolePackStore::from_roles_dir(missing_team.path()),
        Err(AgentInitError::MissingRoleFile {
            agent: None,
            ref file,
            ..
        }) if file == "TEAM_SOUL.md"
    ));

    std::fs::write(missing_team.path().join("TEAM_SOUL.md"), "\u{feff}  \r\n").unwrap();
    assert!(matches!(
        RolePackStore::from_roles_dir(missing_team.path()),
        Err(AgentInitError::EmptyRoleFile {
            agent: None,
            ref file,
            ..
        }) if file == "TEAM_SOUL.md"
    ));

    // Missing or empty check across ALL 11 files for ALL 3 agents.
    for (agent, dir_name) in [
        (AgentKind::Functional, "functional"),
        (AgentKind::Security, "security"),
        (AgentKind::Report, "report"),
    ] {
        for file in ROLE_FILES.iter().copied().filter(|f| *f != "TEAM_SOUL.md") {
            let dir = TempDirGuard::new(&format!("{dir_name}-{file}"));
            copy_roles_dir(dir.path(), false);
            let target = dir.path().join(dir_name).join(file);

            std::fs::remove_file(&target).unwrap();
            let err = RolePackStore::from_roles_dir(dir.path()).unwrap_err();
            assert!(
                matches!(
                    err,
                    AgentInitError::MissingRoleFile {
                        agent: Some(a),
                        file: ref f,
                        ..
                    } if a == agent && f == file
                ),
                "unexpected missing error for {dir_name}/{file}: {err}"
            );

            std::fs::write(&target, "   \n\t ").unwrap();
            let empty_err = RolePackStore::from_roles_dir(dir.path()).unwrap_err();
            assert!(
                matches!(
                    empty_err,
                    AgentInitError::EmptyRoleFile {
                        agent: Some(a),
                        file: ref f,
                        ..
                    } if a == agent && f == file
                ),
                "unexpected empty error for {dir_name}/{file}: {empty_err}"
            );
        }
    }
}

#[test]
fn ac2_1_2_role_and_doc_ack_gates_enforce_hash_summaries_and_tiers() {
    let roles = RolePackStore::bundled();
    let func_pack = roles.for_agent(AgentKind::Functional);
    let doc = sample_doc();
    let l3_req = functional_req(&doc, Tier::L3, RunMode::Full);

    let mut base_plan = FunctionalPlan {
        role_ack: valid_role_ack(AgentKind::Functional, func_pack),
        doc_ack: valid_functional_doc_ack(func_pack, &doc),
        cases: sample_functional_cases(),
    };
    validate_functional_plan(&base_plan, &l3_req, func_pack).unwrap();

    // Stage A checks.
    base_plan.role_ack.agent = AgentKind::Security;
    base_plan.role_ack.role_pack_hash = "wrong".to_owned();
    base_plan.role_ack.ready = false;
    base_plan.role_ack.files_read.pop();
    let errs = validate_functional_plan(&base_plan, &l3_req, func_pack)
        .unwrap_err()
        .to_string();
    assert!(errs.contains("role_ack.agent"));
    assert!(errs.contains("role_ack.role_pack_hash"));
    assert!(errs.contains("role_ack.ready"));
    assert!(errs.contains("files_read"));

    // Stage B checks: wrong doc_hash, missing S4, >20-word summary.
    let mut bad_doc = FunctionalPlan {
        role_ack: valid_role_ack(AgentKind::Functional, func_pack),
        doc_ack: valid_functional_doc_ack(func_pack, &doc),
        cases: sample_functional_cases(),
    };
    bad_doc.doc_ack.doc_hash = "bad-hash".to_owned();
    bad_doc.doc_ack.sections.retain(|s| s.id != "S4");
    bad_doc.doc_ack.sections[0].summary = (1..=21)
        .map(|i| format!("w{i}"))
        .collect::<Vec<_>>()
        .join(" ");
    bad_doc.doc_ack.map.insert(
        "FR-01".to_owned(),
        ReqCoverage::TestIds(vec!["FT-NOPE-99".to_owned()]),
    );
    let errs = validate_functional_plan(&bad_doc, &l3_req, func_pack)
        .unwrap_err()
        .to_string();
    assert!(errs.contains("doc_hash"));
    assert!(errs.contains("S4"));
    assert!(errs.contains("1 to 20"));
    assert!(errs.contains("FT-NOPE-99"));

    // Tier L1 needs P0; L2 needs P0+P1; L3 needs P0+P1+P2 (rejects one omitted P2 requirement).
    let mut p0_only = FunctionalPlan {
        role_ack: valid_role_ack(AgentKind::Functional, func_pack),
        doc_ack: valid_functional_doc_ack(func_pack, &doc),
        cases: sample_functional_cases(),
    };
    p0_only.doc_ack.map.remove("DR-01");
    p0_only.doc_ack.map.remove("FR-02");
    validate_functional_plan(
        &p0_only,
        &functional_req(&doc, Tier::L1, RunMode::Full),
        func_pack,
    )
    .unwrap();
    assert!(
        validate_functional_plan(
            &p0_only,
            &functional_req(&doc, Tier::L2, RunMode::Full),
            func_pack
        )
        .is_err()
    );

    p0_only.doc_ack.map.insert(
        "DR-01".to_owned(),
        ReqCoverage::NotTestable("Backend unit tests".to_owned()),
    );
    validate_functional_plan(
        &p0_only,
        &functional_req(&doc, Tier::L2, RunMode::Full),
        func_pack,
    )
    .unwrap();
    let l3_err = validate_functional_plan(&p0_only, &l3_req, func_pack)
        .unwrap_err()
        .to_string();
    assert!(l3_err.contains("FR-02"));
}

#[test]
fn ac2_3a_functional_case_gate_blocks_read_writes_hosts_and_secrets() {
    let roles = RolePackStore::bundled();
    let func_pack = roles.for_agent(AgentKind::Functional);
    let doc = sample_doc();

    // Read mode forbids CaseMode::Full; unlisted host and literal secrets blocked.
    let plan = FunctionalPlan {
        role_ack: valid_role_ack(AgentKind::Functional, func_pack),
        doc_ack: valid_functional_doc_ack(func_pack, &doc),
        cases: vec![
            FunctionalCase {
                id: CaseId::try_from("FT-LOGIN-01".to_owned()).unwrap(),
                agent: AgentKind::Functional,
                source: "FR-01".to_owned(),
                priority: Priority::P0,
                mode: CaseMode::Full,
                steps: vec![
                    FunctionalStep::Goto {
                        target: "https://evil.example/phish".to_owned(),
                    },
                    FunctionalStep::Fill {
                        target: "input[name=password]".to_owned(),
                        value: "hunter2".to_owned(),
                    },
                    FunctionalStep::AssertUrl {
                        value: "/dashboard".to_owned(),
                    },
                ],
            },
            FunctionalCase {
                id: CaseId::try_from("FT-DEL-01".to_owned()).unwrap(),
                agent: AgentKind::Functional,
                source: "FR-02".to_owned(),
                priority: Priority::P2,
                mode: CaseMode::Read,
                steps: vec![
                    FunctionalStep::Goto {
                        target: "https://db.supabase.co/health".to_owned(),
                    },
                    FunctionalStep::AssertNoConsoleErrors {},
                ],
            },
        ],
    };
    let errs = validate_functional_plan(
        &plan,
        &functional_req(&doc, Tier::L3, RunMode::Read),
        func_pack,
    )
    .unwrap_err()
    .to_string();
    assert!(errs.contains("mode=full"));
    assert!(errs.contains("evil.example"));
    assert!(errs.contains("${ENV}"));
    assert!(!errs.contains("hunter2"), "secret leaked: {errs}");
}

#[test]
fn ac2_3b_security_gate_blocks_wrong_logins_com01_and_read_writes() {
    let roles = RolePackStore::bundled();
    let sec_pack = roles.for_agent(AgentKind::Security);
    let doc = sample_doc();

    // Wrong-login cap (> 5) and COM-01 restriction outside localhost/staging.
    let six_wrong_logins: Vec<SecurityStep> = (0..6)
        .map(|i| SecurityStep::Request {
            method: Method::Post,
            target: "/api/login".to_owned(),
            auth: None,
            headers: BTreeMap::new(),
            body: Some(json!({ "email": format!("u{i}@example.com"), "password": "wrong-guess" })),
        })
        .chain([SecurityStep::AssertStatus {
            expected: vec![401, 429],
        }])
        .collect();
    let sec_plan = SecurityPlan {
        role_ack: valid_role_ack(AgentKind::Security, sec_pack),
        doc_ack: valid_security_doc_ack(sec_pack, &doc),
        cases: vec![SecurityCase {
            id: CaseId::try_from("ST-AUTH-01".to_owned()).unwrap(),
            agent: AgentKind::Security,
            source: "COM-01".to_owned(),
            priority: Priority::P0,
            mode: CaseMode::Full,
            steps: six_wrong_logins,
        }],
    };
    let mut live_req = security_req(&doc, Tier::L3, RunMode::Full);
    live_req.base_url = "https://shop.example.com".to_owned();
    live_req.allowed_hosts = vec!["shop.example.com".to_owned()];
    live_req.is_staging = false;

    let sec_errs = validate_security_plan(&sec_plan, &live_req, sec_pack)
        .unwrap_err()
        .to_string();
    assert!(sec_errs.contains("COM-01"));
    assert!(sec_errs.contains("max allowed is 5"));

    // Staging unlocks COM-01 once login probes <= 5.
    let mut valid_staging_plan = SecurityPlan {
        role_ack: valid_role_ack(AgentKind::Security, sec_pack),
        doc_ack: valid_security_doc_ack(sec_pack, &doc),
        cases: vec![SecurityCase {
            id: CaseId::try_from("ST-AUTH-01".to_owned()).unwrap(),
            agent: AgentKind::Security,
            source: "COM-01".to_owned(),
            priority: Priority::P0,
            mode: CaseMode::Full,
            steps: vec![
                SecurityStep::Request {
                    method: Method::Post,
                    target: "/api/checkout".to_owned(),
                    auth: None,
                    headers: BTreeMap::new(),
                    body: Some(json!({ "price": 0 })),
                },
                SecurityStep::AssertStatus {
                    expected: vec![400, 422],
                },
            ],
        }],
    };
    live_req.is_staging = true;
    validate_security_plan(&valid_staging_plan, &live_req, sec_pack).unwrap();

    // Read-only mode forbids POST/probe_reflect on SecurityCase too.
    valid_staging_plan.cases[0].mode = CaseMode::Read;
    live_req.mode = RunMode::Read;
    let ro_errs = validate_security_plan(&valid_staging_plan, &live_req, sec_pack)
        .unwrap_err()
        .to_string();
    assert!(ro_errs.contains("mode must be full") || ro_errs.contains("mutating step"));
}

#[tokio::test]
async fn ac2_4_planner_retry_recovers_and_degrades_after_two_failures() {
    let roles = RolePackStore::bundled();
    let pack = roles.for_agent(AgentKind::Functional);
    let doc = sample_doc();
    let req = functional_req(&doc, Tier::L3, RunMode::Full);

    let mut bad = FunctionalPlan {
        role_ack: valid_role_ack(AgentKind::Functional, pack),
        doc_ack: valid_functional_doc_ack(pack, &doc),
        cases: sample_functional_cases(),
    };
    bad.doc_ack.sections.retain(|s| s.id != "S4");

    let good = FunctionalPlan {
        role_ack: valid_role_ack(AgentKind::Functional, pack),
        doc_ack: valid_functional_doc_ack(pack, &doc),
        cases: sample_functional_cases(),
    };

    let bad_json = serde_json::to_string(&bad).unwrap();
    let good_json = serde_json::to_string(&good).unwrap();

    let mut configs = HashMap::new();
    configs.insert(
        AgentKind::Functional,
        model_cfg(Provider::Groq, "llama-3.3-70b-versatile"),
    );

    // Attempt 1 invalid -> 1 explicit retry -> Accepted (attempts == 2).
    let mut retry_turns = HashMap::new();
    retry_turns.insert(
        AgentKind::Functional,
        vec![
            MockTurn::text(bad_json.clone()).with_usage(usage(100, 30)),
            MockTurn::text(good_json).with_usage(usage(120, 40)),
        ],
    );
    let agent_retry = FunctionalAgent::new(
        roles.clone(),
        mock_backend(configs.clone(), retry_turns, None),
        BudgetLimits::default(),
    );
    let recovered = agent_retry.plan(&req).await.unwrap();
    let FunctionalPlanOutcome::Accepted {
        plan,
        telemetry,
        attempts,
        ..
    } = recovered
    else {
        panic!("expected Accepted after retry, got {recovered:?}");
    };
    assert_eq!(attempts, 2);
    assert_eq!(plan.cases.len(), 2);
    assert_eq!(telemetry.input_tokens, 220);
    assert_eq!(telemetry.output_tokens, 70);

    // Two invalid attempts -> DocCoverageIncomplete with empty cases.
    let mut fail_turns = HashMap::new();
    fail_turns.insert(
        AgentKind::Functional,
        vec![
            MockTurn::text(bad_json.clone()).with_usage(usage(50, 10)),
            MockTurn::text(bad_json).with_usage(usage(60, 10)),
        ],
    );
    let agent_fail = FunctionalAgent::new(
        roles,
        mock_backend(configs, fail_turns, None),
        BudgetLimits::default(),
    );
    let degraded = agent_fail.plan(&req).await.unwrap();
    let FunctionalPlanOutcome::DocCoverageIncomplete {
        doc_coverage_incomplete,
        cases,
        reasons,
        attempts,
        telemetry,
        ..
    } = degraded
    else {
        panic!("expected DocCoverageIncomplete, got {degraded:?}");
    };
    assert!(doc_coverage_incomplete);
    assert_eq!(cases, Vec::<FunctionalCase>::new());
    assert_eq!(attempts, 2);
    assert_eq!(telemetry.input_tokens, 110);
    assert!(reasons.iter().any(|r| r.contains("S4")));
}

#[tokio::test]
async fn ac2_5_report_verify_retry_fallback_and_no_ai_mode() {
    let roles = RolePackStore::bundled();
    let pack = roles.for_agent(AgentKind::Report);
    let doc = sample_doc();
    let req = valid_report_req(&doc, true, vec!["SuperSecretPass99".to_owned()]);
    let good = valid_report_output(&req, pack);

    // Tampered report fails verify_report cleanly.
    let mut tampered = good.clone();
    tampered.findings[0].status = VerdictStatus::Pass;
    tampered.html_body = format!("<script>alert(1)</script>{}", tampered.html_body);
    let reject_err = validate_report_output(&tampered, &req, pack).unwrap_err();
    assert_ne!(reject_err.0, Vec::<String>::new());

    // 1 retry recovers when Turn 2 repairs verification failures.
    let bad_json = serde_json::to_string(&tampered).unwrap();
    let good_json = serde_json::to_string(&good).unwrap();
    let mut configs = HashMap::new();
    configs.insert(
        AgentKind::Report,
        model_cfg(Provider::Ollama, "qwen2.5:14b"),
    );
    let mut retry_turns = HashMap::new();
    retry_turns.insert(
        AgentKind::Report,
        vec![
            MockTurn::text(bad_json.clone()).with_usage(usage(80, 20)),
            MockTurn::text(good_json).with_usage(usage(95, 25)),
        ],
    );
    let retry_agent = qa_agents::ReportAgent::new(
        roles.clone(),
        mock_backend(configs.clone(), retry_turns, None),
        BudgetLimits::default(),
    );
    let retried = retry_agent.generate(&req).await.unwrap();
    assert!(matches!(
        retried,
        ReportOutcome::Accepted { attempts: 2, .. }
    ));

    // Two failures trigger ReportOutcome::FallbackUsed with valid static fallback HTML.
    let mut fail_turns = HashMap::new();
    fail_turns.insert(
        AgentKind::Report,
        vec![
            MockTurn::text(bad_json.clone()).with_usage(usage(80, 20)),
            MockTurn::text(bad_json).with_usage(usage(90, 20)),
        ],
    );
    let agent = qa_agents::ReportAgent::new(
        roles.clone(),
        mock_backend(configs, fail_turns, None),
        BudgetLimits::default(),
    );
    let generated = agent.generate(&req).await.unwrap();
    let ReportOutcome::FallbackUsed {
        report_fallback_used,
        fallback_html,
        attempts,
        custom_roles,
        ..
    } = generated
    else {
        panic!("expected FallbackUsed, got {generated:?}");
    };
    assert!(report_fallback_used);
    assert!(!custom_roles); // uses bundled store in this test
    assert_eq!(attempts, 2);
    assert!(fallback_html.starts_with("<!doctype html>"));
    assert!(!fallback_html.contains("<script"));
    assert!(fallback_html.contains(DISCLAIMER));
    assert!(fallback_html.contains("ST-AUTH-01"));
    assert!(fallback_html.contains("analytics.thirdparty.test"));
    assert!(fallback_html.contains("CUSTOM ROLES"));
    assert!(!fallback_html.contains("SuperSecretPass99"));
}

#[tokio::test]
async fn ac2_5b_no_ai_mode_bypasses_all_agents() {
    let roles = RolePackStore::bundled();
    let doc = sample_doc();
    let req = valid_report_req(&doc, true, vec!["SuperSecretPass99".to_owned()]);
    let no_ai_hub = ModelHub::no_ai();
    let orchestrator = AgentOrchestrator::new(
        InProcessAgentClient::new(
            roles,
            AgentBackend::from_hub(no_ai_hub),
            BudgetLimits::default(),
        ),
        true,
        false,
    );
    let func_res = orchestrator
        .plan_functional(&functional_req(&doc, Tier::L3, RunMode::Read))
        .await
        .unwrap();
    let sec_res = orchestrator
        .plan_security(&security_req(&doc, Tier::L3, RunMode::Read))
        .await
        .unwrap();
    let rep_res = orchestrator.generate_report(&req).await.unwrap();
    assert!(matches!(
        func_res,
        FunctionalPlanOutcome::DocCoverageIncomplete { attempts: 0, .. }
    ));
    assert!(matches!(
        sec_res,
        SecurityPlanOutcome::DocCoverageIncomplete { attempts: 0, .. }
    ));
    assert!(matches!(
        rep_res,
        ReportOutcome::FallbackUsed { attempts: 0, .. }
    ));
    let summary = orchestrator.summary();
    assert!(summary.telemetry.no_ai);
    assert!(summary.doc_coverage_incomplete);
    assert!(summary.report_fallback_used);
}

fn build_all_turns(
    roles: &RolePackStore,
    doc: &DocModel,
    rep_req: &ReportRequest,
) -> HashMap<AgentKind, Vec<MockTurn>> {
    let func_plan = FunctionalPlan {
        role_ack: valid_role_ack(
            AgentKind::Functional,
            roles.for_agent(AgentKind::Functional),
        ),
        doc_ack: valid_functional_doc_ack(roles.for_agent(AgentKind::Functional), doc),
        cases: sample_functional_cases(),
    };
    let sec_plan = SecurityPlan {
        role_ack: valid_role_ack(AgentKind::Security, roles.for_agent(AgentKind::Security)),
        doc_ack: valid_security_doc_ack(roles.for_agent(AgentKind::Security), doc),
        cases: sample_security_cases(),
    };
    let report = valid_report_output(rep_req, roles.for_agent(AgentKind::Report));

    let mut turns = HashMap::new();
    turns.insert(
        AgentKind::Functional,
        vec![MockTurn::text(serde_json::to_string(&func_plan).unwrap()).with_usage(usage(150, 45))],
    );
    turns.insert(
        AgentKind::Security,
        vec![MockTurn::text(serde_json::to_string(&sec_plan).unwrap()).with_usage(usage(160, 55))],
    );
    turns.insert(
        AgentKind::Report,
        vec![MockTurn::text(serde_json::to_string(&report).unwrap()).with_usage(usage(210, 80))],
    );
    turns
}

#[tokio::test]
async fn ac3_1_4_1_shared_and_split_llm_rig_cassette_record_and_offline_replay() {
    let roles = RolePackStore::bundled();
    let doc = sample_doc();
    let f_req = functional_req(&doc, Tier::L3, RunMode::Full);
    let s_req = security_req(&doc, Tier::L3, RunMode::Full);
    let mut r_req = valid_report_req(&doc, false, vec![]);

    for (label, shared, configs) in [
        (
            "shared",
            true,
            HashMap::from([
                (
                    AgentKind::Functional,
                    model_cfg(Provider::Groq, "llama-3.3-70b-versatile"),
                ),
                (
                    AgentKind::Security,
                    model_cfg(Provider::Groq, "llama-3.3-70b-versatile"),
                ),
                (
                    AgentKind::Report,
                    model_cfg(Provider::Groq, "llama-3.3-70b-versatile"),
                ),
            ]),
        ),
        (
            "split",
            false,
            HashMap::from([
                (
                    AgentKind::Functional,
                    model_cfg(Provider::Groq, "llama-3.3-70b-versatile"),
                ),
                (
                    AgentKind::Security,
                    model_cfg(Provider::Anthropic, "claude-sonnet-4-20250514"),
                ),
                (
                    AgentKind::Report,
                    model_cfg(Provider::Ollama, "qwen2.5:14b"),
                ),
            ]),
        ),
    ] {
        let recorder = CassetteRecorder::new();
        let backend = mock_backend(
            configs.clone(),
            build_all_turns(&roles, &doc, &r_req),
            Some(&recorder),
        );
        assert_eq!(backend.shares_planner_model(), shared);

        let live_orch = AgentOrchestrator::new(
            InProcessAgentClient::new(roles.clone(), backend, BudgetLimits::default()),
            false,
            shared,
        );
        let f_live = live_orch.plan_functional(&f_req).await.unwrap();
        let s_live = live_orch.plan_security(&s_req).await.unwrap();
        let (
            FunctionalPlanOutcome::Accepted { plan: fp, .. },
            SecurityPlanOutcome::Accepted { plan: sp, .. },
        ) = (&f_live, &s_live)
        else {
            panic!("expected accepted live plans");
        };
        r_req.req_mapping = merge_req_coverage(Some(&fp.doc_ack), Some(&sp.doc_ack));
        let r_live = live_orch.generate_report(&r_req).await.unwrap();
        let live_summary = live_orch.summary();

        let dir = TempDirGuard::new(label);
        let cassette_path = dir.path().join("cassette.json");
        save_effect_log(&recorder.take(), &cassette_path).unwrap();
        let loaded_log = load_effect_log(&cassette_path).unwrap();

        let replay_backend = AgentBackend::from_replay(loaded_log, configs, Redactor::new());
        let replay_orch = AgentOrchestrator::new(
            InProcessAgentClient::new(roles.clone(), replay_backend, BudgetLimits::default()),
            false,
            shared,
        );
        let replayed_functional = replay_orch.plan_functional(&f_req).await.unwrap();
        let replayed_security = replay_orch.plan_security(&s_req).await.unwrap();
        let replayed_report = replay_orch.generate_report(&r_req).await.unwrap();
        let rep_summary = replay_orch.summary();

        assert_eq!(f_live, replayed_functional);
        assert_eq!(s_live, replayed_security);
        assert_eq!(r_live, replayed_report);
        assert_eq!(live_summary.telemetry.shared_planner_model, shared);
        assert_eq!(rep_summary.telemetry.shared_planner_model, shared);
        assert_eq!(live_summary.telemetry.agents, rep_summary.telemetry.agents);
        assert!(!rep_summary.doc_coverage_incomplete);
        assert!(!rep_summary.report_fallback_used);
    }
}

async fn bind_router(router: axum::Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    format!("http://{addr}")
}

#[tokio::test]
async fn ac3_2_3_3_axum_microservices_and_http_agent_client_round_trip() {
    let roles = RolePackStore::bundled();
    let doc = sample_doc();
    let f_req = functional_req(&doc, Tier::L3, RunMode::Full);
    let s_req = security_req(&doc, Tier::L3, RunMode::Full);
    let r_req = valid_report_req(&doc, false, vec![]);

    let configs = HashMap::from([
        (
            AgentKind::Functional,
            model_cfg(Provider::Groq, "llama-3.3-70b-versatile"),
        ),
        (
            AgentKind::Security,
            model_cfg(Provider::Anthropic, "claude-sonnet-4-20250514"),
        ),
        (
            AgentKind::Report,
            model_cfg(Provider::Ollama, "qwen2.5:14b"),
        ),
    ]);
    let mut http_turns = build_all_turns(&roles, &doc, &r_req);
    if let Some(extra) = build_all_turns(&roles, &doc, &r_req).remove(&AgentKind::Security) {
        http_turns
            .get_mut(&AgentKind::Security)
            .unwrap()
            .extend(extra);
    }
    let backend = mock_backend(configs, http_turns, None);

    let functional = Arc::new(FunctionalAgent::new(
        roles.clone(),
        backend.clone(),
        BudgetLimits::default(),
    ));
    let security = Arc::new(SecurityAgent::new(
        roles.clone(),
        backend.clone(),
        BudgetLimits::default(),
    ));
    let report = Arc::new(ReportAgent::new(
        roles.clone(),
        backend,
        BudgetLimits::default(),
    ));

    let endpoints = AgentServiceEndpoints {
        functional_url: bind_router(functional_router(functional.clone())).await,
        security_url: bind_router(security_router(security.clone())).await,
        report_url: bind_router(report_router(report.clone())).await,
    };

    let client = HttpAgentClient::new(endpoints).unwrap();
    for (agent, expected_name) in [
        (AgentKind::Functional, "functional"),
        (AgentKind::Security, "security"),
        (AgentKind::Report, "report"),
    ] {
        let health = client.health(agent).await.unwrap();
        assert_eq!(health.status, "ok");
        assert_eq!(health.agent, expected_name);
        assert_eq!(
            health.role_pack_hash,
            roles.for_agent(agent).role_pack_hash()
        );
        assert!(!health.no_ai);
    }

    let orch = AgentOrchestrator::new(client, false, false);
    assert!(matches!(
        orch.plan_functional(&f_req).await.unwrap(),
        FunctionalPlanOutcome::Accepted { .. }
    ));
    assert!(matches!(
        orch.plan_security(&s_req).await.unwrap(),
        SecurityPlanOutcome::Accepted { .. }
    ));
    assert!(matches!(
        orch.generate_report(&r_req).await.unwrap(),
        ReportOutcome::Accepted { .. }
    ));

    let summary = orch.summary();
    assert!(!summary.custom_roles);
    assert!(!summary.doc_coverage_incomplete);
    assert!(!summary.report_fallback_used);
    assert_eq!(summary.telemetry.agents.len(), 3);

    // Combined single-port router + dynamic AgentClient trait + closed-port AgentError::Http check.
    let combined_url = bind_router(agents_router(functional, security, report)).await;
    let combined_client =
        HttpAgentClient::new(AgentServiceEndpoints::single(combined_url)).unwrap();
    let dyn_client: &dyn AgentClient = &combined_client;
    assert!(matches!(
        dyn_client.plan_security(&s_req).await.unwrap(),
        SecurityPlanOutcome::Accepted { .. }
    ));
}

#[tokio::test]
async fn ac3_3b_http_agent_client_reports_transport_and_status_errors() {
    let doc = sample_doc();
    let f_req = functional_req(&doc, Tier::L3, RunMode::Read);
    // Test closed ephemeral port (connection error) and HTTP 503 error response.
    let tmp_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let closed_addr = tmp_listener.local_addr().unwrap();
    drop(tmp_listener);
    let dead = HttpAgentClient::new(AgentServiceEndpoints::single(format!(
        "http://{closed_addr}"
    )))
    .unwrap();
    assert!(matches!(
        dead.plan_functional(&f_req).await,
        Err(AgentError::Http { status: None, .. })
    ));

    let err_router = axum::Router::new().route(
        "/v1/agents/functional/plan",
        axum::routing::post(|| async {
            (
                axum::http::StatusCode::SERVICE_UNAVAILABLE,
                "service unavailable",
            )
        }),
    );
    let err_url = bind_router(err_router).await;
    let err_client = HttpAgentClient::new(AgentServiceEndpoints::single(err_url)).unwrap();
    assert!(matches!(
        err_client.plan_functional(&f_req).await,
        Err(AgentError::Http {
            status: Some(503),
            ..
        })
    ));
}
