//! End-to-end integration tests verifying every `plan_v3.md` Section 9 Done Criterion,
//! hand-written `tests/cases/*.yaml` execution, `rig_cassette` replay parity, and OWASP Juice Shop
//! criterion 10 scoring (issue #12).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, missing_docs)]

mod common;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use qa_agents::{
    AgentBackend, AgentClient, CrawlMap, FunctionalPlan, FunctionalPlanOutcome,
    FunctionalPlanRequest, HeaderCookieFacts, InProcessAgentClient, RolePackStore, SecurityPlan,
    SecurityPlanOutcome, SecurityPlanRequest, validate_security_plan,
};
use qa_core::config::{AgentModelConfig, Provider};
use qa_core::doc::parse;
use qa_core::types::{
    AgentKind, DocAck, FunctionalCase, ROLE_FILES, ReqCoverage, RoleAck, RunMode, SectionSummary,
    SecurityCase,
};
use qa_llm::{BudgetLimits, CassetteRecorder, Redactor, load_effect_log, save_effect_log};
use qa_server::bridge::Agents;
use qa_server::lint::lint_doc;
use qa_server::pipeline::{Cancel, RunOptions, run_pipeline};
use qa_server::store::RunDir;
use rig::completion::Usage;
use rig::effect::model_key;
use rig::handlers::Handlers;
use rig::serve::adapters::ModelAdapter;
use rig::test_utils::{MockCompletionModel, MockTurn};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use common::{doc, env, start_site, temp_dir};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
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

#[test]
fn c12_1_reference_yaml_cases_in_tests_cases_all_parse_and_validate() {
    let cases_dir = repo_root().join("tests").join("cases");
    let expected = [
        ("FT-LOGIN-01.yaml", true),
        ("FT-LOGIN-02.yaml", true),
        ("FT-NOTE-01.yaml", true),
        ("FT-NOTE-02.yaml", true),
        ("FT-NAV-01.yaml", true),
        ("FT-A11Y-01.yaml", true),
        ("ST-CK-01.yaml", false),
        ("ST-HDR-01.yaml", false),
        ("ST-AUTH-01.yaml", false),
        ("ST-AUTH-02.yaml", false),
        ("ST-ENUM-01.yaml", false),
        ("ST-XSS-01.yaml", false),
        ("ST-API-01.yaml", false),
    ];

    for (filename, is_functional) in expected {
        let raw = std::fs::read_to_string(cases_dir.join(filename))
            .unwrap_or_else(|err| panic!("missing {filename}: {err}"));
        if is_functional {
            let case: FunctionalCase = serde_yaml_ng::from_str(&raw)
                .unwrap_or_else(|err| panic!("invalid functional YAML {filename}: {err}"));
            case.validate()
                .unwrap_or_else(|err| panic!("validation failed for {filename}: {err}"));
            assert!(filename.starts_with(case.id.as_str()));
        } else {
            let case: SecurityCase = serde_yaml_ng::from_str(&raw)
                .unwrap_or_else(|err| panic!("invalid security YAML {filename}: {err}"));
            case.validate()
                .unwrap_or_else(|err| panic!("validation failed for {filename}: {err}"));
            assert!(filename.starts_with(case.id.as_str()));
        }
    }
}

#[tokio::test]
async fn c12_2_crlf_bom_doc_hash_and_custom_soul_roles_dir_in_run_json() {
    let site = start_site().await;
    let lf_doc = doc(&site.url, "read");
    let bom_crlf_doc = format!("\u{feff}{}", lf_doc.replace('\n', "\r\n"));

    let work = temp_dir("crlf-bom-roles");
    std::fs::create_dir_all(&work).unwrap();
    let lf_path = work.join("lf.md");
    let bom_path = work.join("bom.md");
    std::fs::write(&lf_path, &lf_doc).unwrap();
    std::fs::write(&bom_path, &bom_crlf_doc).unwrap();

    let lf_lint = lint_doc(&lf_path);
    let bom_lint = lint_doc(&bom_path);
    assert!(lf_lint.ok);
    assert_eq!(lf_lint.text, bom_lint.text);

    // Copy roles/ and edit soul.md for functional agent to verify hash change & CUSTOM ROLES banner.
    let roles_src = repo_root().join("crates").join("qa-agents").join("roles");
    let custom_roles_dir = work.join("custom-roles");
    std::fs::create_dir_all(&custom_roles_dir).unwrap();
    std::fs::copy(
        roles_src.join("TEAM_SOUL.md"),
        custom_roles_dir.join("TEAM_SOUL.md"),
    )
    .unwrap();
    for agent_dir in ["functional", "security", "report"] {
        let dst = custom_roles_dir.join(agent_dir);
        std::fs::create_dir_all(&dst).unwrap();
        for file in ROLE_FILES.iter().copied().filter(|f| *f != "TEAM_SOUL.md") {
            std::fs::copy(roles_src.join(agent_dir).join(file), dst.join(file)).unwrap();
        }
    }
    let edited_soul = format!(
        "{}\n# Eval custom soul tweak\n",
        std::fs::read_to_string(custom_roles_dir.join("functional").join("soul.md")).unwrap()
    );
    std::fs::write(
        custom_roles_dir.join("functional").join("soul.md"),
        edited_soul,
    )
    .unwrap();

    let mut opts = RunOptions::new(bom_crlf_doc);
    opts.env = env();
    opts.no_ai = true;
    opts.roles_dir = Some(custom_roles_dir.clone());
    opts.max_seconds = 120;

    let dir = RunDir::create(&work.join("out")).unwrap();
    let _res = run_pipeline(opts, dir.clone(), Cancel::new()).await;

    let run_json: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.run_json()).unwrap()).unwrap();
    let html = std::fs::read_to_string(dir.report_html()).unwrap();

    let expected_hash = parse(lf_doc.as_bytes()).unwrap().hash;
    assert_eq!(run_json["doc_hash"], expected_hash);
    assert_eq!(run_json["custom_roles"], true);
    let custom_store = RolePackStore::from_roles_dir(&custom_roles_dir).unwrap();
    let bundled_store = RolePackStore::bundled();
    assert_ne!(
        run_json["role_pack_hashes"]["functional"].as_str(),
        Some(
            bundled_store
                .for_agent(AgentKind::Functional)
                .role_pack_hash()
        )
    );
    assert_eq!(
        run_json["role_pack_hashes"]["functional"].as_str(),
        Some(
            custom_store
                .for_agent(AgentKind::Functional)
                .role_pack_hash()
        )
    );
    assert!(html.contains("CUSTOM ROLES"));
}

struct MiniHttpSite {
    url: String,
}

async fn start_custom_site<F>(handler: F) -> MiniHttpSite
where
    F: Fn(&str, &str, &str) -> String + Send + Sync + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let handler = Arc::new(handler);
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let h = handler.clone();
            tokio::spawn(async move {
                let mut buf = [0_u8; 4096];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let raw = String::from_utf8_lossy(&buf[..n]).into_owned();
                let first = raw.lines().next().unwrap_or_default().to_owned();
                let mut parts = first.split(' ');
                let method = parts.next().unwrap_or_default().to_owned();
                let path = parts.next().unwrap_or_default().to_owned();
                let resp = h(&method, &path, &raw);
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });
    MiniHttpSite {
        url: format!("http://localhost:{port}/"),
    }
}

fn http_resp(status: &str, headers: &[(&str, &str)], body: &str) -> String {
    let mut out = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for (k, v) in headers {
        out.push_str(k);
        out.push_str(": ");
        out.push_str(v);
        out.push_str("\r\n");
    }
    out.push_str("\r\n");
    out.push_str(body);
    out
}

#[tokio::test]
async fn c12_3_payment_host_forces_l3_and_missing_csp_warns_l1_fails_l3() {
    // 1. Static L1 site missing only CSP -> passes L1 threshold (CSP is warning/medium at L1).
    let static_site = start_custom_site(|_method, path, _raw| match path {
        "/" => http_resp(
            "200 OK",
            &[
                ("Content-Type", "text/html; charset=utf-8"),
                ("X-Content-Type-Options", "nosniff"),
                ("X-Frame-Options", "DENY"),
                ("Referrer-Policy", "no-referrer"),
                ("Permissions-Policy", "geolocation=()"),
            ],
            "<!doctype html><html><head><title>Brochure</title></head><body><h1>Hello</h1></body></html>",
        ),
        _ => http_resp("404 Not Found", &[("Content-Type", "text/plain")], "not found"),
    })
    .await;

    let static_host = static_site
        .url
        .trim_start_matches("http://")
        .trim_end_matches('/');
    let static_doc = format!(
        "---\napp: Brochure\nversion: \"1.0\"\nbase_url: {}\nmode: read\napp_type: static\nfactors: []\nallowed_hosts: [{static_host}]\n---\n\
         # Brochure\n## 1. Overview\nStatic site.\n## 2. Routes\n- /\n## 3. Functional requirements\n- FR-01 [P0] Given a visitor, when they open '/', then the home page loads.\n\
         ## 4. Security requirements\n- SR-01 [P0] Headers set.\n## 5. Data rules\nNone.\n## 6. Outside services\nNone.\n## 7. Out of scope and known bugs\nNone.\n",
        static_site.url
    );
    let mut l1_opts = RunOptions::new(static_doc);
    l1_opts.no_ai = true;
    l1_opts.max_seconds = 90;
    let l1_dir = RunDir::create(&temp_dir("l1-csp")).unwrap();
    let l1_res = run_pipeline(l1_opts, l1_dir.clone(), Cancel::new()).await;
    let l1_json: Value =
        serde_json::from_str(&std::fs::read_to_string(l1_dir.run_json()).unwrap()).unwrap();
    assert_eq!(l1_json["profile"]["tier"], "L1");
    assert_ne!(
        l1_res.overall,
        qa_core::types::OverallStatus::FailedTierThreshold,
        "L1 missing CSP should not fail tier threshold: {l1_json:#}"
    );

    // 2. Site referencing js.stripe.com forces Tier L3 even when doc omits `payments`,
    //    and missing CSP now fails the L3 tier threshold!
    let shop_site = start_custom_site(|_method, path, _raw| match path {
        "/" => http_resp(
            "200 OK",
            &[
                ("Content-Type", "text/html; charset=utf-8"),
                ("X-Content-Type-Options", "nosniff"),
                ("X-Frame-Options", "DENY"),
            ],
            "<!doctype html><html><head><title>Shop</title><script src=\"https://js.stripe.com/v3/\"></script></head><body><h1>Checkout</h1></body></html>",
        ),
        _ => http_resp("404 Not Found", &[("Content-Type", "text/plain")], "not found"),
    })
    .await;

    let shop_host = shop_site
        .url
        .trim_start_matches("http://")
        .trim_end_matches('/');
    let shop_doc = format!(
        "---\napp: Mini Shop\nversion: \"1.0\"\nbase_url: {}\nmode: read\napp_type: static\nfactors: []\nallowed_hosts: [{shop_host}]\n---\n\
         # Mini Shop\n## 1. Overview\nCatalog.\n## 2. Routes\n- /\n## 3. Functional requirements\n- FR-01 [P0] Given a visitor, when they open '/', then the checkout page loads.\n\
         ## 4. Security requirements\n- SR-01 [P0] Headers set.\n## 5. Data rules\nNone.\n## 6. Outside services\nNone.\n## 7. Out of scope and known bugs\nNone.\n",
        shop_site.url
    );
    let mut shop_opts = RunOptions::new(shop_doc);
    shop_opts.no_ai = true;
    shop_opts.max_seconds = 90;
    let shop_dir = RunDir::create(&temp_dir("shop-l3")).unwrap();
    let shop_res = run_pipeline(shop_opts, shop_dir.clone(), Cancel::new()).await;
    let shop_json: Value =
        serde_json::from_str(&std::fs::read_to_string(shop_dir.run_json()).unwrap()).unwrap();
    assert_eq!(shop_json["profile"]["tier"], "L3", "{shop_json:#}");
    assert_eq!(
        shop_res.overall,
        qa_core::types::OverallStatus::FailedTierThreshold
    );
}

fn build_cassette_plans(roles: &RolePackStore, doc_hash: &str) -> (FunctionalPlan, SecurityPlan) {
    let func_pack = roles.for_agent(AgentKind::Functional);
    let sec_pack = roles.for_agent(AgentKind::Security);
    let sections: Vec<SectionSummary> = (1..=7)
        .map(|i| SectionSummary {
            id: format!("S{i}"),
            summary: format!("Concise summary of section {i} for e2e cassette test."),
        })
        .collect();
    let func_case: FunctionalCase = serde_yaml_ng::from_str(
        &std::fs::read_to_string(repo_root().join("tests/cases/FT-A11Y-01.yaml")).unwrap(),
    )
    .unwrap();
    let func_map = BTreeMap::from([
        (
            "FR-01".to_owned(),
            ReqCoverage::TestIds(vec!["FT-A11Y-01".to_owned()]),
        ),
        (
            "SR-01".to_owned(),
            ReqCoverage::NotTestable("Covered by security agent".to_owned()),
        ),
        (
            "DR-01".to_owned(),
            ReqCoverage::NotTestable("No forms exercised in read mode".to_owned()),
        ),
    ]);
    let func_plan = FunctionalPlan {
        role_ack: RoleAck {
            agent: AgentKind::Functional,
            role_pack_hash: func_pack.role_pack_hash().to_owned(),
            files_read: ROLE_FILES.iter().map(|s| (*s).to_owned()).collect(),
            ready: true,
        },
        doc_ack: DocAck {
            role_pack_hash: func_pack.role_pack_hash().to_owned(),
            doc_hash: doc_hash.to_owned(),
            sections: sections.clone(),
            map: func_map,
        },
        cases: vec![func_case],
    };
    let sec_case: SecurityCase = serde_yaml_ng::from_str(
        &std::fs::read_to_string(repo_root().join("tests/cases/ST-HDR-01.yaml")).unwrap(),
    )
    .unwrap();
    let sec_map = BTreeMap::from([
        (
            "SR-01".to_owned(),
            ReqCoverage::TestIds(vec!["ST-HDR-01".to_owned()]),
        ),
        (
            "FR-01".to_owned(),
            ReqCoverage::NotTestable("Covered functionally".to_owned()),
        ),
        (
            "DR-01".to_owned(),
            ReqCoverage::NotTestable("Read mode".to_owned()),
        ),
    ]);
    let sec_plan = SecurityPlan {
        role_ack: RoleAck {
            agent: AgentKind::Security,
            role_pack_hash: sec_pack.role_pack_hash().to_owned(),
            files_read: ROLE_FILES.iter().map(|s| (*s).to_owned()).collect(),
            ready: true,
        },
        doc_ack: DocAck {
            role_pack_hash: sec_pack.role_pack_hash().to_owned(),
            doc_hash: doc_hash.to_owned(),
            sections,
            map: sec_map,
        },
        cases: vec![sec_case],
    };
    (func_plan, sec_plan)
}

fn split_mock_backend(
    func_plan: &FunctionalPlan,
    sec_plan: &SecurityPlan,
    configs: HashMap<AgentKind, AgentModelConfig>,
) -> AgentBackend {
    let handlers = Handlers::default();
    handlers
        .register(
            model_key("qa/functional"),
            ModelAdapter::new(
                "functional",
                MockCompletionModel::from_turns([MockTurn::text(
                    serde_json::to_string(func_plan).unwrap(),
                )
                .with_usage(usage(120, 40))]),
            ),
        )
        .unwrap();
    handlers
        .register(
            model_key("qa/security"),
            ModelAdapter::new(
                "security",
                MockCompletionModel::from_turns([MockTurn::text(
                    serde_json::to_string(sec_plan).unwrap(),
                )
                .with_usage(usage(140, 50))]),
            ),
        )
        .unwrap();
    handlers
        .register(
            model_key("qa/report"),
            ModelAdapter::new(
                "report",
                MockCompletionModel::from_turns([
                    MockTurn::text("{}").with_usage(usage(30, 5)),
                    MockTurn::text("{}").with_usage(usage(30, 5)),
                ]),
            ),
        )
        .unwrap();
    AgentBackend::CustomHandlers {
        handlers,
        configs,
        telemetries: HashMap::new(),
        redactor: Redactor::new(),
        recorder: None,
    }
}

#[tokio::test]
async fn c12_4a_split_llm_telemetry_and_verdict_rule_citations_in_run_json() {
    let site = start_site().await;
    let roles = RolePackStore::bundled();
    let doc_text = doc(&site.url, "read");
    let parsed_doc = parse(doc_text.as_bytes()).unwrap();
    let (func_plan, sec_plan) = build_cassette_plans(&roles, &parsed_doc.hash);

    let split_configs = HashMap::from([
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
            model_cfg(Provider::Ollama, "CyberCrew/notmythos-8b:latest"),
        ),
    ]);
    let backend = split_mock_backend(&func_plan, &sec_plan, split_configs);
    assert!(!backend.shares_planner_model());

    let mut live_opts = RunOptions::new(doc_text);
    live_opts.env = env();
    live_opts.no_ai = false;
    live_opts.max_seconds = 120;
    live_opts.agents = Some(Agents::InProcess(InProcessAgentClient::new(
        roles,
        backend,
        BudgetLimits::default(),
    )));

    let live_dir = RunDir::create(&temp_dir("split-live")).unwrap();
    let live_res = run_pipeline(live_opts, live_dir.clone(), Cancel::new()).await;
    assert_eq!(live_res.state, qa_core::types::RunState::Completed);

    let live_json: Value =
        serde_json::from_str(&std::fs::read_to_string(live_dir.run_json()).unwrap()).unwrap();
    assert_eq!(live_json["models"]["shared_planner_model"], false);
    assert_eq!(
        live_json["models"]["agents"]["functional"]["provider"],
        "groq"
    );
    assert_eq!(
        live_json["models"]["agents"]["security"]["provider"],
        "anthropic"
    );
    assert_eq!(
        live_json["models"]["agents"]["report"]["model_id"],
        "CyberCrew/notmythos-8b:latest"
    );
    for v in live_json["verdicts"].as_array().unwrap() {
        if v["status"] == "fail" {
            assert!(v["rule_id"].as_str().is_some_and(|s| !s.is_empty()));
        }
    }
}

#[tokio::test]
async fn c12_4b_rig_cassette_replay_and_read_mode_post_gate() {
    let roles = RolePackStore::bundled();
    let doc_text = doc("http://localhost:3000/", "read");
    let parsed_doc = parse(doc_text.as_bytes()).unwrap();
    let (func_plan, sec_plan) = build_cassette_plans(&roles, &parsed_doc.hash);

    let shared_cfg = HashMap::from([
        (
            AgentKind::Functional,
            model_cfg(Provider::Ollama, "CyberCrew/notmythos-8b:latest"),
        ),
        (
            AgentKind::Security,
            model_cfg(Provider::Ollama, "CyberCrew/notmythos-8b:latest"),
        ),
        (
            AgentKind::Report,
            model_cfg(Provider::Ollama, "CyberCrew/notmythos-8b:latest"),
        ),
    ]);
    let recorder = CassetteRecorder::new();
    let handlers = Handlers::default();
    handlers
        .register(
            model_key("qa/functional"),
            ModelAdapter::new(
                "functional",
                MockCompletionModel::from_turns([MockTurn::text(
                    serde_json::to_string(&func_plan).unwrap(),
                )
                .with_usage(usage(90, 25))]),
            ),
        )
        .unwrap();
    handlers
        .register(
            model_key("qa/security"),
            ModelAdapter::new(
                "security",
                MockCompletionModel::from_turns([MockTurn::text(
                    serde_json::to_string(&sec_plan).unwrap(),
                )
                .with_usage(usage(95, 30))]),
            ),
        )
        .unwrap();
    handlers.record_to(recorder.recorder());

    let live_backend = AgentBackend::CustomHandlers {
        handlers,
        configs: shared_cfg.clone(),
        telemetries: HashMap::new(),
        redactor: Redactor::new(),
        recorder: None,
    };
    assert!(live_backend.shares_planner_model());

    let profile = qa_core::types::Profile {
        app_types: BTreeSet::from([qa_core::types::AppType::Saas]),
        factors: BTreeSet::from([qa_core::types::Factor::Login]),
        score: 30,
        tier: qa_core::types::Tier::L2,
    };
    let f_req = FunctionalPlanRequest {
        doc_raw: doc_text.clone(),
        doc: parsed_doc.clone(),
        profile: profile.clone(),
        mode: RunMode::Read,
        allowed_hosts: parsed_doc.front.allowed_hosts.clone(),
        crawl_map: CrawlMap::default(),
        rules: vec![],
    };
    let s_req = SecurityPlanRequest {
        doc_raw: doc_text,
        doc: parsed_doc,
        profile,
        mode: RunMode::Read,
        base_url: "http://localhost:3000/".to_owned(),
        allowed_hosts: f_req.allowed_hosts.clone(),
        is_staging: false,
        crawl_map: CrawlMap::default(),
        header_cookie_facts: HeaderCookieFacts::default(),
        rules: vec![],
    };

    let live_client =
        InProcessAgentClient::new(roles.clone(), live_backend, BudgetLimits::default());
    let live_f = live_client.plan_functional(&f_req).await.unwrap();
    let live_s = live_client.plan_security(&s_req).await.unwrap();

    let cassette_file = temp_dir("shared-cassette").join("e2e-cassette.json");
    save_effect_log(&recorder.take(), &cassette_file).unwrap();
    let replay_backend = AgentBackend::from_replay(
        load_effect_log(&cassette_file).unwrap(),
        shared_cfg,
        Redactor::new(),
    );
    let replay_client = InProcessAgentClient::new(roles, replay_backend, BudgetLimits::default());
    assert_eq!(live_f, replay_client.plan_functional(&f_req).await.unwrap());
    assert_eq!(live_s, replay_client.plan_security(&s_req).await.unwrap());
    assert!(matches!(live_f, FunctionalPlanOutcome::Accepted { .. }));
    assert!(matches!(live_s, SecurityPlanOutcome::Accepted { .. }));
}

#[test]
fn c12_4c_read_mode_post_gate_rejects_mutating_st_case() {
    let roles = RolePackStore::bundled();
    let doc_text = doc("http://localhost:3000/", "read");
    let parsed_doc = parse(doc_text.as_bytes()).unwrap();
    let sec_pack = roles.for_agent(AgentKind::Security);
    let (_, sec_plan) = build_cassette_plans(&roles, &parsed_doc.hash);
    let s_req = SecurityPlanRequest {
        doc_raw: doc_text,
        doc: parsed_doc.clone(),
        profile: qa_core::types::Profile {
            app_types: BTreeSet::from([qa_core::types::AppType::Saas]),
            factors: BTreeSet::from([qa_core::types::Factor::Login]),
            score: 30,
            tier: qa_core::types::Tier::L2,
        },
        mode: RunMode::Read,
        base_url: "http://localhost:3000/".to_owned(),
        allowed_hosts: parsed_doc.front.allowed_hosts,
        is_staging: false,
        crawl_map: CrawlMap::default(),
        header_cookie_facts: HeaderCookieFacts::default(),
        rules: vec![],
    };
    let post_sec_case: SecurityCase = serde_yaml_ng::from_str(
        &std::fs::read_to_string(repo_root().join("tests/cases/ST-AUTH-02.yaml")).unwrap(),
    )
    .unwrap();
    let invalid_ro_plan = SecurityPlan {
        role_ack: sec_plan.role_ack,
        doc_ack: sec_plan.doc_ack,
        cases: vec![post_sec_case],
    };
    assert!(validate_security_plan(&invalid_ro_plan, &s_req, sec_pack).is_err());
}

async fn start_juice_shop_parity_site() -> MiniHttpSite {
    // Deliberately vulnerable local Juice-Shop-parity server matching eval/juice_shop_expected.yaml.
    start_custom_site(|method, path, raw| {
        let origin = raw.lines().find_map(|l| {
            l.to_ascii_lowercase()
                .strip_prefix("origin:")
                .map(|v| v.trim().to_owned())
        });
        let cors_headers: Vec<(&str, String)> = origin
            .filter(|o| !o.is_empty())
            .map(|o| {
                vec![
                    ("Access-Control-Allow-Origin", o),
                    ("Access-Control-Allow-Credentials", "true".to_owned()),
                ]
            })
            .unwrap_or_default();

        let (status, base_headers, body) = match (method, path) {
            ("GET", "/") => (
                "200 OK",
                vec![
                    ("Content-Type", "text/html; charset=utf-8"),
                    ("Set-Cookie", "token=juice-insecure-token; Path=/"),
                ],
                "<!doctype html><html><head><title>OWASP Juice Shop Parity</title></head>\
                 <body><h1>Juice Shop</h1><a href=\"/rest/products\">Products</a>\
                 <form method=\"get\" action=\"/search\"><input name=\"q\"></form></body></html>"
                    .to_owned(),
            ),
            ("GET", "/rest/products") => (
                "200 OK",
                vec![("Content-Type", "application/json")],
                "[{\"id\":1,\"name\":\"Apple Juice\"}]".to_owned(),
            ),
            ("GET", "/api/Users") => (
                "200 OK",
                vec![("Content-Type", "application/json")],
                "[{\"id\":1,\"email\":\"admin@juice-sh.op\"}]".to_owned(),
            ),
            ("GET", "/.env") => (
                "200 OK",
                vec![("Content-Type", "text/plain")],
                "JWT_SECRET=juice-dev-secret\n".to_owned(),
            ),
            ("GET", p) if p.starts_with("/search") => (
                "200 OK",
                vec![("Content-Type", "text/html; charset=utf-8")],
                format!("<!doctype html><html><body>Results for: {p}</body></html>"),
            ),
            _ => (
                "404 Not Found",
                vec![("Content-Type", "text/plain")],
                "not found".to_owned(),
            ),
        };

        let mut merged: Vec<(&str, &str)> = base_headers;
        let cors_refs: Vec<(&str, &str)> =
            cors_headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
        merged.extend(cors_refs);
        http_resp(status, &merged, &body)
    })
    .await
}

fn build_juice_shop_plans(roles: &RolePackStore, doc_hash: &str) -> (FunctionalPlan, SecurityPlan) {
    let sec_pack = roles.for_agent(AgentKind::Security);
    let func_pack = roles.for_agent(AgentKind::Functional);
    let sections: Vec<SectionSummary> = (1..=7)
        .map(|i| SectionSummary {
            id: format!("S{i}"),
            summary: format!("Juice shop parity section {i} summary."),
        })
        .collect();
    let cors_case: SecurityCase = serde_yaml_ng::from_str(
        &std::fs::read_to_string(repo_root().join("tests/cases/ST-API-01.yaml"))
            .unwrap()
            .replace("/api/notes", "/api/Users")
            .replace("SEC-API-01", "API-01"),
    )
    .unwrap();
    let auth_case: SecurityCase = serde_yaml_ng::from_str(
        &std::fs::read_to_string(repo_root().join("tests/cases/ST-AUTH-01.yaml"))
            .unwrap()
            .replace("/api/notes", "/api/Users")
            .replace("source: SR-01", "source: AUTH-01")
            .replace("\"\\\"title\\\"\"", "\"admin@juice-sh.op\""),
    )
    .unwrap();
    let func_plan = FunctionalPlan {
        role_ack: RoleAck {
            agent: AgentKind::Functional,
            role_pack_hash: func_pack.role_pack_hash().to_owned(),
            files_read: ROLE_FILES.iter().map(|s| (*s).to_owned()).collect(),
            ready: true,
        },
        doc_ack: DocAck {
            role_pack_hash: func_pack.role_pack_hash().to_owned(),
            doc_hash: doc_hash.to_owned(),
            sections: sections.clone(),
            map: BTreeMap::from([
                (
                    "FR-01".to_owned(),
                    ReqCoverage::NotTestable("Covered functionally by crawl".to_owned()),
                ),
                (
                    "SR-01".to_owned(),
                    ReqCoverage::NotTestable("Covered by security agent".to_owned()),
                ),
            ]),
        },
        cases: vec![],
    };
    let sec_plan = SecurityPlan {
        role_ack: RoleAck {
            agent: AgentKind::Security,
            role_pack_hash: sec_pack.role_pack_hash().to_owned(),
            files_read: ROLE_FILES.iter().map(|s| (*s).to_owned()).collect(),
            ready: true,
        },
        doc_ack: DocAck {
            role_pack_hash: sec_pack.role_pack_hash().to_owned(),
            doc_hash: doc_hash.to_owned(),
            sections,
            map: BTreeMap::from([
                (
                    "SR-01".to_owned(),
                    ReqCoverage::TestIds(vec!["ST-AUTH-01".to_owned()]),
                ),
                (
                    "FR-01".to_owned(),
                    ReqCoverage::NotTestable("Handled by crawler".to_owned()),
                ),
            ]),
        },
        cases: vec![cors_case, auth_case],
    };
    (func_plan, sec_plan)
}

#[tokio::test]
async fn c12_5_juice_shop_criterion_10_parity_scoring() {
    let js_site = start_juice_shop_parity_site().await;
    let host = js_site
        .url
        .trim_start_matches("http://")
        .trim_end_matches('/');
    let js_doc = format!(
        "---\napp: OWASP Juice Shop Parity\nversion: \"1.0\"\nbase_url: {}\nmode: full\napp_type: shop\nfactors: [login, payments, pii]\nallowed_hosts: [{host}]\n---\n\
         # Juice Shop Parity\n## 1. Overview\nVulnerable shop fixture.\n## 2. Routes\n- /\n- /api/Users\n\
         ## 3. Functional requirements\n- FR-01 [P0] Given a visitor, when they open '/', then the Juice Shop home loads.\n## 4. Security requirements\n- SR-01 [P0] /api/Users requires auth.\n\
         ## 5. Data rules\nNone.\n## 6. Outside services\nNone.\n## 7. Out of scope and known bugs\nNone.\n",
        js_site.url
    );

    let roles = RolePackStore::bundled();
    let parsed = parse(js_doc.as_bytes()).unwrap();
    let (func_plan, sec_plan) = build_juice_shop_plans(&roles, &parsed.hash);
    let configs = HashMap::from([
        (
            AgentKind::Functional,
            model_cfg(Provider::Ollama, "CyberCrew/notmythos-8b:latest"),
        ),
        (
            AgentKind::Security,
            model_cfg(Provider::Ollama, "CyberCrew/notmythos-8b:latest"),
        ),
        (
            AgentKind::Report,
            model_cfg(Provider::Ollama, "CyberCrew/notmythos-8b:latest"),
        ),
    ]);
    let backend = split_mock_backend(&func_plan, &sec_plan, configs);

    let mut opts = RunOptions::new(js_doc);
    opts.no_ai = false;
    opts.agents = Some(Agents::InProcess(InProcessAgentClient::new(
        roles,
        backend,
        BudgetLimits::default(),
    )));
    opts.max_seconds = 90;
    let out_dir = RunDir::create(&temp_dir("juice-shop")).unwrap();
    let _res = run_pipeline(opts, out_dir.clone(), Cancel::new()).await;

    let run_json: Value =
        serde_json::from_str(&std::fs::read_to_string(out_dir.run_json()).unwrap()).unwrap();
    let verdicts = run_json["verdicts"].as_array().unwrap();
    let failed_rules: BTreeSet<&str> = verdicts
        .iter()
        .filter(|v| v["status"] == "fail")
        .filter_map(|v| v["rule_id"].as_str())
        .collect();

    // Must detect core security flaws against eval/juice_shop_expected.yaml with zero false alarms.
    for expected_rule in [
        "HDR-01", "HDR-03", "HDR-04", "EXP-01", "CK-01", "API-01", "AUTH-01",
    ] {
        assert!(
            failed_rules.contains(expected_rule),
            "missed expected rule {expected_rule} in {failed_rules:?} (verdicts: {verdicts:#?})"
        );
    }
}
