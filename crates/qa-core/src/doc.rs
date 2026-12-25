//! `qa-doc.md`: normalize, hash, parse and lint. `qa lint-doc` prints what [`parse`] returns.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::LazyLock;

use regex::{Captures, Regex};
use serde::de::value::StringDeserializer;
use serde::de::{DeserializeOwned, Error as _, IntoDeserializer};
use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};

use crate::secrets::{has_secret_literal, is_env_name};
use crate::types::{AppType, Factor, Priority, RunMode};

/// The longest document allowed, in estimated tokens.
pub const MAX_DOC_TOKENS: usize = 8_000;

/// The sections every document has, in order. They become `S1` to `S7`.
pub const SECTIONS: [&str; 7] = [
    "Overview",
    "Routes",
    "Functional requirements",
    "Security requirements",
    "Data rules",
    "Outside services",
    "Out of scope and known bugs",
];

/// A parsed test document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocModel {
    /// SHA-256 of the normalized document, in lowercase hex.
    pub hash: String,
    /// The settings at the top.
    pub front: FrontMatter,
    /// `S1` to `S7`.
    pub sections: Vec<Section>,
    /// Every requirement, in document order.
    pub reqs: Vec<Requirement>,
}

/// The settings between the two `---` lines.
///
/// Lists can be YAML lists or `a, b` text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrontMatter {
    /// The app's name.
    pub app: String,
    /// The app version being tested.
    pub version: String,
    /// Where testing starts.
    pub base_url: String,
    /// What the run may do.
    pub mode: RunMode,
    /// The app types the owner declares.
    #[serde(deserialize_with = "list")]
    pub app_type: Vec<AppType>,
    /// The risk factors the owner declares.
    #[serde(default, deserialize_with = "list")]
    pub factors: Vec<Factor>,
    /// The hosts the app needs. This gives no permission by itself; the guard decides.
    #[serde(default, deserialize_with = "list")]
    pub allowed_hosts: Vec<String>,
    /// Role to environment variable names. Never values.
    #[serde(default)]
    pub test_accounts: BTreeMap<String, EnvNames>,
}

/// Names of environment variables.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EnvNames(#[serde(deserialize_with = "list")] pub Vec<String>);

/// One section of the document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Section {
    /// `S1` to `S7`.
    pub id: String,
    /// One of [`SECTIONS`].
    pub title: String,
    /// Everything under the heading.
    pub text: String,
}

/// What a requirement is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReqKind {
    /// Functional.
    #[serde(rename = "FR")]
    Functional,
    /// Security.
    #[serde(rename = "SR")]
    Security,
    /// Data rule.
    #[serde(rename = "DR")]
    Data,
}

impl ReqKind {
    fn from_id(id: &str) -> Self {
        match id.as_bytes().first() {
            Some(b'F') => Self::Functional,
            Some(b'S') => Self::Security,
            _ => Self::Data,
        }
    }

    /// The position in [`SECTIONS`] where these requirements belong.
    fn home(self) -> usize {
        match self {
            Self::Functional => 2,
            Self::Security => 3,
            Self::Data => 4,
        }
    }
}

/// One thing the owner wants tested.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Requirement {
    /// For example `FR-01`.
    pub id: String,
    /// From the ID's prefix.
    pub kind: ReqKind,
    /// How important it is.
    pub priority: Priority,
    /// What must be true.
    pub text: String,
}

/// One thing to fix in the document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// 1-based line number.
    pub line: usize,
    /// What is wrong and what to do.
    pub message: String,
}

/// Everything wrong with a document.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub struct DocError(pub Vec<Problem>);

impl fmt::Display for DocError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, problem) in self.0.iter().enumerate() {
            let newline = if i == 0 { "" } else { "\n" };
            write!(f, "{newline}line {}: {}", problem.line, problem.message)?;
        }
        Ok(())
    }
}

/// Reads a list written either as a YAML list or as `a, b`.
fn list<'de, D: Deserializer<'de>, T: DeserializeOwned>(input: D) -> Result<Vec<T>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged, expecting = "expected a list, or text like `a, b`")]
    enum Raw {
        Text(String),
        List(Vec<String>),
    }
    let items = match Raw::deserialize(input)? {
        Raw::Text(text) => text.split(',').map(str::to_owned).collect(),
        Raw::List(items) => items,
    };
    items
        .iter()
        .map(|item| item.trim())
        .filter(|item| !item.is_empty())
        .map(|item| {
            let item: StringDeserializer<D::Error> = item.to_owned().into_deserializer();
            T::deserialize(item).map_err(D::Error::custom)
        })
        .collect()
}

/// Removes a leading UTF-8 BOM and turns CRLF into LF, so Windows and Linux copies hash the same.
#[must_use]
pub fn normalize(text: &str) -> String {
    text.strip_prefix('\u{feff}')
        .unwrap_or(text)
        .replace("\r\n", "\n")
}

/// SHA-256 in lowercase hex.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    use fmt::Write as _;
    Sha256::digest(bytes)
        .iter()
        .fold(String::with_capacity(64), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}"); // writing to a String can't fail
            hex
        })
}

// ponytail: bytes / 4, because the real count depends on the provider's tokenizer.
// Swap in a tokenizer if real documents near the limit get misjudged.
fn estimated_tokens(text: &str) -> usize {
    text.len().div_ceil(4)
}

/// `- **FR-01** [P0] Given ...`
static REQUIREMENT: LazyLock<Regex> = LazyLock::new(|| {
    crate::pattern(
        r"^\s*(?:[-*+]\s+|\d+[.)]\s+)?[*_`]*(?P<id>(?:FR|SR|DR)-\d+)[*_`]*:?\s*[*_`]*\[(?P<priority>P[0-2])\][*_`]*:?\s+(?P<text>\S.*)$",
    )
});

/// A line whose first word is a requirement ID, well formed or not.
static REQUIREMENT_LIKE: LazyLock<Regex> =
    LazyLock::new(|| crate::pattern(r"(?i)^[^a-z]*(?:FR|SR|DR)-"));

/// `Given ... when ... then ...`
static GIVEN_WHEN_THEN: LazyLock<Regex> =
    LazyLock::new(|| crate::pattern(r"(?i)\bgiven\b.*\bwhen\b.*\bthen\b"));

/// The number in `## 3. Functional requirements`.
static HEADING_NUMBER: LazyLock<Regex> = LazyLock::new(|| crate::pattern(r"^\d+[.)]\s*"));

/// Parses and checks a test document.
///
/// # Errors
/// Lists every problem found, with line numbers. Secrets are never repeated in a message.
pub fn parse(bytes: &[u8]) -> Result<DocModel, DocError> {
    let one = |line, message: String| DocError(vec![Problem { line, message }]);
    let raw =
        std::str::from_utf8(bytes).map_err(|_| one(1, "the file is not UTF-8 text".into()))?;
    let text = normalize(raw);

    let tokens = estimated_tokens(&text);
    if tokens > MAX_DOC_TOKENS {
        return Err(one(
            1,
            format!(
                "too long: about {tokens} tokens, and the limit is {MAX_DOC_TOKENS}. Shorten it"
            ),
        ));
    }

    let lines: Vec<&str> = text.lines().collect();
    // First and alone, so no later message can quote a line that holds a secret.
    let secrets: Vec<Problem> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| has_secret_literal(line))
        .map(|(i, _)| Problem {
            line: i + 1,
            message: "looks like a secret. Write ${ENV_NAME} instead".into(),
        })
        .collect();
    if !secrets.is_empty() {
        return Err(DocError(secrets));
    }

    let mut problems = Vec::new();
    let (front, body_start) = parse_front(&lines, &mut problems);
    let (sections, reqs) = parse_body(&lines, body_start, &mut problems);
    match front {
        Some(front) if problems.is_empty() => Ok(DocModel {
            hash: sha256_hex(text.as_bytes()),
            front,
            sections,
            reqs,
        }),
        _ => {
            problems.sort_by_key(|problem| problem.line);
            Err(DocError(problems))
        }
    }
}

/// Returns the front matter, if usable, and the index of the first line after it.
fn parse_front(lines: &[&str], problems: &mut Vec<Problem>) -> (Option<FrontMatter>, usize) {
    let mut report = |line, message: String| problems.push(Problem { line, message });
    let end = lines
        .iter()
        .skip(1)
        .position(|line| line.trim_end() == "---")
        .map(|i| i + 1);
    let (Some("---"), Some(end)) = (lines.first().map(|line| line.trim_end()), end) else {
        report(
            1,
            "the document must start with settings between two `---` lines".into(),
        );
        return (None, 0);
    };
    let front: FrontMatter = match serde_yaml_ng::from_str(&lines[1..end].join("\n")) {
        Ok(front) => front,
        Err(error) => {
            let line = error.location().map_or(1, |at| at.line() + 1);
            report(line, format!("settings: {error}"));
            return (None, end + 1);
        }
    };

    let line_of = |key: &str| {
        lines[..end]
            .iter()
            .position(|line| line.trim_start().starts_with(key))
            .unwrap_or(0)
            + 1
    };
    for (key, value) in [("app", &front.app), ("version", &front.version)] {
        if value.trim().is_empty() {
            report(line_of(&format!("{key}:")), format!("{key} is empty"));
        }
    }
    if !["http://", "https://"]
        .iter()
        .any(|scheme| front.base_url.starts_with(scheme))
    {
        report(
            line_of("base_url:"),
            "base_url must start with http:// or https://".into(),
        );
    }
    if front.app_type.is_empty() {
        report(
            line_of("app_type:"),
            "app_type needs at least one type".into(),
        );
    }
    for (role, EnvNames(names)) in &front.test_accounts {
        if names.is_empty() || !names.iter().all(|name| is_env_name(name)) {
            // Don't repeat the value: it may be a real password.
            let message = format!(
                "test_accounts.{role} must list environment variable names like TEST_USER_EMAIL"
            );
            report(line_of(&format!("{role}:")), message);
        }
    }
    (Some(front), end + 1)
}

fn parse_body(
    lines: &[&str],
    start: usize,
    problems: &mut Vec<Problem>,
) -> (Vec<Section>, Vec<Requirement>) {
    let mut report = |line, message: String| problems.push(Problem { line, message });
    let mut sections: Vec<Section> = Vec::new();
    let mut headings: Vec<(usize, String)> = Vec::new();
    let mut reqs: Vec<Requirement> = Vec::new();
    // Requirements written outside their own section, checked once all real ones are known.
    let mut strays: Vec<(usize, String)> = Vec::new();
    // The section we are in, as a position in SECTIONS.
    let mut current: Option<usize> = None;
    let mut fence: Option<&str> = None;

    for (i, line) in lines.iter().enumerate().skip(start) {
        let number = i + 1;
        let trimmed = line.trim_start();
        let marker = ["```", "~~~"]
            .into_iter()
            .find(|marker| trimmed.starts_with(marker));
        match (fence, marker) {
            (None, Some(marker)) => fence = Some(marker),
            (Some(open), Some(marker)) if open == marker => fence = None,
            _ => {}
        }
        let in_code = fence.is_some() || marker.is_some();

        if let Some(heading) = line.strip_prefix("## ").filter(|_| !in_code) {
            let title = heading.trim().trim_end_matches('#').trim_end();
            let title = HEADING_NUMBER
                .replace(title, "")
                .trim_end_matches('.')
                .to_owned();
            current = SECTIONS
                .iter()
                .position(|name| name.eq_ignore_ascii_case(&title));
            sections.push(Section {
                id: format!("S{}", sections.len() + 1),
                title: current.map_or_else(|| title.clone(), |at| SECTIONS[at].to_owned()),
                text: String::new(),
            });
            headings.push((number, title));
            continue;
        }
        if let Some(section) = sections.last_mut() {
            section.text.push_str(line);
            section.text.push('\n');
        }
        if in_code || !REQUIREMENT_LIKE.is_match(line) {
            continue;
        }

        let found = REQUIREMENT.captures(line);
        let Some(home) = current.filter(|at| (2..=4).contains(at)) else {
            // Elsewhere ("known bugs: FR-03 ...") an ID is usually a reference.
            strays.extend(found.map(|found| (number, found["id"].to_owned())));
            continue;
        };
        let Some(found) = found else {
            report(
                number,
                "write requirements as `- FR-01 [P0] text`, with P0, P1 or P2".into(),
            );
            continue;
        };
        let req = requirement(&found);
        for message in requirement_problems(&req, home, &reqs) {
            report(number, message);
        }
        reqs.push(req);
    }

    if fence.is_some() {
        report(lines.len(), "a code block is never closed".into());
    }
    let defined: BTreeSet<&str> = reqs.iter().map(|req| req.id.as_str()).collect();
    for (number, id) in strays
        .iter()
        .filter(|(_, id)| !defined.contains(id.as_str()))
    {
        let home = SECTIONS[ReqKind::from_id(id).home()];
        report(
            *number,
            format!("{id} is not under \"{home}\", so it would be ignored"),
        );
    }

    problems.extend(section_problem(&headings, lines.len().max(1)));
    (sections, reqs)
}

fn requirement(found: &Captures<'_>) -> Requirement {
    let id = found["id"].to_owned();
    Requirement {
        kind: ReqKind::from_id(&id),
        id,
        priority: match &found["priority"] {
            "P0" => Priority::P0,
            "P1" => Priority::P1,
            _ => Priority::P2,
        },
        text: found["text"].trim().to_owned(),
    }
}

/// What is wrong with `req`, found in section `home` after the requirements in `earlier`.
fn requirement_problems(req: &Requirement, home: usize, earlier: &[Requirement]) -> Vec<String> {
    let id = &req.id;
    let own = req.kind.home();
    let vague = req.kind == ReqKind::Functional && !GIVEN_WHEN_THEN.is_match(&req.text);
    [
        (
            own != home,
            format!("{id} belongs under \"{}\"", SECTIONS[own]),
        ),
        (
            earlier.iter().any(|other| other.id == *id),
            format!("{id} is used twice"),
        ),
        (
            vague,
            format!("{id} must say Given ..., when ..., then ..."),
        ),
    ]
    .into_iter()
    .filter_map(|(wrong, message)| wrong.then_some(message))
    .collect()
}

/// The first heading that is wrong. The ones after it would only repeat the news.
fn section_problem(headings: &[(usize, String)], last_line: usize) -> Option<Problem> {
    let wrong = (0..SECTIONS.len().max(headings.len())).find(|&at| {
        let title = headings.get(at).map(|(_, title)| title.as_str());
        !SECTIONS
            .get(at)
            .zip(title)
            .is_some_and(|(want, got)| want.eq_ignore_ascii_case(got))
    })?;
    Some(Problem {
        line: headings.get(wrong).map_or(last_line, |(line, _)| *line),
        message: SECTIONS.get(wrong).map_or_else(
            || format!("extra section. The {} sections are enough", SECTIONS.len()),
            |want| format!("section {} must be `## {want}`", wrong + 1),
        ),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const DOC: &str = r#"---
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
- **FR-02** [P2] Given a note, when it is deleted, then it is gone.

## 4. Security requirements
- SR-01 [P0] /dashboard and /api/notes need a login.

## 5. Data rules
- DR-01 [P1] Note title is 1 to 120 characters.

## 6. Outside services
```
## not a heading
FR-99 [P0] not a requirement
```
Supabase, for storage.

## 7. Out of scope and known bugs
- FR-02: deleting twice shows an error.
"#;

    fn problems(doc: &str) -> String {
        parse(doc.as_bytes()).unwrap_err().to_string()
    }

    fn line_of(doc: &str, text: &str) -> usize {
        doc.lines().position(|line| line.contains(text)).unwrap() + 1
    }

    #[test]
    fn parses_a_good_document() {
        let doc = parse(DOC.as_bytes()).unwrap();
        assert_eq!(doc.front.version, "1.10", "not read as the number 1.1");
        assert_eq!(doc.front.factors, [Factor::Login, Factor::Pii]);
        assert_eq!(doc.front.allowed_hosts, ["localhost:3000", "*.supabase.co"]);
        assert_eq!(
            doc.front.test_accounts["user"].0,
            ["TEST_USER_EMAIL", "TEST_USER_PASS"]
        );
        let titles: Vec<_> = doc
            .sections
            .iter()
            .map(|section| section.title.as_str())
            .collect();
        assert_eq!(titles, SECTIONS);
        assert_eq!(doc.sections[6].id, "S7");
        assert!(doc.sections[5].text.contains("## not a heading"));
        let reqs: Vec<_> = doc
            .reqs
            .iter()
            .map(|req| (req.id.as_str(), req.priority))
            .collect();
        assert_eq!(
            reqs,
            [
                ("FR-01", Priority::P0),
                ("FR-02", Priority::P2),
                ("SR-01", Priority::P0),
                ("DR-01", Priority::P1),
            ]
        );
        assert_eq!(doc.reqs[2].kind, ReqKind::Security);
        assert_eq!(doc.reqs[3].text, "Note title is 1 to 120 characters.");
    }

    #[test]
    fn c2_1_a_windows_copy_has_the_same_hash() {
        let unix = parse(DOC.as_bytes()).unwrap();
        let windows = format!("\u{feff}{}", DOC.replace('\n', "\r\n"));
        assert_ne!(windows.as_bytes(), DOC.as_bytes());
        assert_eq!(parse(windows.as_bytes()).unwrap(), unix);
        assert_eq!(unix.hash.len(), 64);
        assert_ne!(
            parse(DOC.replace("120", "121").as_bytes()).unwrap().hash,
            unix.hash
        );
        // The published SHA-256 of "abc".
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn c2_2_sections_must_all_be_there_in_order() {
        let missing = DOC.replace(
            "## 5. Data rules\n- DR-01 [P1] Note title is 1 to 120 characters.\n",
            "",
        );
        assert!(problems(&missing).contains("section 5 must be `## Data rules`"));
        let last = DOC.replace("## 7. Out of scope and known bugs", "");
        assert!(problems(&last).contains("section 7 must be"));
        let swapped = DOC
            .replace("## 1. Overview", "## 1. Routes")
            .replace("## 2. Routes", "## Overview");
        assert!(problems(&swapped).contains("section 1 must be `## Overview`"));
        assert!(problems(&format!("{DOC}\n## Extra\n")).contains("extra section"));
    }

    #[test]
    fn c2_3_secrets_are_refused_and_never_repeated() {
        for secret in ["Password: hunter2", "Use gsk_abcdefghijklmnop1234"] {
            let doc = DOC.replace("need a login.", &format!("need a login. {secret}"));
            let error = parse(doc.as_bytes()).unwrap_err();
            let shown = format!("{error} {error:?}");
            assert!(shown.contains("looks like a secret"), "{shown}");
            assert!(
                !shown.contains("hunter2") && !shown.contains("gsk_"),
                "{shown}"
            );
            assert_eq!(error.0[0].line, line_of(&doc, "SR-01 [P0]"));
        }
        let env = DOC.replace("need a login.", "need a login. password: ${TEST_USER_PASS}");
        assert!(parse(env.as_bytes()).is_ok());
    }

    #[test]
    fn c2_4_too_long_is_refused() {
        let room = MAX_DOC_TOKENS * 4 - DOC.len();
        assert!(parse(format!("{DOC}{}", "x".repeat(room)).as_bytes()).is_ok());
        assert!(problems(&format!("{DOC}{}", "x".repeat(room + 1))).contains("too long"));
    }

    #[test]
    fn c2_5_no_requirement_is_silently_dropped() {
        let sr = "- SR-01 [P0] /dashboard and /api/notes need a login.";
        for (bad, message) in [
            ("- SR-01 /dashboard needs a login.", "write requirements as"),
            (
                "- SR-01 [P3] /dashboard needs a login.",
                "write requirements as",
            ),
            (
                "- sr-01 [P0] /dashboard needs a login.",
                "write requirements as",
            ),
            (
                "| SR-01 | P0 | /dashboard needs a login |",
                "write requirements as",
            ),
            (
                "### SR-01 [P0] /dashboard needs a login.",
                "write requirements as",
            ),
            ("- SR-01 [P0] a\n- SR-01 [P1] b", "SR-01 is used twice"),
            ("- DR-07 [P0] a", "DR-07 belongs under \"Data rules\""),
        ] {
            let doc = DOC.replace(sr, bad);
            assert!(
                problems(&doc).contains(message),
                "{bad}: {}",
                problems(&doc)
            );
        }
        let stray = DOC.replace(
            "Notes for registered users.",
            "- SR-09 [P0] Notes are private.",
        );
        assert!(problems(&stray).contains("SR-09 is not under"));
        let vague = DOC.replace(
            "Given a note, when it is deleted, then it is gone.",
            "Delete works.",
        );
        assert!(problems(&vague).contains("FR-02 must say Given"));
    }

    #[test]
    fn c2_6_every_problem_is_reported_with_its_line() {
        let doc = DOC
            .replace("http://localhost:3000", "localhost")
            .replace("- SR-01 [P0]", "- SR-01")
            .replace("- DR-01 [P1]", "- DR-01");
        let DocError(found) = parse(doc.as_bytes()).unwrap_err();
        let lines: Vec<_> = found.iter().map(|problem| problem.line).collect();
        let want = ["base_url:", "- SR-01", "- DR-01"].map(|text| line_of(&doc, text));
        assert_eq!(lines, want);
    }

    #[test]
    fn c2_7_test_accounts_hold_names_not_values() {
        for value in ["me@example.com, sunshine", "''"] {
            let doc = DOC.replace("TEST_USER_EMAIL, TEST_USER_PASS", value);
            let shown = problems(&doc);
            assert!(shown.contains("test_accounts.user"), "{shown}");
            assert!(!shown.contains("sunshine"), "{shown}");
        }
    }

    #[test]
    fn bad_settings_are_refused() {
        for (from, to) in [
            ("app_type: saas", "app_type: blog"),
            ("app_type: saas", "app_type: ''"),
            ("app_type: saas\n", ""),
            ("mode: full", "mode: yolo"),
            ("app: My Notes", "app: ''"),
            ("app: My Notes", "app: My Notes\nsurprise: 1"),
        ] {
            assert!(
                parse(DOC.replace(from, to).as_bytes()).is_err(),
                "accepted {to}"
            );
        }
        assert!(problems(&DOC.replacen("---\n", "", 1)).contains("must start with settings"));
        assert!(parse(b"").is_err());
        assert!(parse(b"\xff\xfe").is_err());
        let list = DOC.replace("factors: login, pii", "factors: [login, pii]");
        assert_eq!(parse(list.as_bytes()).unwrap().front.factors.len(), 2);
    }
}
