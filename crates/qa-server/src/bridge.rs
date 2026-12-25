//! Glue between the runner's results and the agents' requests: one client type for every way of
//! reaching the agents, and the conversions the plan and report requests need.

use std::collections::BTreeSet;
use std::sync::Arc;

use qa_agents::{
    AgentClient, AgentError, BoxFuture, CookieObservation, CrawlMap, CrawledPage,
    FunctionalPlanOutcome, FunctionalPlanRequest, HeaderCookieFacts, HeaderObservation,
    HttpAgentClient, InProcessAgentClient, ReportOutcome, ReportRequest, RuleSummary,
    SecurityPlanOutcome, SecurityPlanRequest,
};
use qa_core::types::{CaseMode, RunMode, SameSite};
use qa_rules::Rule;
use qa_runner::CrawlResult;
use qa_runner::sidecar::{FormFacts, PageVisit};
use url::Url;

/// The most links listed per page, so a huge page can't swamp a prompt.
const MAX_LINKS: usize = 40;

/// Every way of reaching the three agents.
#[derive(Clone)]
pub enum Agents {
    /// All three run in this process.
    InProcess(InProcessAgentClient),
    /// Each runs as a separate service, reached over HTTP (`--mode microservices`).
    Http(HttpAgentClient),
    /// Anything else, such as canned answers in a test.
    Custom(Arc<dyn AgentClient>),
}

impl AgentClient for Agents {
    fn plan_functional<'a>(
        &'a self,
        req: &'a FunctionalPlanRequest,
    ) -> BoxFuture<'a, Result<FunctionalPlanOutcome, AgentError>> {
        match self {
            Self::InProcess(client) => client.plan_functional(req),
            Self::Http(client) => client.plan_functional(req),
            Self::Custom(client) => client.plan_functional(req),
        }
    }

    fn plan_security<'a>(
        &'a self,
        req: &'a SecurityPlanRequest,
    ) -> BoxFuture<'a, Result<SecurityPlanOutcome, AgentError>> {
        match self {
            Self::InProcess(client) => client.plan_security(req),
            Self::Http(client) => client.plan_security(req),
            Self::Custom(client) => client.plan_security(req),
        }
    }

    fn generate_report<'a>(
        &'a self,
        req: &'a ReportRequest,
    ) -> BoxFuture<'a, Result<ReportOutcome, AgentError>> {
        match self {
            Self::InProcess(client) => client.generate_report(req),
            Self::Http(client) => client.generate_report(req),
            Self::Custom(client) => client.generate_report(req),
        }
    }
}

fn describe_form(form: &FormFacts) -> String {
    let mut text = format!("{} form", form.method.to_ascii_uppercase());
    if form.has_password {
        text.push_str(" with a password field");
    }
    if form.has_file {
        text.push_str(" with a file upload");
    }
    text
}

fn crawled_page(visit: &PageVisit, from: &str) -> CrawledPage {
    CrawledPage {
        url: visit.url.clone(),
        status: visit.status,
        from: from.to_owned(),
        forms: visit.forms.iter().map(describe_form).collect(),
        inputs: visit
            .forms
            .iter()
            .flat_map(|form| form.fields.iter())
            .filter_map(|field| field.split_whitespace().next().map(str::to_owned))
            .collect(),
        buttons: Vec::new(),
        links: visit.links.iter().take(MAX_LINKS).cloned().collect(),
        console_errors: visit.console_errors.clone(),
    }
}

/// The crawl as the agents see it.
#[must_use]
pub fn crawled_pages(crawl: &CrawlResult) -> Vec<CrawledPage> {
    crawl
        .visits
        .iter()
        .zip(&crawl.pages)
        .map(|(visit, page)| crawled_page(visit, &page.from))
        .collect()
}

/// The crawl map for the plan requests: pages, routes, and hosts other than the app's own.
#[must_use]
pub fn crawl_map(crawl: &CrawlResult, start: &Url) -> CrawlMap {
    let own = start.host_str().unwrap_or_default();
    let routes: BTreeSet<String> = crawl
        .pages
        .iter()
        .filter_map(|page| Url::parse(&page.url).ok())
        .map(|url| url.path().to_owned())
        .collect();
    CrawlMap {
        pages: crawled_pages(crawl),
        discovered_routes: routes.into_iter().collect(),
        third_party_hosts: crawl
            .observed
            .hosts
            .iter()
            .filter(|host| host.as_str() != own)
            .cloned()
            .collect(),
    }
}

fn same_site(text: &str) -> Option<SameSite> {
    match text.to_ascii_lowercase().as_str() {
        "lax" => Some(SameSite::Lax),
        "strict" => Some(SameSite::Strict),
        "none" => Some(SameSite::None),
        _ => None,
    }
}

/// Response headers and cookie flags, never cookie values, for the security planner.
#[must_use]
pub fn header_cookie_facts(crawl: &CrawlResult) -> HeaderCookieFacts {
    HeaderCookieFacts {
        headers: crawl
            .visits
            .iter()
            .map(|visit| HeaderObservation {
                url: visit.url.clone(),
                headers: visit.headers.clone(),
            })
            .collect(),
        cookies: crawl
            .visits
            .iter()
            .flat_map(|visit| visit.cookies.iter())
            .map(|cookie| CookieObservation {
                name: cookie.name.clone(),
                domain: cookie.domain.clone(),
                path: cookie.path.clone(),
                http_only: cookie.http_only,
                secure: cookie.secure,
                same_site: same_site(&cookie.same_site),
            })
            .collect(),
    }
}

/// The rules that apply, in the shape the plan requests carry.
#[must_use]
pub fn rule_summaries(rules: &[&Rule]) -> Vec<RuleSummary> {
    rules
        .iter()
        .map(|rule| RuleSummary {
            id: rule.id.clone(),
            pack: rule.pack.clone(),
            agent: rule.agent,
            check: rule.check.clone(),
            severity: rule.severity,
            modes: rule
                .modes
                .iter()
                .map(|mode| match mode {
                    RunMode::Full => CaseMode::Full,
                    RunMode::Read => CaseMode::Read,
                })
                .collect(),
            min_tier: rule.min_tier,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use qa_rules::{Observed, RuleSet};
    use qa_runner::PageInfo;
    use qa_runner::sidecar::CookieFacts;

    use super::*;

    fn visit(url: &str) -> PageVisit {
        PageVisit {
            url: url.to_owned(),
            final_url: url.to_owned(),
            status: 200,
            error: None,
            headers: BTreeMap::from([("server".to_owned(), "x".to_owned())]),
            html: true,
            links: vec!["http://localhost:3000/about".to_owned()],
            forms: vec![FormFacts {
                method: "post".into(),
                has_password: true,
                has_file: false,
                has_textarea: false,
                fields: vec![
                    "email email text".into(),
                    "password current-password password".into(),
                ],
            }],
            text: String::new(),
            cookies: vec![CookieFacts {
                name: "session".into(),
                domain: "localhost".into(),
                path: "/".into(),
                http_only: true,
                secure: false,
                same_site: "Lax".into(),
            }],
            requests: vec![],
            console_errors: vec!["boom".into()],
        }
    }

    fn crawl() -> CrawlResult {
        CrawlResult {
            pages: vec![PageInfo {
                url: "http://localhost:3000/login".into(),
                status: 200,
                from: "(start)".into(),
            }],
            observed: Observed {
                signals: BTreeSet::new(),
                hosts: BTreeSet::from(["localhost".to_owned(), "cdn.example.net".to_owned()]),
            },
            complete: true,
            visits: vec![visit("http://localhost:3000/login")],
        }
    }

    #[test]
    fn crawl_map_names_pages_routes_and_outside_hosts() {
        let start = Url::parse("http://localhost:3000/").unwrap();
        let map = crawl_map(&crawl(), &start);
        assert_eq!(map.discovered_routes, ["/login"]);
        assert_eq!(map.third_party_hosts, ["cdn.example.net"]);
        let page = &map.pages[0];
        assert_eq!(page.forms, ["POST form with a password field"]);
        assert_eq!(page.inputs, ["email", "password"]);
        assert_eq!(page.from, "(start)");
        assert_eq!(page.console_errors, ["boom"]);
    }

    #[test]
    fn cookie_facts_carry_flags_and_no_values() {
        let facts = header_cookie_facts(&crawl());
        assert_eq!(facts.headers[0].headers["server"], "x");
        let cookie = &facts.cookies[0];
        assert_eq!(
            (cookie.name.as_str(), cookie.http_only, cookie.secure),
            ("session", true, false)
        );
        assert_eq!(cookie.same_site, Some(SameSite::Lax));
        assert_eq!(same_site("weird"), None);
    }

    #[test]
    fn rules_become_summaries() {
        let set = RuleSet::bundled().unwrap();
        let rules: Vec<&Rule> = set.rules.iter().take(3).collect();
        let summaries = rule_summaries(&rules);
        assert_eq!(summaries.len(), 3);
        assert_eq!(summaries[0].id, "HDR-01");
        assert_eq!(summaries[0].modes, [CaseMode::Full, CaseMode::Read]);
    }
}
