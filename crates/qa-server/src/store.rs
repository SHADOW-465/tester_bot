//! Run folders, short run IDs and `run.json`, written so a crash never leaves half a file.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use qa_core::types::{RunMode, RunRecord, RunState};
use qa_llm::RunLlmTelemetry;
use serde::Serialize;
use url::Url;

/// The name of the run's data file.
pub const RUN_JSON: &str = "run.json";
/// The name of the report.
pub const REPORT_HTML: &str = "report.html";

/// A moment in UTC, in the two forms we write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Timestamp {
    /// `2026-12-25T12:00:00Z`.
    pub iso: String,
    /// `20261225120000`, used for run IDs.
    pub compact: String,
}

impl Timestamp {
    /// The current time.
    #[must_use]
    pub fn now() -> Self {
        let seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| i64::try_from(elapsed.as_secs()).unwrap_or(0));
        Self::from_unix(seconds)
    }

    /// The moment `seconds` after 1970-01-01T00:00:00Z.
    #[must_use]
    pub fn from_unix(seconds: i64) -> Self {
        let (year, month, day) = civil_date(seconds.div_euclid(86_400));
        let rest = seconds.rem_euclid(86_400);
        let (hour, minute, second) = (rest / 3600, rest % 3600 / 60, rest % 60);
        Self {
            iso: format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z"),
            compact: format!("{year:04}{month:02}{day:02}{hour:02}{minute:02}{second:02}"),
        }
    }
}

/// Year, month and day for a count of days since 1970-01-01 (Howard Hinnant's algorithm).
fn civil_date(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// A new run's folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunDir {
    /// The run ID, which is also the folder's name.
    pub id: String,
    /// The folder.
    pub path: PathBuf,
}

impl RunDir {
    /// Creates `<out>/<id>/`, where the ID is the time to the second, plus `-2`, `-3` and so on
    /// if that folder is taken. IDs stay short so Windows paths stay under 260 characters.
    ///
    /// # Errors
    /// If the folder can't be created.
    pub fn create(out: &Path) -> io::Result<Self> {
        fs::create_dir_all(out)?;
        let base = Timestamp::now().compact;
        for attempt in 1..=1000 {
            let id = if attempt == 1 {
                base.clone()
            } else {
                format!("{base}-{attempt}")
            };
            let path = out.join(&id);
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self { id, path }),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "a thousand runs started in the same second",
        ))
    }

    /// The path of `run.json`.
    #[must_use]
    pub fn run_json(&self) -> PathBuf {
        self.path.join(RUN_JSON)
    }

    /// The path of `report.html`.
    #[must_use]
    pub fn report_html(&self) -> PathBuf {
        self.path.join(REPORT_HTML)
    }
}

/// One page of the crawl map, as saved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CrawlEntry {
    /// The page.
    pub url: String,
    /// Its status, or 0 if it didn't load.
    pub status: u16,
    /// The page that linked to it.
    pub from: String,
}

/// Everything saved in `run.json`. `record` is flattened, so the file also reads back as a
/// [`RunRecord`]. It never holds a key, a password, a cookie value or the ownership code.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RunFile {
    /// What `verify_report` checks a report against.
    #[serde(flatten)]
    pub record: RunRecord,
    /// Why the run ended the way it did, if that needs saying.
    pub note: Option<String>,
    /// When it started.
    pub started_at: String,
    /// When it ended, once it has.
    pub ended_at: Option<String>,
    /// Full or read-only.
    pub mode: RunMode,
    /// The address, without any login, query or fragment.
    pub base_url: String,
    /// True if the AI agents were skipped.
    pub no_ai: bool,
    /// Requests spent from the budget.
    pub requests_used: u32,
    /// True if the report is the one code wrote, not the agent.
    pub report_fallback_used: bool,
    /// Rule pack name to SHA-256.
    pub rule_pack_hashes: BTreeMap<String, String>,
    /// Agent name to role pack SHA-256.
    pub role_pack_hashes: BTreeMap<String, String>,
    /// Which model each agent used and what it cost in tokens.
    pub models: Option<RunLlmTelemetry>,
    /// The crawl map.
    pub crawl: Vec<CrawlEntry>,
}

/// The address with any login, query and fragment removed, which can hold secrets.
#[must_use]
pub fn clean_url(url: &Url) -> String {
    let mut clean = url.clone();
    clean.set_query(None);
    clean.set_fragment(None);
    // These fail only for URLs that can't have them, which is fine.
    let _ = clean.set_username("");
    let _ = clean.set_password(None);
    clean.to_string()
}

/// Writes `run.json` in one step: a temporary file in the same folder, then a rename.
///
/// # Errors
/// If the file can't be written.
pub fn write_run_file(dir: &RunDir, file: &RunFile) -> io::Result<()> {
    let text = serde_json::to_string_pretty(file).map_err(io::Error::other)?;
    let temporary = dir.path.join(format!("{RUN_JSON}.tmp"));
    fs::write(&temporary, text)?;
    fs::rename(&temporary, dir.run_json())
}

/// A run's state, read back from `run.json` for the status API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    /// `running`, `completed`, `incomplete`, `rejected` or `failed`.
    pub state: String,
    /// The note, if any.
    pub note: Option<String>,
    /// True once `report.html` exists.
    pub report_ready: bool,
}

/// True for IDs this module makes: letters, digits and dashes only, so no path tricks.
#[must_use]
pub fn is_run_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 40 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// Reads a run's saved state, or `None` if there is no such run.
#[must_use]
pub fn read_saved(out: &Path, id: &str) -> Option<Saved> {
    if !is_run_id(id) {
        return None;
    }
    let dir = out.join(id);
    if !dir.is_dir() {
        return None;
    }
    // The folder is made before the first `run.json` is written.
    let Ok(text) = fs::read_to_string(dir.join(RUN_JSON)) else {
        return Some(Saved {
            state: "running".to_owned(),
            note: None,
            report_ready: false,
        });
    };
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    Some(Saved {
        state: value.get("state")?.as_str()?.to_owned(),
        note: value
            .get("note")
            .and_then(|n| n.as_str())
            .map(str::to_owned),
        report_ready: dir.join(REPORT_HTML).is_file(),
    })
}

/// The state's word, as written in `run.json`.
#[must_use]
pub const fn state_word(state: RunState) -> &'static str {
    match state {
        RunState::Running => "running",
        RunState::Completed => "completed",
        RunState::Incomplete => "incomplete",
        RunState::Rejected => "rejected",
        RunState::Failed => "failed",
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use qa_core::types::{Profile, Tier};

    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("qa-store-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn file(state: RunState) -> RunFile {
        RunFile {
            record: RunRecord {
                run_id: "20261225120000".into(),
                doc_hash: "abc".into(),
                state,
                profile: Profile {
                    app_types: BTreeSet::new(),
                    factors: BTreeSet::new(),
                    score: 0,
                    tier: Tier::L1,
                },
                verdicts: vec![],
                blocked_hosts: vec![],
                pages_crawled: 2,
                doc_coverage_incomplete: false,
                custom_roles: false,
                custom_rules: false,
            },
            note: Some("a note".into()),
            started_at: "2026-12-25T12:00:00Z".into(),
            ended_at: None,
            mode: RunMode::Full,
            base_url: "http://localhost:3000/".into(),
            no_ai: true,
            requests_used: 7,
            report_fallback_used: true,
            rule_pack_hashes: BTreeMap::new(),
            role_pack_hashes: BTreeMap::new(),
            models: None,
            crawl: vec![CrawlEntry {
                url: "http://localhost:3000/".into(),
                status: 200,
                from: "(start)".into(),
            }],
        }
    }

    #[test]
    fn c1_1_timestamps_are_utc_and_exact() {
        assert_eq!(Timestamp::from_unix(0).iso, "1970-01-01T00:00:00Z");
        assert_eq!(
            Timestamp::from_unix(1_782_388_800).compact,
            "20260625120000"
        );
        assert_eq!(
            Timestamp::from_unix(1_798_156_800).iso,
            "2026-12-25T00:00:00Z"
        );
        assert_eq!(
            Timestamp::from_unix(951_782_399).iso,
            "2000-02-28T23:59:59Z"
        );
        assert_eq!(
            Timestamp::from_unix(951_782_400).iso,
            "2000-02-29T00:00:00Z",
            "leap day"
        );
        assert_eq!(Timestamp::from_unix(-1).iso, "1969-12-31T23:59:59Z");
        assert_eq!(Timestamp::now().compact.len(), 14);
    }

    #[test]
    fn c1_1_run_ids_are_short_and_never_repeat() {
        let out = temp("ids");
        let first = RunDir::create(&out).unwrap();
        let second = RunDir::create(&out).unwrap();
        assert_ne!(first.id, second.id);
        assert!(first.path.is_dir() && second.path.is_dir());
        assert_eq!(first.id.len(), 14, "{}", first.id);
        assert!(second.id.len() <= 16, "{}", second.id);
        assert!(is_run_id(&first.id) && is_run_id(&second.id));
        assert!(first.path.to_string_lossy().len() < 120);
    }

    #[test]
    fn c1_2_run_json_is_written_in_one_step() {
        let out = temp("atomic");
        let dir = RunDir::create(&out).unwrap();
        write_run_file(&dir, &file(RunState::Running)).unwrap();
        write_run_file(&dir, &file(RunState::Completed)).unwrap();
        let names: Vec<String> = fs::read_dir(&dir.path)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, [RUN_JSON], "a temporary file was left behind");
        let saved = read_saved(&out, &dir.id).unwrap();
        assert_eq!(saved.state, "completed");
        assert_eq!(saved.note.as_deref(), Some("a note"));
        assert!(!saved.report_ready);
        fs::write(dir.report_html(), "<!doctype html>").unwrap();
        assert!(read_saved(&out, &dir.id).unwrap().report_ready);
    }

    #[test]
    fn a_new_run_is_running_before_its_first_file_exists() {
        let out = temp("early");
        let dir = RunDir::create(&out).unwrap();
        let saved = read_saved(&out, &dir.id).unwrap();
        assert_eq!(
            (saved.state.as_str(), saved.report_ready),
            ("running", false)
        );
    }

    #[test]
    fn c1_3_and_c1_4_the_file_reads_back_as_a_run_record() {
        let out = temp("record");
        let dir = RunDir::create(&out).unwrap();
        let original = file(RunState::Incomplete);
        write_run_file(&dir, &original).unwrap();
        let text = fs::read_to_string(dir.run_json()).unwrap();
        let record: RunRecord = serde_json::from_str(&text).unwrap();
        assert_eq!(record, original.record);
        for key in [
            "note",
            "started_at",
            "mode",
            "base_url",
            "no_ai",
            "requests_used",
            "report_fallback_used",
            "rule_pack_hashes",
            "role_pack_hashes",
            "models",
            "crawl",
        ] {
            assert!(text.contains(&format!("\"{key}\"")), "{key} is missing");
        }
    }

    #[test]
    fn c1_3_urls_lose_logins_queries_and_fragments() {
        let url = Url::parse("https://user:pass@example.com/app?token=abc123#frag").unwrap();
        assert_eq!(clean_url(&url), "https://example.com/app");
    }

    #[test]
    fn run_ids_cannot_be_paths() {
        for bad in ["", "..", "a/b", "a\\b", "a b", "a.b", &"x".repeat(41)] {
            assert!(!is_run_id(bad), "{bad:?}");
            assert_eq!(read_saved(Path::new("."), bad), None);
        }
        assert!(is_run_id("20261225120000-2"));
        assert_eq!(read_saved(&temp("missing"), "20261225120000"), None);
    }
}
