//! The words every crate shares: tiers, test cases, verdicts and agent answers.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The only text `probe_reflect` may send. It shows whether a page escapes HTML and can't run code.
pub const HARMLESS_MARKER: &str = r#"qa<b>mk</b>"'"#;

// Strict providers (Groq, OpenAI) refuse a plan schema with a free-form map, a schema that
// accepts anything, an `anyOf` with a `null` branch, or a `format` on an integer. The helpers
// below ask the AI for the strict shape, and the readers still accept the old one.

/// One entry of a map, asked for as a list item.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Entry<V> {
    key: String,
    value: V,
}

/// Reads a map written as `{"k": v}` (recorded runs, YAML cases) or as `[{"key": "k", "value": v}]`.
fn map_or_entries<'de, D, V>(deserializer: D) -> Result<BTreeMap<String, V>, D::Error>
where
    D: Deserializer<'de>,
    V: DeserializeOwned,
{
    use serde::de::Error;
    match serde_json::Value::deserialize(deserializer)? {
        serde_json::Value::Array(items) => items
            .into_iter()
            .map(|item| {
                let entry: Entry<V> = serde_json::from_value(item).map_err(D::Error::custom)?;
                Ok((entry.key, entry.value))
            })
            .collect(),
        other => serde_json::from_value(other).map_err(D::Error::custom),
    }
}

/// Writes a map the way the schema asks for it, as a list of `key` and `value`.
fn entries<S, V>(map: &BTreeMap<String, V>, serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
    V: Serialize,
{
    #[derive(Serialize)]
    struct EntryRef<'a, V> {
        key: &'a String,
        value: &'a V,
    }
    serializer.collect_seq(map.iter().map(|(key, value)| EntryRef { key, value }))
}

/// Writes a body the way the schema asks for it, as JSON text.
#[allow(
    clippy::ref_option,
    reason = "serde's `serialize_with` passes `&Option`"
)]
fn body_text<S>(body: &Option<serde_json::Value>, serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    match body {
        None => serializer.serialize_none(),
        Some(serde_json::Value::String(text)) => serializer.serialize_str(text),
        Some(other) => serializer.serialize_str(&other.to_string()),
    }
}

/// A request body is asked for as JSON text. Text holding a JSON object or array becomes that
/// value; any other value stays as written.
fn body_value<'de, D>(deserializer: D) -> Result<Option<serde_json::Value>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.map(|value| match value {
        serde_json::Value::String(text) => match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(parsed @ (serde_json::Value::Object(_) | serde_json::Value::Array(_))) => parsed,
            _ => serde_json::Value::String(text),
        },
        other => other,
    }))
}

fn body_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({ "type": ["string", "null"], "description": "The body as JSON text, or null." })
}

/// An optional plain enum as one `enum` list that allows `null`, not an `anyOf` with `null`.
fn nullable_enum<T: JsonSchema>(generator: &mut SchemaGenerator) -> Schema {
    fn names(schema: &serde_json::Value, out: &mut Vec<serde_json::Value>) {
        if let Some(list) = schema.get("enum").and_then(serde_json::Value::as_array) {
            out.extend(list.iter().cloned());
        }
        if let Some(name) = schema.get("const") {
            out.push(name.clone());
        }
        for key in ["oneOf", "anyOf"] {
            for branch in schema
                .get(key)
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten()
            {
                names(branch, out);
            }
        }
    }
    let mut values = Vec::new();
    names(&T::json_schema(generator).to_value(), &mut values);
    values.push(serde_json::Value::Null);
    json_schema!({ "type": ["string", "null"], "enum": values })
}

fn page_auth_schema(generator: &mut SchemaGenerator) -> Schema {
    nullable_enum::<PageAuth>(generator)
}

fn request_auth_schema(generator: &mut SchemaGenerator) -> Schema {
    nullable_enum::<RequestAuth>(generator)
}

fn severity_schema(generator: &mut SchemaGenerator) -> Schema {
    nullable_enum::<Severity>(generator)
}

/// A count, without the `format` that strict providers refuse.
fn count_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({ "type": "integer", "minimum": 0 })
}

fn status_codes_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({ "type": "array", "items": { "type": "integer", "minimum": 0 } })
}

/// The files every agent must read before working.
pub const ROLE_FILES: [&str; 12] = [
    "TEAM_SOUL.md",
    "identity.md",
    "soul.md",
    "principles.md",
    "workflow.md",
    "methods.md",
    "playbooks.md",
    "tools.md",
    "examples.md",
    "evaluation_rules.md",
    "spec.md",
    "skill.md",
];

/// How strict a run is.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
pub enum Tier {
    /// Baseline.
    L1,
    /// Strict.
    L2,
    /// Critical.
    L3,
}

impl Tier {
    /// The lowest severity that fails a run at this tier.
    #[must_use]
    pub fn fail_threshold(self) -> Severity {
        match self {
            Self::L1 => Severity::Critical,
            Self::L2 => Severity::High,
            Self::L3 => Severity::Medium,
        }
    }

    /// True if a requirement of this priority must be covered.
    #[must_use]
    pub fn requires(self, priority: Priority) -> bool {
        match self {
            Self::L1 => priority == Priority::P0,
            Self::L2 => priority <= Priority::P1,
            Self::L3 => true,
        }
    }
}

/// How much a finding matters, lowest first.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "lowercase")]
#[expect(missing_docs, reason = "the names say it")]
pub enum Severity {
    Info,
    Low,
    Medium,
    High,
    Critical,
}

/// How important a requirement or case is. `P0` matters most.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[expect(missing_docs, reason = "the names say it")]
pub enum Priority {
    P0,
    P1,
    P2,
}

/// One of the product's three AI agents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum AgentKind {
    /// Plans `FT-` cases.
    Functional,
    /// Plans `ST-` cases.
    Security,
    /// Explains the results.
    Report,
}

impl AgentKind {
    /// Every agent, in the order they run.
    pub const ALL: [Self; 3] = [Self::Functional, Self::Security, Self::Report];
}

impl fmt::Display for AgentKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Functional => "functional",
            Self::Security => "security",
            Self::Report => "report",
        })
    }
}

/// What a run may do to the site.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum RunMode {
    /// Any request, to listed hosts.
    Full,
    /// `GET`, `HEAD` and `OPTIONS` only.
    Read,
}

/// The run modes a test case suits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
#[expect(missing_docs, reason = "the names say it")]
pub enum CaseMode {
    Full,
    Read,
    Both,
}

/// A kind of app. One app can be several.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[expect(missing_docs, reason = "the names say it")]
pub enum AppType {
    Static,
    Content,
    Saas,
    Shop,
    Api,
    Admin,
}

/// Something about the app that raises its risk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[expect(missing_docs, reason = "the names say it")]
pub enum Factor {
    Login,
    /// Personal data fields.
    Pii,
    Payments,
    FileUpload,
    UserContent,
    AdminArea,
    PublicApi,
    ThirdPartyScripts,
    MultiTenant,
}

/// What kind of app this is and how strictly to check it. `qa-rules` fills it in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[expect(missing_docs, reason = "the names say it")]
pub struct Profile {
    pub app_types: BTreeSet<AppType>,
    pub factors: BTreeSet<Factor>,
    pub score: u32,
    pub tier: Tier,
}

/// The role files loaded for one agent, with their hashes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RolePackManifest {
    /// Whose files these are.
    pub agent: AgentKind,
    /// File name to SHA-256. Holds every name in [`ROLE_FILES`].
    pub files: BTreeMap<String, String>,
    /// One hash for the whole pack. The agent must repeat it back.
    pub combined_sha256: String,
}

/// An agent's word that it read its role files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RoleAck {
    /// Must be the agent that was asked.
    pub agent: AgentKind,
    /// [`RolePackManifest::combined_sha256`], repeated back.
    pub role_pack_hash: String,
    /// Must hold every name in [`ROLE_FILES`].
    pub files_read: Vec<String>,
    /// Must be true.
    pub ready: bool,
}

/// An agent's proof that it read the whole test document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DocAck {
    /// The role pack hash, repeated back.
    pub role_pack_hash: String,
    /// The document hash, repeated back.
    pub doc_hash: String,
    /// One entry for every section.
    pub sections: Vec<SectionSummary>,
    /// Requirement ID to how it is covered. Asked for as a list of `key` and `value`.
    #[serde(deserialize_with = "map_or_entries", serialize_with = "entries")]
    #[schemars(with = "Vec<Entry<ReqCoverage>>")]
    pub map: BTreeMap<String, ReqCoverage>,
}

/// One section in the agent's own words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SectionSummary {
    /// `S1` to `S7`.
    pub id: String,
    /// 20 words or fewer.
    pub summary: String,
}

/// How a requirement is covered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReqCoverage {
    /// By these cases.
    TestIds(Vec<String>),
    /// By none, for this reason.
    NotTestable(String),
}

/// Why a case ID or case was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct InvalidCase(String);

/// A test case ID that is safe to use as a file name on Windows.
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(try_from = "String")]
pub struct CaseId(#[schemars(regex(pattern = r"^[A-Z0-9-]{1,64}$"))] String);

impl CaseId {
    /// The ID as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CaseId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for CaseId {
    type Error = InvalidCase;

    fn try_from(id: String) -> Result<Self, InvalidCase> {
        let allowed = |b: u8| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-';
        if id.is_empty() || id.len() > 64 || !id.bytes().all(allowed) {
            return Err(InvalidCase(format!(
                "case ID {id:?} must be 1 to 64 characters from A-Z, 0-9 and -"
            )));
        }
        let numbered_device = (id.starts_with("COM") || id.starts_with("LPT"))
            && id.len() == 4
            && id.ends_with(|c: char| c.is_ascii_digit());
        if numbered_device || ["CON", "PRN", "AUX", "NUL"].contains(&id.as_str()) {
            return Err(InvalidCase(format!(
                "case ID {id:?} is a reserved name on Windows"
            )));
        }
        Ok(Self(id))
    }
}

/// What `qa-core` needs to know about an agent's steps.
pub trait Step: Serialize + DeserializeOwned + JsonSchema {
    /// The agent that may use these steps.
    const AGENT: AgentKind;
    /// What this agent's case IDs start with.
    const ID_PREFIX: &'static str;

    /// True if the step can fail the case.
    fn is_assert(&self) -> bool;

    /// True if the step always needs full mode.
    fn writes(&self) -> bool;

    /// Something wrong with the step's values, if anything.
    fn problem(&self) -> Option<&'static str> {
        None
    }
}

/// A step the functional agent may plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "step", rename_all = "snake_case", deny_unknown_fields)]
#[expect(missing_docs, reason = "described in roles/functional/tools.md")]
pub enum FunctionalStep {
    Goto {
        target: String,
    },
    Click {
        target: String,
    },
    Fill {
        target: String,
        value: String,
    },
    Select {
        target: String,
        value: String,
    },
    AssertVisible {
        target: String,
    },
    AssertText {
        value: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<String>,
    },
    AssertUrl {
        value: String,
    },
    /// Braces, not a unit variant: serde ignores unknown fields on tagged unit variants.
    AssertNoConsoleErrors {},
}

impl Step for FunctionalStep {
    const AGENT: AgentKind = AgentKind::Functional;
    const ID_PREFIX: &'static str = "FT-";

    fn is_assert(&self) -> bool {
        matches!(
            self,
            Self::AssertVisible { .. }
                | Self::AssertText { .. }
                | Self::AssertUrl { .. }
                | Self::AssertNoConsoleErrors {}
        )
    }

    /// A click may or may not write, and only the browser finds out. The guard decides then.
    fn writes(&self) -> bool {
        false
    }
}

/// An HTTP method.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "UPPERCASE")]
#[expect(missing_docs, reason = "the names say it")]
pub enum Method {
    Get,
    Head,
    Options,
    Post,
    Put,
    Patch,
    Delete,
}

impl Method {
    /// True if read-only mode allows it.
    #[must_use]
    pub fn is_read_only(self) -> bool {
        matches!(self, Self::Get | Self::Head | Self::Options)
    }
}

/// Which login a page visit uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[expect(missing_docs, reason = "the names say it")]
pub enum PageAuth {
    Session,
    None,
}

/// Which login a request uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[expect(missing_docs, reason = "the names say it")]
pub enum RequestAuth {
    None,
    Session,
    /// The cookie saved before logging out.
    ReplayCapturedCookie,
}

/// A cookie's `SameSite` value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[expect(missing_docs, reason = "the names say it")]
pub enum SameSite {
    Lax,
    Strict,
    None,
}

/// A step the security agent may plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "step", rename_all = "snake_case", deny_unknown_fields)]
#[expect(missing_docs, reason = "described in roles/security/tools.md")]
pub enum SecurityStep {
    Goto {
        target: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(schema_with = "page_auth_schema")]
        auth: Option<PageAuth>,
    },
    Request {
        method: Method,
        target: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(schema_with = "request_auth_schema")]
        auth: Option<RequestAuth>,
        #[serde(
            default,
            skip_serializing_if = "BTreeMap::is_empty",
            deserialize_with = "map_or_entries",
            serialize_with = "entries"
        )]
        #[schemars(with = "Vec<Entry<String>>")]
        headers: BTreeMap<String, String>,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "body_value",
            serialize_with = "body_text"
        )]
        #[schemars(schema_with = "body_schema")]
        body: Option<serde_json::Value>,
    },
    CheckHeader {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        must_exist: Option<bool>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        must_not_contain: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        must_match: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        must_not_equal: Option<String>,
    },
    CheckCookie {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        http_only: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        secure: Option<bool>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        same_site: Vec<SameSite>,
    },
    ProbeReflect {
        target: String,
        field: String,
        marker: String,
    },
    AssertStatus {
        #[schemars(schema_with = "status_codes_schema")]
        expected: Vec<u16>,
    },
    AssertTextAbsent {
        values: Vec<String>,
    },
}

impl Step for SecurityStep {
    const AGENT: AgentKind = AgentKind::Security;
    const ID_PREFIX: &'static str = "ST-";

    fn is_assert(&self) -> bool {
        matches!(
            self,
            Self::CheckHeader { .. }
                | Self::CheckCookie { .. }
                | Self::AssertStatus { .. }
                | Self::AssertTextAbsent { .. }
        )
    }

    fn writes(&self) -> bool {
        match self {
            Self::Request { method, .. } => !method.is_read_only(),
            Self::ProbeReflect { .. } => true,
            _ => false,
        }
    }

    /// Also refuses checks that name nothing to check, because those could never fail.
    fn problem(&self) -> Option<&'static str> {
        match self {
            Self::ProbeReflect { marker, .. } if marker != HARMLESS_MARKER => {
                Some("probe_reflect may only send the harmless marker")
            }
            Self::CheckHeader {
                must_exist: None,
                must_match: None,
                must_not_equal: None,
                must_not_contain,
                ..
            } if must_not_contain.is_empty() => Some("check_header has nothing to check"),
            Self::CheckCookie {
                http_only: None,
                secure: None,
                same_site,
                ..
            } if same_site.is_empty() => Some("check_cookie has nothing to check"),
            Self::AssertStatus { expected } if expected.is_empty() => {
                Some("assert_status lists no status")
            }
            Self::AssertTextAbsent { values }
                if values.is_empty() || values.iter().any(String::is_empty) =>
            {
                Some("assert_text_absent needs non-empty text")
            }
            _ => None,
        }
    }
}

/// One planned or hand-written test. Call [`TestCase::validate`] before running it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, bound = "S: Step")]
pub struct TestCase<S: Step> {
    /// For example `FT-LOGIN-01`.
    pub id: CaseId,
    /// Must be the agent these steps belong to.
    pub agent: AgentKind,
    /// The requirement or rule this case comes from.
    pub source: String,
    /// How important the case is.
    pub priority: Priority,
    /// The run modes it suits.
    pub mode: CaseMode,
    /// What to do, in order. At least one must be an assert.
    pub steps: Vec<S>,
}

/// An `FT-` case.
pub type FunctionalCase = TestCase<FunctionalStep>;
/// An `ST-` case.
pub type SecurityCase = TestCase<SecurityStep>;

impl<S: Step> TestCase<S> {
    /// Checks the rules that JSON parsing alone can't.
    ///
    /// # Errors
    /// Says what is wrong with the case.
    pub fn validate(&self) -> Result<(), InvalidCase> {
        let fail = |message: &str| Err(InvalidCase(format!("{}: {message}", self.id)));
        if self.agent != S::AGENT {
            return fail("belongs to a different agent");
        }
        if self
            .id
            .as_str()
            .strip_prefix(S::ID_PREFIX)
            .is_none_or(str::is_empty)
        {
            return fail(&format!(
                "the ID must start with {} and a name",
                S::ID_PREFIX
            ));
        }
        if self.source.trim().is_empty() {
            return fail("source is empty");
        }
        if let Some(problem) = self.steps.iter().find_map(Step::problem) {
            return fail(problem);
        }
        if !self.steps.iter().any(Step::is_assert) {
            return fail("needs at least one assert");
        }
        if self.mode != CaseMode::Full && self.steps.iter().any(Step::writes) {
            return fail("writes to the site, so its mode must be full");
        }
        Ok(())
    }
}

/// How a case ended.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
#[expect(missing_docs, reason = "the names say it")]
pub enum VerdictStatus {
    Pass,
    Fail,
    Blocked,
    Skipped,
    NeedsReview,
    /// Failed, but the owner already listed it as a known bug.
    Known,
}

/// The result of one case. Only code creates these, never an agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verdict {
    /// The case this is about.
    pub case_id: CaseId,
    /// How it ended.
    pub status: VerdictStatus,
    /// The rule or requirement that decided it.
    pub rule_id: Option<String>,
    /// How much it matters.
    pub severity: Option<Severity>,
    /// What was seen.
    pub evidence: String,
}

/// Where a run is, or how it ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[expect(missing_docs, reason = "the names say it")]
pub enum RunState {
    Running,
    Completed,
    Incomplete,
    Rejected,
    Failed,
}

/// A request the guard refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[expect(missing_docs, reason = "the names say it")]
pub struct BlockedRequest {
    pub host: String,
    pub url: String,
    pub method: String,
    /// `filter` or `proxy`.
    pub layer: String,
    pub reason: String,
}

/// The parts of `run.json` that a report is checked against. `qa-server` writes the full file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[expect(missing_docs, reason = "the names say it")]
pub struct RunRecord {
    pub run_id: String,
    pub doc_hash: String,
    pub state: RunState,
    pub profile: Profile,
    pub verdicts: Vec<Verdict>,
    pub blocked_hosts: Vec<BlockedRequest>,
    pub pages_crawled: usize,
    pub doc_coverage_incomplete: bool,
    pub custom_roles: bool,
    pub custom_rules: bool,
}

/// The report agent's proof that it read the results.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReportAck {
    /// The role pack hash, repeated back.
    pub role_pack_hash: String,
    /// The run ID, repeated back.
    pub run_id: String,
    /// The document hash, repeated back.
    pub doc_hash: String,
    /// How many verdicts the run has.
    #[schemars(schema_with = "count_schema")]
    pub verdict_count: usize,
    /// Every case ID in the run, once each.
    pub cited_case_ids: Vec<String>,
    /// Must be true.
    pub self_eval_passed: bool,
}

/// The outcome of a run in one word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[expect(missing_docs, reason = "the names say it")]
pub enum OverallStatus {
    Passed,
    FailedTierThreshold,
    Incomplete,
    Rejected,
    Failed,
}

/// A warning shown at the top of the report.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[expect(missing_docs, reason = "the names say it")]
pub enum Banner {
    #[serde(rename = "INCOMPLETE")]
    Incomplete,
    #[serde(rename = "DOC COVERAGE INCOMPLETE")]
    DocCoverageIncomplete,
    #[serde(rename = "CUSTOM ROLES")]
    CustomRoles,
    #[serde(rename = "CUSTOM RULES")]
    CustomRules,
    #[serde(rename = "REJECTED")]
    Rejected,
    #[serde(rename = "FAILED")]
    Failed,
}

impl Banner {
    /// The text shown in the report.
    #[must_use]
    pub fn text(self) -> &'static str {
        match self {
            Self::Incomplete => "INCOMPLETE",
            Self::DocCoverageIncomplete => "DOC COVERAGE INCOMPLETE",
            Self::CustomRoles => "CUSTOM ROLES",
            Self::CustomRules => "CUSTOM RULES",
            Self::Rejected => "REJECTED",
            Self::Failed => "FAILED",
        }
    }
}

/// How many cases ended each way.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[expect(missing_docs, reason = "the names say it")]
pub struct StatusCounts {
    #[schemars(schema_with = "count_schema")]
    pub pass: usize,
    #[schemars(schema_with = "count_schema")]
    pub fail: usize,
    #[schemars(schema_with = "count_schema")]
    pub known: usize,
    #[schemars(schema_with = "count_schema")]
    pub needs_review: usize,
    #[schemars(schema_with = "count_schema")]
    pub blocked: usize,
    #[schemars(schema_with = "count_schema")]
    pub skipped: usize,
}

/// How many findings have each severity. Passed and skipped cases don't count.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[expect(missing_docs, reason = "the names say it")]
pub struct SeverityCounts {
    #[schemars(schema_with = "count_schema")]
    pub critical: usize,
    #[schemars(schema_with = "count_schema")]
    pub high: usize,
    #[schemars(schema_with = "count_schema")]
    pub medium: usize,
    #[schemars(schema_with = "count_schema")]
    pub low: usize,
    #[schemars(schema_with = "count_schema")]
    pub info: usize,
}

/// The top of the report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[expect(missing_docs, reason = "described in roles/report/spec.md")]
pub struct ReportSummary {
    pub overall_status: OverallStatus,
    pub tier: Tier,
    pub tier_fail_threshold: Severity,
    pub headline: String,
    pub counts: StatusCounts,
    pub severity_counts: SeverityCounts,
    pub banners: Vec<Banner>,
    #[schemars(schema_with = "count_schema")]
    pub pages_crawled: usize,
    #[schemars(schema_with = "count_schema")]
    pub blocked_requests: usize,
}

/// How a requirement came out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[expect(missing_docs, reason = "the names say it")]
pub enum CoverageStatus {
    Pass,
    Fail,
    Blocked,
    Skipped,
    NeedsReview,
    Known,
    NotTestable,
}

/// One requirement in the report's coverage table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[expect(missing_docs, reason = "described in roles/report/spec.md")]
pub struct CoverageRow {
    pub req_id: String,
    pub priority: Priority,
    pub description: String,
    pub case_ids: Vec<String>,
    pub status: CoverageStatus,
    pub note: String,
}

/// One explained result. Status, severity and rule must match the verdict exactly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[expect(missing_docs, reason = "described in roles/report/spec.md")]
pub struct ReportFinding {
    pub case_id: String,
    pub status: VerdictStatus,
    #[schemars(schema_with = "severity_schema")]
    pub severity: Option<Severity>,
    pub rule_id: Option<String>,
    pub title: String,
    pub explanation: String,
    pub evidence: String,
    pub fix: String,
}

/// A host the guard blocked, with advice for the owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[expect(missing_docs, reason = "described in roles/report/spec.md")]
pub struct BlockedHost {
    pub host: String,
    pub method: String,
    pub layer: String,
    #[schemars(schema_with = "count_schema")]
    pub count: usize,
    pub reason: String,
    pub guidance: String,
}

/// Everything the report agent returns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[expect(missing_docs, reason = "described in roles/report/spec.md")]
pub struct ReportOutput {
    pub role_ack: RoleAck,
    pub ack: ReportAck,
    pub summary: ReportSummary,
    pub coverage_matrix: Vec<CoverageRow>,
    pub findings: Vec<ReportFinding>,
    pub blocked_hosts: Vec<BlockedHost>,
    pub not_checked: Vec<String>,
    pub html_body: String,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn functional(steps: &serde_json::Value) -> serde_json::Result<FunctionalCase> {
        serde_json::from_value(json!({
            "id": "FT-A-01", "agent": "functional", "source": "FR-01",
            "priority": "P0", "mode": "both", "steps": steps,
        }))
    }

    fn security(mode: &str, steps: &serde_json::Value) -> SecurityCase {
        serde_json::from_value(json!({
            "id": "ST-A-01", "agent": "security", "source": "SR-01",
            "priority": "P0", "mode": mode, "steps": steps,
        }))
        .unwrap()
    }

    /// Every fenced JSON block in a role file.
    fn json_blocks(markdown: &str) -> Vec<serde_json::Value> {
        let markdown = markdown.replace("\r\n", "\n");
        let blocks: Vec<_> = markdown
            .split("```json\n")
            .skip(1)
            .map(|rest| serde_json::from_str(rest.split("```").next().unwrap()).unwrap())
            .collect();
        blocks
    }

    #[test]
    fn c4_1_every_example_the_agents_learn_from_is_valid() {
        fn check<S: Step>(markdown: &str) -> usize {
            let blocks = json_blocks(markdown);
            let acks = &blocks[0];
            serde_json::from_value::<RoleAck>(acks["role_ack"].clone()).unwrap();
            serde_json::from_value::<DocAck>(acks["doc_ack"].clone()).unwrap();
            for block in &blocks[1..] {
                let case: TestCase<S> = serde_json::from_value(block.clone()).unwrap();
                case.validate().unwrap();
                assert_eq!(&serde_json::to_value(&case).unwrap(), block, "round trip");
            }
            blocks.len() - 1
        }
        assert_eq!(
            check::<FunctionalStep>(include_str!("../../qa-agents/roles/functional/examples.md")),
            7
        );
        assert_eq!(
            check::<SecurityStep>(include_str!("../../qa-agents/roles/security/examples.md")),
            9
        );
    }

    #[test]
    fn c4_2_steps_from_the_other_agent_or_nobody_are_refused() {
        for step in [
            json!({"step": "request", "method": "GET", "target": "/"}),
            json!({"step": "run_axe", "target": "/"}),
            json!({"step": "goto", "target": "/", "extra": 1}),
            json!({"step": "assert_no_console_errors", "extra": 1}),
            json!({"step": "fill", "target": "label=Email"}),
        ] {
            assert!(functional(&json!([step])).is_err(), "accepted {step}");
        }
    }

    #[test]
    fn c4_3_case_ids_are_safe_file_names() {
        let ok = |id: &str| CaseId::try_from(id.to_owned()).is_ok();
        for id in ["FT-LOGIN-01", "FT-CON", "COM-01", "COM10", &"A".repeat(64)] {
            assert!(ok(id), "refused {id}");
        }
        let bad = [
            "",
            "ft-1",
            "FT_1",
            "../X",
            "A.B",
            "FT 1",
            "É",
            &"A".repeat(65),
        ];
        for id in bad
            .into_iter()
            .chain(["CON", "PRN", "AUX", "NUL", "COM1", "LPT9"])
        {
            assert!(!ok(id), "accepted {id}");
        }
        assert!(serde_json::from_value::<CaseId>(json!("../../evil")).is_err());
    }

    #[test]
    fn c4_4_a_case_needs_an_assert() {
        assert!(functional(&json!([])).unwrap().validate().is_err());
        assert!(
            functional(&json!([{"step": "goto", "target": "/"}]))
                .unwrap()
                .validate()
                .is_err()
        );
        let probe = json!([
            {"step": "probe_reflect", "target": "/", "field": "t", "marker": HARMLESS_MARKER}
        ]);
        assert!(security("full", &probe).validate().is_err());
    }

    #[test]
    fn c4_4_an_assert_that_checks_nothing_does_not_count() {
        for step in [
            json!({"step": "assert_status", "expected": []}),
            json!({"step": "assert_text_absent", "values": []}),
            json!({"step": "check_header", "name": "x"}),
            json!({"step": "check_cookie", "name": "x"}),
        ] {
            assert!(
                security("both", &json!([step])).validate().is_err(),
                "accepted {step}"
            );
        }
    }

    #[test]
    fn c4_5_security_writes_need_full_mode_and_the_harmless_marker() {
        let assert = json!({"step": "assert_status", "expected": [200]});
        for method in ["POST", "PUT", "PATCH", "DELETE"] {
            let steps = json!([{"step": "request", "method": method, "target": "/"}, assert]);
            assert!(security("both", &steps).validate().is_err(), "{method}");
            assert!(security("read", &steps).validate().is_err(), "{method}");
            assert!(security("full", &steps).validate().is_ok(), "{method}");
        }
        let get = json!([{"step": "request", "method": "GET", "target": "/"}, assert]);
        assert!(security("both", &get).validate().is_ok());

        let probe = |marker: &str| json!([{"step": "probe_reflect", "target": "/", "field": "t", "marker": marker}, assert]);
        assert!(security("full", &probe(HARMLESS_MARKER)).validate().is_ok());
        assert!(
            security("both", &probe(HARMLESS_MARKER))
                .validate()
                .is_err()
        );
        assert!(
            security("full", &probe("<script>alert(1)</script>"))
                .validate()
                .is_err()
        );
    }

    #[test]
    fn the_id_and_agent_must_match_the_steps() {
        let mut case = functional(&json!([{"step": "assert_url", "value": "/"}])).unwrap();
        assert!(case.validate().is_ok());
        for id in ["ST-A-01", "FT-", "LOGIN"] {
            case.id = CaseId::try_from(id.to_owned()).unwrap();
            assert!(case.validate().is_err(), "accepted {id}");
        }
        case.id = CaseId::try_from("FT-A".to_owned()).unwrap();
        case.agent = AgentKind::Security;
        assert!(case.validate().is_err());
    }

    #[test]
    fn answers_have_a_json_schema() {
        for schema in [
            schemars::schema_for!(FunctionalCase),
            schemars::schema_for!(SecurityCase),
            schemars::schema_for!(ReportOutput),
        ] {
            assert!(
                serde_json::to_string(&schema)
                    .unwrap()
                    .contains("properties")
            );
        }
    }
}
