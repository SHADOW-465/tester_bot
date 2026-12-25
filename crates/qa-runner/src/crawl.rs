//! The crawler: breadth-first through the target's own pages, collecting what `qa-rules` needs.

use std::collections::{BTreeSet, VecDeque};
use std::time::{Duration, Instant};

use qa_rules::{Observed, Signal};
use serde::Serialize;
use url::Url;

use crate::sidecar::{PageVisit, RunnerError, Sidecar};

/// Links that could change or end the session are never followed.
const SKIP_WORDS: [&str; 7] = [
    "logout",
    "log-out",
    "signout",
    "sign-out",
    "delete",
    "remove",
    "unsubscribe",
];

/// Cookie names that usually hold a session.
pub(crate) const SESSION_WORDS: [&str; 5] = ["sess", "auth", "token", "sid", "jwt"];

/// How far the crawler may go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CrawlLimits {
    /// The most pages to load.
    pub max_pages: usize,
    /// The longest the crawl may take.
    pub max_time: Duration,
}

/// One page in the crawl map.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PageInfo {
    /// Where it is.
    pub url: String,
    /// Its status, or 0 if it didn't load.
    pub status: u16,
    /// The page that linked to it, or `(start)`.
    pub from: String,
}

/// What the crawl found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrawlResult {
    /// The crawl map.
    pub pages: Vec<PageInfo>,
    /// Signals and hosts for `qa_rules::profile`.
    pub observed: Observed,
    /// False if a limit stopped it before every page was seen.
    pub complete: bool,
    /// Everything the browser saw on each page, for the fixed checks.
    pub visits: Vec<PageVisit>,
}

/// Crawls from `start`, staying on its origin.
///
/// # Errors
/// If the sidecar fails. Pages that don't load are recorded, not errors.
pub async fn crawl(
    sidecar: &Sidecar,
    start: &Url,
    limits: CrawlLimits,
) -> Result<CrawlResult, RunnerError> {
    let began = Instant::now();
    let origin = start.origin();
    let mut queue = VecDeque::from([(start.to_string(), "(start)".to_owned())]);
    let mut seen = BTreeSet::from([start.to_string()]);
    let mut pages = Vec::new();
    let mut visits = Vec::new();
    while let Some((url, from)) = queue.pop_front() {
        if pages.len() >= limits.max_pages || began.elapsed() > limits.max_time {
            queue.push_front((url, from));
            break;
        }
        let visit = sidecar.visit(&url).await?;
        for link in &visit.links {
            let Some(next) = follow(link, &origin) else {
                continue;
            };
            if seen.insert(next.clone()) {
                queue.push_back((next, url.clone()));
            }
        }
        pages.push(PageInfo {
            url: url.clone(),
            status: visit.status,
            from,
        });
        visits.push(visit);
    }
    Ok(CrawlResult {
        pages,
        observed: observe(&visits, start),
        complete: queue.is_empty(),
        visits,
    })
}

/// The link to follow, without its fragment, if it stays on the origin and looks harmless.
fn follow(link: &str, origin: &url::Origin) -> Option<String> {
    let mut url = Url::parse(link).ok()?;
    url.set_fragment(None);
    if &url.origin() != origin {
        return None;
    }
    let path = url.path().to_ascii_lowercase();
    if SKIP_WORDS.iter().any(|word| path.contains(word)) {
        return None;
    }
    Some(url.to_string())
}

fn has_word(text: &str, words: &[&str]) -> bool {
    let text = text.to_ascii_lowercase();
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|token| words.contains(&token))
}

/// True for cookie names that usually hold a session.
pub(crate) fn is_session_cookie(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    SESSION_WORDS.iter().any(|word| name.contains(word))
}

/// The signals and hosts the pages show. Code, not the AI, reads them.
#[must_use]
pub fn observe(visits: &[PageVisit], start: &Url) -> Observed {
    let own_host = start.host_str().unwrap_or_default();
    let mut signals = BTreeSet::new();
    let mut hosts = BTreeSet::new();
    let mut add = |found: bool, signal: Signal| {
        if found {
            signals.insert(signal);
        }
    };
    for visit in visits {
        let forms = &visit.forms;
        let field = |words: &[&str]| {
            forms
                .iter()
                .any(|f| !f.has_password && f.fields.iter().any(|x| has_word(x, words)))
        };
        add(!forms.is_empty(), Signal::Form);
        add(forms.iter().any(|f| f.has_password), Signal::LoginForm);
        add(
            forms.iter().any(|f| {
                f.method == "post"
                    && (f.has_textarea
                        || f.fields.iter().any(|x| {
                            has_word(x, &["comment", "post", "message", "body", "content"])
                        }))
            }),
            Signal::PostOrCommentForm,
        );
        add(forms.iter().any(|f| f.has_file), Signal::FileUpload);
        add(
            field(&[
                "name", "email", "phone", "tel", "address", "birthday", "bday", "dob",
            ]),
            Signal::PersonalDataFields,
        );
        add(
            visit.cookies.iter().any(|c| is_session_cookie(&c.name)),
            Signal::SessionCookie,
        );
        let paths: Vec<String> = visit
            .links
            .iter()
            .chain(std::iter::once(&visit.url))
            .filter_map(|link| Url::parse(link).ok())
            .map(|url| url.path().to_ascii_lowercase())
            .collect();
        add(
            paths
                .iter()
                .any(|p| has_word(p, &["cart", "checkout", "basket"])),
            Signal::CartOrCheckout,
        );
        add(
            paths
                .iter()
                .any(|p| p == "/admin" || p.starts_with("/admin/")),
            Signal::AdminRoutes,
        );
        add(
            has_word(
                &visit.text,
                &["admin", "administrator", "role", "roles", "permissions"],
            ),
            Signal::RoleWords,
        );
        for request in &visit.requests {
            let Ok(url) = Url::parse(&request.url) else {
                continue;
            };
            let host = url.host_str().unwrap_or_default();
            add(request.content_type.contains("json"), Signal::JsonResponses);
            add(
                request.kind == "script" && host != own_host,
                Signal::ThirdPartyScripts,
            );
            if !host.is_empty() {
                hosts.insert(host.to_owned());
            }
        }
    }
    Observed { signals, hosts }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidecar::{CookieFacts, FormFacts, RequestFacts};

    fn page(url: &str) -> PageVisit {
        PageVisit {
            url: url.to_owned(),
            final_url: url.to_owned(),
            status: 200,
            error: None,
            headers: std::collections::BTreeMap::new(),
            html: true,
            links: vec![],
            forms: vec![],
            text: String::new(),
            cookies: vec![],
            requests: vec![],
            console_errors: vec![],
        }
    }

    /// Each field is "name autocomplete type", as the sidecar sends it.
    fn form(method: &str, fields: &[&str]) -> FormFacts {
        let has_type = |kind: &str| {
            fields
                .iter()
                .any(|f| f.split_whitespace().last() == Some(kind))
        };
        FormFacts {
            method: method.to_owned(),
            has_password: has_type("password"),
            has_file: has_type("file"),
            has_textarea: false,
            fields: fields.iter().map(|f| (*f).to_owned()).collect(),
        }
    }

    fn request(url: &str, kind: &str, content_type: &str) -> RequestFacts {
        RequestFacts {
            url: url.to_owned(),
            method: "GET".to_owned(),
            kind: kind.to_owned(),
            status: 200,
            content_type: content_type.to_owned(),
            failed: None,
            refused: false,
        }
    }

    #[test]
    fn c3_1_only_harmless_links_on_the_origin_are_followed() {
        let origin = Url::parse("http://localhost:3000/").unwrap().origin();
        assert_eq!(
            follow("http://localhost:3000/about#team", &origin).as_deref(),
            Some("http://localhost:3000/about")
        );
        for link in [
            "http://localhost:3001/",
            "https://localhost:3000/",
            "http://example.com/",
            "http://localhost:3000/logout",
            "http://localhost:3000/posts/1/delete",
            "http://localhost:3000/Sign-Out",
            "mailto:a@b.test",
        ] {
            assert_eq!(follow(link, &origin), None, "{link}");
        }
    }

    #[test]
    fn c3_2_signals_and_hosts() {
        let start = Url::parse("http://localhost:3000/").unwrap();
        let mut home = page("http://localhost:3000/");
        home.links = vec![
            "http://localhost:3000/cart".into(),
            "http://localhost:3000/admin/users".into(),
        ];
        home.forms = vec![
            form(
                "post",
                &["email email", "password current-password password"],
            ),
            form("post", &["comment", "file file"]),
        ];
        home.cookies = vec![CookieFacts {
            name: "connect.sid".into(),
            domain: "localhost".into(),
            path: "/".into(),
            http_only: true,
            secure: false,
            same_site: "Lax".into(),
        }];
        home.text = "Welcome, administrator".into();
        home.requests = vec![
            request(
                "https://cdn.example.net/lib.js",
                "script",
                "text/javascript",
            ),
            request(
                "http://localhost:3000/api/me",
                "fetch",
                "application/json; charset=utf-8",
            ),
            request("https://js.stripe.com/v3/", "script", "text/javascript"),
        ];
        let mut profile = page("http://localhost:3000/profile");
        profile.forms = vec![form("post", &["full_name name text", "phone tel tel"])];

        let observed = observe(&[home, profile], &start);
        let expected: BTreeSet<Signal> = [
            Signal::Form,
            Signal::LoginForm,
            Signal::PostOrCommentForm,
            Signal::FileUpload,
            Signal::PersonalDataFields,
            Signal::SessionCookie,
            Signal::CartOrCheckout,
            Signal::AdminRoutes,
            Signal::RoleWords,
            Signal::JsonResponses,
            Signal::ThirdPartyScripts,
        ]
        .into();
        assert_eq!(observed.signals, expected);
        let hosts: Vec<&str> = observed.hosts.iter().map(String::as_str).collect();
        assert_eq!(hosts, ["cdn.example.net", "js.stripe.com", "localhost"]);

        let profile = qa_rules::profile(&[], &[], &observed);
        assert_eq!(
            profile.tier,
            qa_core::types::Tier::L3,
            "a Stripe host means payments"
        );
    }

    #[test]
    fn c3_2_a_plain_site_shows_nothing() {
        let start = Url::parse("http://localhost:3000/").unwrap();
        let mut home = page("http://localhost:3000/");
        home.text = "About our roleplay club".into();
        home.forms = vec![form("get", &["q search"])];
        let observed = observe(&[home], &start);
        assert_eq!(
            observed.signals,
            BTreeSet::from([Signal::Form]),
            "roleplay is not a role word"
        );
    }
}
