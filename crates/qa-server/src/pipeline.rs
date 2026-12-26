//! The whole run, from config to `report.html`. Code decides every result; the agents only plan
//! and explain.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use qa_agents::{
    AgentBackend, AgentOrchestrator, AgentServiceEndpoints, FunctionalPlanOutcome,
    FunctionalPlanRequest, HttpAgentClient, InProcessAgentClient, ReportOutcome, ReportRequest,
    RolePackStore, SecurityPlanOutcome, SecurityPlanRequest, merge_req_coverage,
};
use qa_core::config::QaConfig;
use qa_core::doc::{DocModel, parse};
use qa_core::types::{
    BlockedRequest, DocAck, FunctionalCase, OverallStatus, Profile, ReqCoverage, RunMode,
    RunRecord, RunState, SecurityCase, Tier, Verdict,
};
use qa_core::verify::overall_status;
use qa_guard::Guard;
use qa_llm::{BudgetLimits, EnvSource, ModelHub, ModelOverrides, RunLlmTelemetry};
use qa_rules::{Finding, Rule, RuleSet, decide, known_ids, profile as build_profile};
use qa_runner::local::{
    GITLEAKS_SHA256, OSV_API, check_dependencies, check_secrets, default_gitleaks,
};
use qa_runner::{
    CrawlLimits, CrawlResult, PageInfo, Sidecar, SidecarOptions, crawl, fallback_report,
    fixed_checks, run_cases,
};
use tokio::sync::Notify;
use url::Url;

use crate::bridge::{Agents, crawl_map, crawled_pages, header_cookie_facts, rule_summaries};
use crate::store::{CrawlEntry, RunDir, RunFile, Timestamp, clean_url, write_run_file};

/// The host the dependency check talks to. It is added to the guard's allowed hosts when the
/// project folder has something to check.
const OSV_HOST: &str = "api.osv.dev";

/// How the agents are reached.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Transport {
    /// All three run in this process.
    #[default]
    InProcess,
    /// Each runs as its own service.
    Microservices(AgentServiceEndpoints),
}

/// Everything a run needs. Build it with [`RunOptions::new`] and set what differs.
#[derive(Clone)]
pub struct RunOptions {
    /// The text of `qa-doc.md`.
    pub doc: String,
    /// Overrides the document's `base_url`.
    pub url: Option<String>,
    /// The project folder, for the dependency and secret checks. `None` skips them.
    pub project_dir: Option<PathBuf>,
    /// `qa.toml`. Needed unless `no_ai` is set.
    pub config: Option<PathBuf>,
    /// Keys and test-account values. Never saved.
    pub env: EnvSource,
    /// Skip the AI agents.
    pub no_ai: bool,
    /// Replaces bundled rule packs.
    pub rules_dir: Option<PathBuf>,
    /// Replaces bundled role packs.
    pub roles_dir: Option<PathBuf>,
    /// `--functional-model` and friends.
    pub overrides: ModelOverrides,
    /// Overrides the document's mode.
    pub mode: Option<RunMode>,
    /// More allowed hosts, on top of the document's.
    pub allow: Vec<String>,
    /// The ownership code, for a live site.
    pub code: Option<String>,
    /// The most pages to crawl.
    pub max_pages: usize,
    /// The most requests to send.
    pub max_requests: u32,
    /// The longest the whole run may take. The crawl gets a quarter of it.
    pub max_seconds: u64,
    /// How the agents are reached.
    pub transport: Transport,
    /// How to start the browser sidecar.
    pub sidecar: SidecarOptions,
    /// Ready-made agents, which skip building them from `config`. Tests use this.
    pub agents: Option<Agents>,
}

impl RunOptions {
    /// Options for a document, with the defaults for everything else.
    #[must_use]
    pub fn new(doc: String) -> Self {
        Self {
            doc,
            url: None,
            project_dir: None,
            config: None,
            env: EnvSource::from_process(),
            no_ai: false,
            rules_dir: None,
            roles_dir: None,
            overrides: ModelOverrides::default(),
            mode: None,
            allow: Vec::new(),
            code: None,
            max_pages: 25,
            max_requests: 500,
            max_seconds: 900,
            transport: Transport::InProcess,
            sidecar: SidecarOptions::from_repo(),
            agents: None,
        }
    }
}

/// Stops a run, like Ctrl+C. Cheap to clone; every clone stops the same run.
#[derive(Debug, Clone, Default)]
pub struct Cancel {
    flag: Arc<AtomicBool>,
    wake: Arc<Notify>,
}

impl Cancel {
    /// A new, unset signal.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Stops the run.
    pub fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
        self.wake.notify_waiters();
    }

    /// True once [`Cancel::cancel`] has been called.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }

    /// Completes when the run is stopped.
    pub async fn cancelled(&self) {
        loop {
            let notified = self.wake.notified();
            if self.is_cancelled() {
                return;
            }
            notified.await;
        }
    }
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunResult {
    /// The run ID.
    pub id: String,
    /// The run's folder.
    pub dir: PathBuf,
    /// How it ended.
    pub state: RunState,
    /// Why, if that needs saying.
    pub note: Option<String>,
    /// The outcome the report states.
    pub overall: OverallStatus,
}

impl RunResult {
    /// 0 passed, 1 failed at the tier threshold, 2 rejected or failed, 3 incomplete.
    #[must_use]
    pub const fn exit_code(&self) -> i32 {
        match self.state {
            RunState::Rejected | RunState::Failed => 2,
            RunState::Incomplete | RunState::Running => 3,
            RunState::Completed => match self.overall {
                OverallStatus::Passed => 0,
                _ => 1,
            },
        }
    }
}

/// Why `drive` stopped before the end.
#[derive(Debug)]
enum Stop {
    /// The inputs are wrong: nothing was sent to the site.
    Rejected(String),
    /// Something broke.
    Failed(String),
    Cancelled,
    TimeLimit,
}

/// What `run.json` is built from, kept up to date as the run goes.
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is a separate banner in the report"
)]
struct Progress {
    state: RunState,
    note: Option<String>,
    limit_note: Option<String>,
    started_at: String,
    mode: RunMode,
    base_url: String,
    no_ai: bool,
    doc: Option<DocModel>,
    profile: Profile,
    verdicts: Vec<Verdict>,
    crawl: Vec<PageInfo>,
    crawled: Vec<qa_agents::CrawledPage>,
    guard: Option<Guard>,
    doc_incomplete: bool,
    report_fallback: bool,
    custom_roles: bool,
    custom_rules: bool,
    rule_hashes: BTreeMap<String, String>,
    role_hashes: BTreeMap<String, String>,
    models: Option<RunLlmTelemetry>,
    local_summary: Vec<String>,
    req_mapping: BTreeMap<String, ReqCoverage>,
    orchestrator: Option<Arc<AgentOrchestrator<Agents>>>,
}

type Shared = Arc<Mutex<Progress>>;

fn lock(shared: &Shared) -> MutexGuard<'_, Progress> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Progress {
    fn new(options: &RunOptions) -> Self {
        Self {
            state: RunState::Running,
            note: None,
            limit_note: None,
            started_at: Timestamp::now().iso,
            mode: options.mode.unwrap_or(RunMode::Read),
            base_url: String::new(),
            no_ai: options.no_ai,
            doc: None,
            profile: Profile {
                app_types: BTreeSet::new(),
                factors: BTreeSet::new(),
                score: 0,
                tier: Tier::L1,
            },
            verdicts: Vec::new(),
            crawl: Vec::new(),
            crawled: Vec::new(),
            guard: None,
            doc_incomplete: false,
            report_fallback: false,
            custom_roles: false,
            custom_rules: false,
            rule_hashes: BTreeMap::new(),
            role_hashes: BTreeMap::new(),
            models: None,
            local_summary: Vec::new(),
            req_mapping: BTreeMap::new(),
            orchestrator: None,
        }
    }

    /// Takes in what the agents have recorded so far.
    fn sync_agents(&mut self) {
        let Some(orchestrator) = &self.orchestrator else {
            return;
        };
        let summary = orchestrator.summary();
        // Asking for no AI is a choice, not a failure of the plan.
        self.doc_incomplete |= summary.doc_coverage_incomplete && !self.no_ai;
        self.report_fallback |= summary.report_fallback_used;
        self.custom_roles |= summary.custom_roles;
        self.models = Some(summary.telemetry);
    }

    fn record(&self, id: &str) -> RunRecord {
        RunRecord {
            run_id: id.to_owned(),
            doc_hash: self
                .doc
                .as_ref()
                .map(|d| d.hash.clone())
                .unwrap_or_default(),
            state: self.state,
            profile: self.profile.clone(),
            verdicts: self.verdicts.clone(),
            blocked_hosts: self.blocked(),
            pages_crawled: self.crawl.len(),
            doc_coverage_incomplete: self.doc_incomplete,
            custom_roles: self.custom_roles,
            custom_rules: self.custom_rules,
        }
    }

    fn blocked(&self) -> Vec<BlockedRequest> {
        self.guard.as_ref().map(Guard::blocked).unwrap_or_default()
    }

    fn file(&self, id: &str, ended_at: Option<String>) -> RunFile {
        RunFile {
            record: self.record(id),
            note: self.note.clone(),
            started_at: self.started_at.clone(),
            ended_at,
            mode: self.mode,
            base_url: self.base_url.clone(),
            no_ai: self.no_ai,
            requests_used: self.guard.as_ref().map_or(0, Guard::requests_used),
            report_fallback_used: self.report_fallback,
            rule_pack_hashes: self.rule_hashes.clone(),
            role_pack_hashes: self.role_hashes.clone(),
            models: self.models.clone(),
            crawl: self
                .crawl
                .iter()
                .map(|page| CrawlEntry {
                    url: page.url.clone(),
                    status: page.status,
                    from: page.from.clone(),
                })
                .collect(),
        }
    }
}

/// Writes `run.json` as it stands now. A failure to write is not allowed to stop the run.
fn save(shared: &Shared, dir: &RunDir) {
    let file = {
        let mut progress = lock(shared);
        progress.sync_agents();
        progress.file(&dir.id, None)
    };
    if let Err(error) = write_run_file(dir, &file) {
        eprintln!("qa: could not save run.json: {error}");
    }
}

/// Runs a whole check and always leaves `run.json` and `report.html` behind.
pub async fn run_pipeline(options: RunOptions, dir: RunDir, cancel: Cancel) -> RunResult {
    let shared: Shared = Arc::new(Mutex::new(Progress::new(&options)));
    save(&shared, &dir);
    let total = Duration::from_secs(options.max_seconds);
    let outcome = tokio::select! {
        result = drive(&options, &shared, &dir) => result,
        () = cancel.cancelled() => Err(Stop::Cancelled),
        () = tokio::time::sleep(total) => Err(Stop::TimeLimit),
    };
    finish(&options, &shared, &dir, outcome).await
}

fn rejected(message: impl Into<String>) -> Stop {
    Stop::Rejected(message.into())
}

/// The steps of a run, in order. Anything that stops it early comes back as a [`Stop`].
async fn drive(options: &RunOptions, shared: &Shared, dir: &RunDir) -> Result<(), Stop> {
    let doc = parse(options.doc.as_bytes()).map_err(|error| rejected(error.to_string()))?;
    let target = target_url(options, &doc)?;
    let mode = options.mode.unwrap_or(doc.front.mode);
    let rules = RuleSet::load(options.rules_dir.as_deref()).map_err(|e| rejected(e.to_string()))?;
    let agents = build_agents(options, shared)?;
    let guard = make_guard(options, &doc, &target, mode)?;
    {
        let mut progress = lock(shared);
        progress.mode = mode;
        progress.base_url = clean_url(&target);
        progress.rule_hashes.clone_from(&rules.hashes);
        progress.custom_rules = rules.custom;
        progress.doc = Some(doc.clone());
        progress.guard = Some(guard.clone());
        progress.orchestrator = Some(agents.clone());
    }
    save(shared, dir);

    let code = options
        .code
        .clone()
        .or_else(|| options.env.get("QA_OWNERSHIP_CODE"));
    guard
        .verify_ownership(code.as_deref())
        .await
        .map_err(|error| rejected(error.to_string()))?;

    let run = Run {
        options,
        shared,
        dir,
        doc,
        target,
        mode,
        rules,
        guard,
        agents,
    };
    let sidecar = Sidecar::start(run.guard.clone(), &run.target, &options.sidecar)
        .await
        .map_err(|error| Stop::Failed(error.to_string()))?;
    let outcome = run.work(&sidecar).await;
    // On Ctrl+C this line is never reached: dropping the sidecar stops the browser instead.
    sidecar.close().await;
    outcome
}

fn target_url(options: &RunOptions, doc: &DocModel) -> Result<Url, Stop> {
    let text = options.url.as_deref().unwrap_or(&doc.front.base_url);
    let url = Url::parse(text).map_err(|_| rejected(format!("Not a valid URL: {text}")))?;
    if matches!(url.scheme(), "http" | "https") && url.host_str().is_some() {
        Ok(url)
    } else {
        Err(rejected("Only http and https URLs are supported"))
    }
}

fn make_guard(
    options: &RunOptions,
    doc: &DocModel,
    target: &Url,
    mode: RunMode,
) -> Result<Guard, Stop> {
    let mut allow = doc.front.allowed_hosts.clone();
    allow.extend(options.allow.iter().cloned());
    let has_lockfile = options
        .project_dir
        .as_ref()
        .is_some_and(|dir| dir.join("package-lock.json").is_file());
    if has_lockfile {
        allow.push(OSV_HOST.to_owned());
    }
    Guard::new(target, mode, &allow, options.max_requests).map_err(|e| rejected(e.to_string()))
}

/// Builds the agents, or takes the ready-made ones.
fn build_agents(
    options: &RunOptions,
    shared: &Shared,
) -> Result<Arc<AgentOrchestrator<Agents>>, Stop> {
    if let Some(agents) = &options.agents {
        let shared_model = match agents {
            Agents::InProcess(client) => client.shares_planner_model(),
            _ => !options.no_ai && options.overrides == ModelOverrides::default(),
        };
        return Ok(Arc::new(AgentOrchestrator::new(
            agents.clone(),
            options.no_ai,
            shared_model,
        )));
    }
    if let Transport::Microservices(endpoints) = &options.transport {
        let client =
            HttpAgentClient::new(endpoints.clone()).map_err(|e| rejected(e.to_string()))?;
        let agents = Agents::Http(client);
        return Ok(Arc::new(AgentOrchestrator::new(
            agents,
            options.no_ai,
            true,
        )));
    }
    let roles =
        RolePackStore::load(options.roles_dir.as_deref()).map_err(|e| rejected(e.to_string()))?;
    {
        let mut progress = lock(shared);
        progress.custom_roles = roles.is_custom();
        progress.role_hashes = roles.hashes();
    }
    let hub = if options.no_ai {
        ModelHub::no_ai()
    } else {
        let config = load_config(options)?;
        ModelHub::build(&config, &options.overrides, &options.env)
            .map_err(|error| rejected(error.to_string()))?
    };
    let backend = AgentBackend::from_hub(hub);
    let shared_model = backend.shares_planner_model();
    let client = InProcessAgentClient::new(roles, backend, BudgetLimits::default());
    Ok(Arc::new(AgentOrchestrator::new(
        Agents::InProcess(client),
        options.no_ai,
        shared_model,
    )))
}

fn load_config(options: &RunOptions) -> Result<QaConfig, Stop> {
    let path = options
        .config
        .clone()
        .unwrap_or_else(|| PathBuf::from("qa.toml"));
    let text = std::fs::read_to_string(&path).map_err(|_| {
        rejected(format!(
            "No qa.toml at {}. Copy qa.toml.example to qa.toml, or run with --no-ai",
            path.display()
        ))
    })?;
    QaConfig::parse(&text).map_err(|error| rejected(error.to_string()))
}

/// One run's inputs, gathered so the steps can share them.
struct Run<'a> {
    options: &'a RunOptions,
    shared: &'a Shared,
    dir: &'a RunDir,
    doc: DocModel,
    target: Url,
    mode: RunMode,
    rules: RuleSet,
    guard: Guard,
    agents: Arc<AgentOrchestrator<Agents>>,
}

impl Run<'_> {
    /// Crawls, profiles, plans, runs every case and check, and decides every verdict.
    async fn work(&self, sidecar: &Sidecar) -> Result<(), Stop> {
        let limits = CrawlLimits {
            max_pages: self.options.max_pages,
            max_time: Duration::from_secs((self.options.max_seconds / 4).max(5)),
        };
        let crawled = crawl(sidecar, &self.target, limits)
            .await
            .map_err(|error| Stop::Failed(error.to_string()))?;
        let profile = build_profile(
            &self.doc.front.app_type,
            &self.doc.front.factors,
            &crawled.observed,
        );
        {
            let mut progress = lock(self.shared);
            progress.crawl.clone_from(&crawled.pages);
            progress.crawled = crawled_pages(&crawled);
            progress.profile = profile.clone();
        }
        save(self.shared, self.dir);

        let selected = self.rules.select(&profile, self.mode);
        let ids: BTreeSet<String> = selected.iter().map(|rule| rule.id.clone()).collect();
        let (functional, security) = self.plan(&crawled, &profile, &selected).await;
        let env = |name: &str| self.options.env.get(name);
        let cases = run_cases(sidecar, &functional, &security, self.mode, &env).await;
        self.record(cases, &ids);
        let checks = fixed_checks(sidecar, &self.target, &crawled, profile.tier).await;
        self.record(checks, &ids);
        let local = self.local_checks(sidecar).await;
        self.record(local, &ids);

        let used = self.guard.requests_used();
        let limit_note = if used > self.options.max_requests {
            Some("Request budget used up.".to_owned())
        } else if !crawled.complete {
            Some("Page or time limit reached before the whole site was crawled.".to_owned())
        } else {
            None
        };
        lock(self.shared).limit_note = limit_note;
        Ok(())
    }

    /// Asks both planners for cases. A failure means no AI cases, flagged on the report.
    async fn plan(
        &self,
        crawled: &CrawlResult,
        profile: &Profile,
        selected: &[&Rule],
    ) -> (Vec<FunctionalCase>, Vec<SecurityCase>) {
        let allowed: Vec<String> = {
            let mut hosts = self.doc.front.allowed_hosts.clone();
            hosts.extend(self.options.allow.iter().cloned());
            hosts
        };
        let map = crawl_map(crawled, &self.target);
        let rules = rule_summaries(selected);
        let functional_request = FunctionalPlanRequest {
            doc_raw: self.options.doc.clone(),
            doc: self.doc.clone(),
            profile: profile.clone(),
            mode: self.mode,
            allowed_hosts: allowed.clone(),
            crawl_map: map.clone(),
            rules: rules.clone(),
        };
        let security_request = SecurityPlanRequest {
            doc_raw: self.options.doc.clone(),
            doc: self.doc.clone(),
            profile: profile.clone(),
            mode: self.mode,
            base_url: clean_url(&self.target),
            allowed_hosts: allowed,
            is_staging: false,
            crawl_map: map,
            header_cookie_facts: header_cookie_facts(crawled),
            rules,
        };
        let both = async {
            tokio::join!(
                self.agents.plan_functional(&functional_request),
                self.agents.plan_security(&security_request)
            )
        };
        let Ok((functional, security)) =
            tokio::time::timeout(agent_limit(self.options), both).await
        else {
            eprintln!("qa: the planners ran out of time; going on with the built-in checks only");
            lock(self.shared).doc_incomplete |= !self.options.no_ai;
            return (Vec::new(), Vec::new());
        };
        let mut acks: (Option<DocAck>, Option<DocAck>) = (None, None);
        let mut failed = false;
        let functional_cases = match functional {
            Ok(FunctionalPlanOutcome::Accepted { plan, .. }) => {
                acks.0 = Some(plan.doc_ack);
                plan.cases
            }
            Ok(FunctionalPlanOutcome::DocCoverageIncomplete { cases, reasons, .. }) => {
                eprintln!(
                    "qa: the functional planner gave no usable plan: {}",
                    reasons.join("; ")
                );
                cases
            }
            Err(error) => {
                eprintln!("qa: the functional planner failed: {error}");
                failed = true;
                Vec::new()
            }
        };
        let security_cases = match security {
            Ok(SecurityPlanOutcome::Accepted { plan, .. }) => {
                acks.1 = Some(plan.doc_ack);
                plan.cases
            }
            Ok(SecurityPlanOutcome::DocCoverageIncomplete { cases, reasons, .. }) => {
                eprintln!(
                    "qa: the security planner gave no usable plan: {}",
                    reasons.join("; ")
                );
                cases
            }
            Err(error) => {
                eprintln!("qa: the security planner failed: {error}");
                failed = true;
                Vec::new()
            }
        };
        {
            let mut progress = lock(self.shared);
            progress.req_mapping = merge_req_coverage(acks.0.as_ref(), acks.1.as_ref());
            progress.doc_incomplete |= failed && !progress.no_ai;
        }
        (functional_cases, security_cases)
    }

    /// The dependency and secret checks on the project folder, when there is one.
    async fn local_checks(&self, sidecar: &Sidecar) -> Vec<Finding> {
        let Some(folder) = self.options.project_dir.clone() else {
            return Vec::new();
        };
        let mut findings = Vec::new();
        if let Some(proxy) = sidecar.proxy_addr() {
            findings.extend(check_dependencies(&folder, OSV_API, proxy).await);
        }
        let secrets = tokio::task::spawn_blocking(move || {
            check_secrets(&folder, default_gitleaks().as_deref(), GITLEAKS_SHA256)
        })
        .await
        .unwrap_or_default();
        findings.extend(secrets);
        findings
    }

    /// Turns findings into verdicts, keeps the ones for rules that apply, and saves.
    fn record(&self, findings: Vec<Finding>, selected: &BTreeSet<String>) {
        let known = known_ids(&self.doc.sections);
        let tier = lock(self.shared).profile.tier;
        let mut progress = lock(self.shared);
        for finding in findings {
            let applies = finding
                .rule_id
                .as_ref()
                .is_none_or(|id| selected.contains(id));
            if !applies {
                continue;
            }
            if matches!(
                finding.rule_id.as_deref(),
                Some("DEP-01" | "DEP-02" | "SEC-01")
            ) {
                progress
                    .local_summary
                    .push(format!("{}: {}", finding.case_id, finding.evidence));
            }
            progress
                .verdicts
                .push(decide(&finding, &self.rules, tier, &known));
        }
        drop(progress);
        save(self.shared, self.dir);
    }
}

/// Decides the final state, writes `run.json` and `report.html`, and says how it went.
async fn finish(
    options: &RunOptions,
    shared: &Shared,
    dir: &RunDir,
    outcome: Result<(), Stop>,
) -> RunResult {
    let (state, note) = match outcome {
        Ok(()) => match lock(shared).limit_note.clone() {
            Some(note) => (RunState::Incomplete, Some(note)),
            None => (RunState::Completed, None),
        },
        Err(Stop::Rejected(note)) => (RunState::Rejected, Some(note)),
        Err(Stop::Failed(note)) => (RunState::Failed, Some(note)),
        Err(Stop::Cancelled) => (
            RunState::Incomplete,
            Some("Stopped by the user (Ctrl+C).".to_owned()),
        ),
        Err(Stop::TimeLimit) => (
            RunState::Incomplete,
            Some(format!(
                "Time limit of {} seconds reached.",
                options.max_seconds
            )),
        ),
    };
    let stopped_early = matches!(note.as_deref(), Some(n) if n.starts_with("Stopped") || n.starts_with("Time limit"));
    {
        let mut progress = lock(shared);
        progress.state = state;
        progress.note.clone_from(&note);
        progress.sync_agents();
    }
    save(shared, dir);

    let use_agent = !options.no_ai
        && !stopped_early
        && matches!(state, RunState::Completed | RunState::Incomplete);
    let html = make_report(options, shared, dir, use_agent).await;
    if let Err(error) = std::fs::write(dir.report_html(), html) {
        eprintln!("qa: could not write report.html: {error}");
    }
    let (file, record) = {
        let mut progress = lock(shared);
        progress.sync_agents();
        (
            progress.file(&dir.id, Some(Timestamp::now().iso)),
            progress.record(&dir.id),
        )
    };
    if let Err(error) = write_run_file(dir, &file) {
        eprintln!("qa: could not save run.json: {error}");
    }
    RunResult {
        id: dir.id.clone(),
        dir: dir.path.clone(),
        state,
        note,
        overall: overall_status(&record),
    }
}

/// How long the planners, and later the report agent, may each take: a third of the run.
fn agent_limit(options: &RunOptions) -> Duration {
    Duration::from_secs((options.max_seconds / 3).max(2))
}

/// The report agent's page if it passes its checks, otherwise the one code writes.
async fn make_report(
    options: &RunOptions,
    shared: &Shared,
    dir: &RunDir,
    use_agent: bool,
) -> String {
    let (record, reqs, request, orchestrator) = {
        let progress = lock(shared);
        let request = progress.doc.clone().map(|doc| {
            let mut secrets = options.env.secret_values();
            for names in doc.front.test_accounts.values() {
                secrets.extend(names.0.iter().filter_map(|name| options.env.get(name)));
            }
            ReportRequest {
                doc_raw: options.doc.clone(),
                doc,
                run: progress.record(&dir.id),
                req_mapping: progress.req_mapping.clone(),
                pages: progress.crawled.clone(),
                local_checks_summary: progress.local_summary.clone(),
                model_usage: progress.models.clone(),
                rule_pack_hashes: progress.rule_hashes.clone(),
                role_pack_hashes: progress.role_hashes.clone(),
                secrets,
            }
        });
        let reqs = progress
            .doc
            .as_ref()
            .map(|d| d.reqs.clone())
            .unwrap_or_default();
        (
            progress.record(&dir.id),
            reqs,
            request,
            progress.orchestrator.clone(),
        )
    };
    if use_agent && let (Some(request), Some(orchestrator)) = (request, orchestrator) {
        match tokio::time::timeout(agent_limit(options), orchestrator.generate_report(&request))
            .await
        {
            Ok(Ok(ReportOutcome::Accepted { report, .. })) => return report.html_body,
            Ok(Ok(ReportOutcome::FallbackUsed { .. })) => {}
            Ok(Err(error)) => eprintln!("qa: the report agent failed: {error}"),
            Err(_) => eprintln!("qa: the report agent ran out of time"),
        }
    }
    lock(shared).report_fallback = true;
    fallback_report(&record, &reqs)
}
