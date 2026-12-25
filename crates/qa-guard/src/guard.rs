//! The decision: may this request go, and to which addresses.

use std::future::Future;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use qa_core::types::{BlockedRequest, RunMode};
use url::Url;

use crate::addr::is_blocked;

const LOOKUP_TIMEOUT: Duration = Duration::from_secs(10);
const OWNERSHIP_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_OWNERSHIP_BYTES: usize = 4096;

/// One host name lookup.
pub type Lookup = Pin<Box<dyn Future<Output = io::Result<Vec<IpAddr>>> + Send>>;

/// Looks host names up. [`system_resolver`] is the real one; tests swap in their own.
pub type Resolve = Arc<dyn Fn(String) -> Lookup + Send + Sync>;

/// The operating system's resolver.
#[must_use]
pub fn system_resolver() -> Resolve {
    Arc::new(|host: String| -> Lookup {
        Box::pin(async move {
            let found = tokio::net::lookup_host((host.as_str(), 0)).await?;
            Ok(found.map(|addr| addr.ip()).collect())
        })
    })
}

/// Which of the two layers is asking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    /// The browser's request filter. It sees every request, HTTPS methods included.
    Filter,
    /// The proxy. It sees every connection, but not the method inside an HTTPS tunnel.
    Proxy,
}

impl Layer {
    const fn name(self) -> &'static str {
        match self {
            Self::Filter => "filter",
            Self::Proxy => "proxy",
        }
    }
}

/// A guard that could not be built.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GuardError {
    /// The target is not an `http` or `https` URL with a host.
    #[error("the target must be an http or https URL with a host")]
    BadTarget,
    /// An allowed-host entry is malformed.
    #[error("allowed host {0:?} is not a host, host:port or *.domain")]
    BadHost(String),
}

/// Why the ownership check failed. None of these repeat the code or the file's contents.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OwnershipError {
    /// A live site was given without a code, so nothing was sent.
    #[error(
        "{origin} is not localhost, so it needs proof of ownership. Run `qa code`, publish the \
         code at {origin}/.well-known/qa-check.txt, then pass --code <code>"
    )]
    NoCode {
        /// The site, such as `https://example.com`.
        origin: String,
    },
    /// The guard refused the check itself, for example because the site has a private address.
    #[error("the ownership check was refused: {0}")]
    Blocked(String),
    /// The file could not be fetched.
    #[error("could not fetch {url}")]
    Unreachable {
        /// The ownership file's URL.
        url: String,
    },
    /// The file was fetched but did not hold the code.
    #[error("{url} did not return the ownership code")]
    Mismatch {
        /// The ownership file's URL.
        url: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Rule {
    Host(String),
    HostPort(String, u16),
    /// Holds the leading dot: `.example.com`.
    Subdomains(String),
}

impl Rule {
    fn parse(entry: &str) -> Result<Self, GuardError> {
        let bad = || GuardError::BadHost(entry.to_owned());
        let text = entry.trim().to_ascii_lowercase();
        if let Some(domain) = text.strip_prefix("*.") {
            return if is_name(domain) {
                Ok(Self::Subdomains(format!(".{domain}")))
            } else {
                Err(bad())
            };
        }
        let (host, port) = if let Some(rest) = text.strip_prefix('[') {
            let (ip, after) = rest.split_once(']').ok_or_else(bad)?;
            let ip: Ipv6Addr = ip.parse().map_err(|_| bad())?;
            let port = if after.is_empty() {
                None
            } else {
                Some(after.strip_prefix(':').ok_or_else(bad)?)
            };
            (format!("[{ip}]"), port)
        } else {
            let (host, port) = match text.split_once(':') {
                Some((host, port)) => (host, Some(port)),
                None => (text.as_str(), None),
            };
            if !is_name(host) {
                return Err(bad());
            }
            (host.to_owned(), port)
        };
        match port {
            None => Ok(Self::Host(host)),
            Some(port) => match port.parse::<u16>() {
                Ok(port) if port != 0 => Ok(Self::HostPort(host, port)),
                _ => Err(bad()),
            },
        }
    }

    fn matches(&self, host: &str, port: u16) -> bool {
        match self {
            Self::Host(name) => name == host,
            Self::HostPort(name, only) => name == host && *only == port,
            Self::Subdomains(suffix) => host.ends_with(suffix.as_str()),
        }
    }
}

fn is_name(host: &str) -> bool {
    !host.is_empty()
        && !host.starts_with('.')
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
}

/// The names that mean this machine. They are never looked up in DNS.
fn is_loopback_name(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "[::1]")
}

/// True if the URL's host is `localhost`, `127.0.0.1` or `[::1]`.
#[must_use]
pub fn is_local_target(url: &Url) -> bool {
    url.host_str().is_some_and(is_loopback_name)
}

#[derive(Debug, Default)]
struct State {
    used: u32,
    blocked: Vec<BlockedRequest>,
    owner_verified: bool,
}

/// Decides every request of one run. Cheap to clone; clones share the budget and the records.
#[derive(Clone)]
pub struct Guard {
    mode: RunMode,
    rules: Arc<Vec<Rule>>,
    local_target: bool,
    block_private: bool,
    max_requests: u32,
    ownership_url: Url,
    resolve: Resolve,
    state: Arc<Mutex<State>>,
}

impl Guard {
    /// A guard for a run against `target`. The target's host and port are always allowed;
    /// `allow` adds `host`, `host:port`, `*.domain`, `[v6]` or `[v6]:port` entries.
    ///
    /// A live target refuses every request until [`Guard::verify_ownership`] succeeds.
    ///
    /// # Errors
    /// If the target is not an `http(s)` URL with a host, or an `allow` entry is malformed.
    pub fn new(
        target: &Url,
        mode: RunMode,
        allow: &[String],
        max_requests: u32,
    ) -> Result<Self, GuardError> {
        if !matches!(target.scheme(), "http" | "https") {
            return Err(GuardError::BadTarget);
        }
        let (Some(host), Some(port)) = (target.host_str(), target.port_or_known_default()) else {
            return Err(GuardError::BadTarget);
        };
        let mut rules = vec![Rule::HostPort(host.to_owned(), port)];
        for entry in allow {
            rules.push(Rule::parse(entry)?);
        }
        let local = is_loopback_name(host);
        let ownership_url = target
            .join("/.well-known/qa-check.txt")
            .map_err(|_| GuardError::BadTarget)?;
        Ok(Self {
            mode,
            rules: Arc::new(rules),
            local_target: local,
            block_private: true,
            max_requests,
            ownership_url,
            resolve: system_resolver(),
            state: Arc::new(Mutex::new(State {
                owner_verified: local,
                ..State::default()
            })),
        })
    }

    /// Uses `resolve` instead of the operating system's resolver.
    #[must_use]
    pub fn with_resolver(mut self, resolve: Resolve) -> Self {
        self.resolve = resolve;
        self
    }

    /// Turns off the private-address block. Only tests use it so far, to reach a local
    /// fixture under a made-up public name.
    #[must_use]
    pub fn allow_private_addresses(mut self) -> Self {
        self.block_private = false;
        self
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Requests spent from the budget so far.
    #[must_use]
    pub fn requests_used(&self) -> u32 {
        self.state().used
    }

    /// Every refused request so far, for `blocked_hosts` in `run.json`.
    #[must_use]
    pub fn blocked(&self) -> Vec<BlockedRequest> {
        self.state().blocked.clone()
    }

    /// Where the ownership code must be published.
    #[must_use]
    pub fn ownership_url(&self) -> &Url {
        &self.ownership_url
    }

    /// May this request go? A refusal is recorded and its reason returned.
    ///
    /// Every [`Layer::Filter`] call for a network URL spends one request, refused or not.
    ///
    /// # Errors
    /// The reason, if the request is refused.
    pub fn check(&self, layer: Layer, method: &str, url: &str) -> Result<(), String> {
        let method = method.to_ascii_uppercase();
        let parsed = Url::parse(url);
        let mut state = self.state();
        let url = match parsed {
            Ok(url) if matches!(url.scheme(), "data" | "blob" | "about") => return Ok(()),
            Ok(url) => url,
            Err(_) => {
                if layer == Layer::Filter {
                    state.used = state.used.saturating_add(1);
                }
                let reason = "not a valid URL".to_owned();
                state.blocked.push(BlockedRequest {
                    host: String::new(),
                    url: String::new(),
                    method,
                    layer: layer.name().to_owned(),
                    reason: reason.clone(),
                });
                return Err(reason);
            }
        };
        if layer == Layer::Filter {
            state.used = state.used.saturating_add(1);
        }
        let reason = if state.used > self.max_requests {
            Some("request budget used up".to_owned())
        } else {
            self.refusal(&method, &url, state.owner_verified)
        };
        match reason {
            None => Ok(()),
            Some(reason) => {
                state.blocked.push(record(layer, &method, &url, &reason));
                Err(reason)
            }
        }
    }

    fn refusal(&self, method: &str, url: &Url, owner_verified: bool) -> Option<String> {
        if !matches!(url.scheme(), "http" | "https" | "ws" | "wss") {
            return Some(format!("{}: URLs are not allowed", url.scheme()));
        }
        let (Some(host), Some(port)) = (url.host_str(), url.port_or_known_default()) else {
            return Some("the URL has no host".to_owned());
        };
        if !self.rules.iter().any(|rule| rule.matches(host, port)) {
            return Some(format!("host {host}:{port} is not listed"));
        }
        if self.mode == RunMode::Read && !matches!(method, "GET" | "HEAD" | "OPTIONS" | "CONNECT") {
            return Some(format!("{method} is not allowed in read-only mode"));
        }
        let ownership_request = method == "GET" && same_file(url, &self.ownership_url);
        if !(owner_verified || ownership_request) {
            return Some("ownership of the site is not verified yet".to_owned());
        }
        None
    }

    /// Checks the request, then resolves its host once and checks every address.
    /// Connect only to the addresses returned: looking the host up again would undo the check.
    ///
    /// # Errors
    /// The reason, if the request or any of the host's addresses is refused.
    pub async fn admit(
        &self,
        layer: Layer,
        method: &str,
        url: &str,
    ) -> Result<Vec<SocketAddr>, String> {
        self.check(layer, method, url)?;
        let parsed = Url::parse(url).map_err(|_| "not a valid URL".to_owned())?;
        let (Some(host), Some(port)) = (parsed.host_str(), parsed.port_or_known_default()) else {
            return Err("the URL has no host".to_owned());
        };
        let vetted = self.vet(host, port).await;
        if let Err(reason) = &vetted {
            let method = method.to_ascii_uppercase();
            self.state()
                .blocked
                .push(record(layer, &method, &parsed, reason));
        }
        vetted
    }

    async fn vet(&self, host: &str, port: u16) -> Result<Vec<SocketAddr>, String> {
        let loopback = is_loopback_name(host);
        let ips: Vec<IpAddr> = if loopback {
            if self.block_private && !self.local_target {
                return Err(format!(
                    "{host} is this machine, allowed only when the target is localhost"
                ));
            }
            if host == "localhost" {
                vec![Ipv4Addr::LOCALHOST.into(), Ipv6Addr::LOCALHOST.into()]
            } else {
                vec![literal(host).ok_or_else(|| format!("cannot read {host}"))?]
            }
        } else if let Some(ip) = literal(host) {
            vec![ip]
        } else {
            match tokio::time::timeout(LOOKUP_TIMEOUT, (self.resolve)(host.to_owned())).await {
                Ok(Ok(ips)) if !ips.is_empty() => ips,
                _ => return Err(format!("cannot resolve {host}")),
            }
        };
        if self.block_private && !loopback && ips.iter().any(|ip| is_blocked(*ip)) {
            return Err(format!("{host} resolves to a private or reserved address"));
        }
        Ok(ips
            .into_iter()
            .map(|ip| SocketAddr::new(ip, port))
            .collect())
    }

    /// Fetches the ownership file once, through the same checks as any other request.
    /// A localhost target passes without a request.
    ///
    /// # Errors
    /// If there is no code, the request is refused or fails, or the file doesn't hold the code.
    pub async fn verify_ownership(&self, code: Option<&str>) -> Result<(), OwnershipError> {
        if self.state().owner_verified {
            return Ok(());
        }
        let url = self.ownership_url.clone();
        let code = code
            .map(str::trim)
            .filter(|code| !code.is_empty())
            .ok_or_else(|| OwnershipError::NoCode {
                origin: url.origin().ascii_serialization(),
            })?;
        let addrs = self
            .admit(Layer::Filter, "GET", url.as_str())
            .await
            .map_err(OwnershipError::Blocked)?;
        let unreachable = || OwnershipError::Unreachable {
            url: url.to_string(),
        };
        let mismatch = || OwnershipError::Mismatch {
            url: url.to_string(),
        };
        let host = url.host_str().unwrap_or_default();
        let host = host.trim_start_matches('[').trim_end_matches(']');
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(OWNERSHIP_TIMEOUT)
            .resolve_to_addrs(host, &addrs)
            .build()
            .map_err(|_| unreachable())?;
        let mut response = client
            .get(url.clone())
            .send()
            .await
            .map_err(|_| unreachable())?;
        if response.status() != reqwest::StatusCode::OK {
            return Err(mismatch());
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| unreachable())? {
            body.extend_from_slice(&chunk);
            if body.len() > MAX_OWNERSHIP_BYTES {
                return Err(mismatch());
            }
        }
        match std::str::from_utf8(&body) {
            Ok(text) if text.trim() == code => {
                self.state().owner_verified = true;
                Ok(())
            }
            _ => Err(mismatch()),
        }
    }
}

fn literal(host: &str) -> Option<IpAddr> {
    host.trim_start_matches('[')
        .trim_end_matches(']')
        .parse()
        .ok()
}

fn same_file(a: &Url, b: &Url) -> bool {
    a.scheme() == b.scheme()
        && a.host_str() == b.host_str()
        && a.port_or_known_default() == b.port_or_known_default()
        && a.path() == b.path()
}

/// A record without the query string, fragment, user name or password, which can hold secrets.
fn record(layer: Layer, method: &str, url: &Url, reason: &str) -> BlockedRequest {
    let mut clean = url.clone();
    clean.set_query(None);
    clean.set_fragment(None);
    // These fail only for URLs that can't have them, which is fine.
    let _ = clean.set_username("");
    let _ = clean.set_password(None);
    let host = match (url.host_str(), url.port_or_known_default()) {
        (Some(host), Some(port)) => format!("{host}:{port}"),
        (Some(host), None) => host.to_owned(),
        (None, _) => String::new(),
    };
    BlockedRequest {
        host,
        url: clean.to_string(),
        method: method.to_owned(),
        layer: layer.name().to_owned(),
        reason: reason.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    fn guard(target: &str, mode: RunMode, allow: &[&str]) -> Guard {
        let allow: Vec<String> = allow.iter().map(|s| (*s).to_owned()).collect();
        Guard::new(&Url::parse(target).unwrap(), mode, &allow, 100).unwrap()
    }

    fn local(allow: &[&str]) -> Guard {
        guard("http://localhost:3000", RunMode::Full, allow)
    }

    /// A resolver that answers from a table and counts its calls.
    fn table(entries: &[(&str, &str)], calls: Arc<AtomicUsize>) -> Resolve {
        let entries: Vec<(String, IpAddr)> = entries
            .iter()
            .map(|(host, ip)| ((*host).to_owned(), ip.parse().unwrap()))
            .collect();
        Arc::new(move |host: String| -> Lookup {
            calls.fetch_add(1, Ordering::SeqCst);
            let found: Vec<IpAddr> = entries
                .iter()
                .filter(|(name, _)| *name == host)
                .map(|(_, ip)| *ip)
                .collect();
            Box::pin(async move { Ok(found) })
        })
    }

    #[test]
    fn c2_1_host_rules() {
        let g = local(&[
            "api.example.com",
            "cdn.example.com:8443",
            "*.supabase.co",
            "[::2]:9000",
        ]);
        let ok = |url: &str| g.check(Layer::Filter, "GET", url).is_ok();
        assert!(ok("http://localhost:3000/a"));
        assert!(!ok("http://localhost:3001/"), "only the target's own port");
        assert!(ok("https://api.example.com/x"));
        assert!(
            ok("http://api.example.com:8080/"),
            "a bare host allows any port"
        );
        assert!(ok("https://cdn.example.com:8443/"));
        assert!(
            !ok("https://cdn.example.com/"),
            "host:port allows that port only"
        );
        assert!(ok("wss://abc.supabase.co/realtime"));
        assert!(!ok("https://supabase.co/"), "*.domain is subdomains only");
        assert!(!ok("https://evilsupabase.co/"));
        assert!(ok("http://[::2]:9000/"));
        assert!(!ok("http://[::2]:9001/"));
        assert!(ok("https://API.Example.com/"), "hosts compare without case");
    }

    #[test]
    fn c2_1_ipv6_rules_are_normalised() {
        let g = local(&["[0:0::2]"]);
        assert!(g.check(Layer::Filter, "GET", "http://[::2]/").is_ok());
    }

    #[test]
    fn c2_2_unlisted_hosts_are_refused_and_recorded() {
        let g = local(&[]);
        let reason = g
            .check(Layer::Filter, "post", "https://tracker.example/collect")
            .unwrap_err();
        assert!(
            reason.contains("tracker.example:443 is not listed"),
            "{reason}"
        );
        assert_eq!(
            g.blocked(),
            [BlockedRequest {
                host: "tracker.example:443".into(),
                url: "https://tracker.example/collect".into(),
                method: "POST".into(),
                layer: "filter".into(),
                reason,
            }]
        );
    }

    #[test]
    fn c2_3_read_mode_allows_only_safe_methods() {
        let g = guard("http://localhost:3000", RunMode::Read, &[]);
        for method in ["GET", "head", "OPTIONS", "CONNECT"] {
            assert!(
                g.check(Layer::Filter, method, "http://localhost:3000/")
                    .is_ok()
            );
        }
        for method in ["POST", "PUT", "PATCH", "DELETE", "TRACE"] {
            for layer in [Layer::Filter, Layer::Proxy] {
                let reason = g
                    .check(layer, method, "http://localhost:3000/")
                    .unwrap_err();
                assert!(reason.contains("read-only"), "{reason}");
            }
        }
        let full = local(&[]);
        assert!(
            full.check(Layer::Filter, "DELETE", "http://localhost:3000/")
                .is_ok()
        );
    }

    #[test]
    fn c2_4_every_filter_call_spends_budget() {
        let allow = Vec::new();
        let target = Url::parse("http://localhost:3000").unwrap();
        let g = Guard::new(&target, RunMode::Full, &allow, 2).unwrap();
        assert!(
            g.check(Layer::Filter, "GET", "http://elsewhere.example/")
                .is_err()
        );
        assert!(
            g.check(Layer::Filter, "GET", "http://localhost:3000/")
                .is_ok()
        );
        assert!(
            g.check(Layer::Proxy, "GET", "http://localhost:3000/")
                .is_ok()
        );
        assert_eq!(
            g.requests_used(),
            2,
            "refused requests count; the proxy doesn't"
        );
        let reason = g
            .check(Layer::Filter, "GET", "http://localhost:3000/")
            .unwrap_err();
        assert_eq!(reason, "request budget used up");
        let reason = g
            .check(Layer::Proxy, "GET", "http://localhost:3000/")
            .unwrap_err();
        assert_eq!(reason, "request budget used up");
    }

    #[test]
    fn c2_5_schemes() {
        let g = local(&[]);
        assert!(g.check(Layer::Filter, "GET", "data:text/plain,hi").is_ok());
        assert!(
            g.check(Layer::Filter, "GET", "blob:http://localhost:3000/x")
                .is_ok()
        );
        assert!(g.check(Layer::Filter, "GET", "about:blank").is_ok());
        assert_eq!(g.requests_used(), 0);
        assert!(
            g.check(Layer::Filter, "GET", "file:///C:/Windows/win.ini")
                .is_err()
        );
        assert!(
            g.check(Layer::Filter, "GET", "ftp://localhost:3000/")
                .is_err()
        );
        assert!(g.check(Layer::Filter, "GET", "not a url").is_err());
        assert_eq!(g.requests_used(), 3);
    }

    #[test]
    fn c2_6_records_drop_secrets_from_the_url() {
        let g = local(&[]);
        let url = "https://user:pass@other.example/cb?token=abc123#frag";
        assert!(g.check(Layer::Filter, "GET", url).is_err());
        assert!(
            g.check(Layer::Filter, "GET", "http://x?token=abc123 not a url")
                .is_err()
        );
        let text = format!("{:?}", g.blocked());
        assert!(!text.contains("abc123") && !text.contains("pass"), "{text}");
        assert_eq!(g.blocked()[0].url, "https://other.example/cb");
    }

    #[test]
    fn c2_7_bad_allow_entries_are_errors() {
        let target = Url::parse("http://localhost:3000").unwrap();
        for entry in [
            "",
            "*.",
            "a b",
            "host:0",
            "host:99999",
            "host:x",
            "[::1",
            "[nope]",
            "http://x",
        ] {
            let error = Guard::new(&target, RunMode::Full, &[entry.to_owned()], 1).err();
            assert_eq!(
                error,
                Some(GuardError::BadHost(entry.to_owned())),
                "{entry:?}"
            );
        }
        let ftp = Url::parse("ftp://example.com").unwrap();
        assert_eq!(
            Guard::new(&ftp, RunMode::Read, &[], 1).err(),
            Some(GuardError::BadTarget)
        );
    }

    #[test]
    fn c3_3_live_targets_wait_for_ownership() {
        let g = guard("https://example.com", RunMode::Read, &[]);
        let reason = g
            .check(Layer::Filter, "GET", "https://example.com/")
            .unwrap_err();
        assert!(reason.contains("ownership"), "{reason}");
        assert!(
            g.check(Layer::Proxy, "CONNECT", "https://example.com:443/")
                .is_err()
        );
        assert!(
            g.check(Layer::Filter, "GET", g.ownership_url().as_str())
                .is_ok()
        );
        assert!(
            g.check(Layer::Filter, "HEAD", g.ownership_url().as_str())
                .is_err()
        );
    }

    #[tokio::test]
    async fn c3_1_localhost_needs_no_code() {
        assert_eq!(local(&[]).verify_ownership(None).await, Ok(()));
    }

    #[tokio::test]
    async fn c3_2_no_code_sends_nothing() {
        let calls = Arc::new(AtomicUsize::new(0));
        let g = guard("https://example.com", RunMode::Read, &[])
            .with_resolver(table(&[("example.com", "93.184.216.34")], calls.clone()));
        for code in [None, Some(""), Some("  ")] {
            let error = g.verify_ownership(code).await.unwrap_err();
            assert!(matches!(error, OwnershipError::NoCode { .. }), "{error}");
        }
        assert_eq!(calls.load(Ordering::SeqCst), 0, "not even a DNS lookup");
        assert_eq!(g.requests_used(), 0);
    }

    #[tokio::test]
    async fn c3_4_ownership_check_refuses_private_addresses() {
        let calls = Arc::new(AtomicUsize::new(0));
        let g = guard("https://intranet.example", RunMode::Read, &[])
            .with_resolver(table(&[("intranet.example", "10.0.0.5")], calls.clone()));
        let error = g.verify_ownership(Some("qa-123")).await.unwrap_err();
        assert!(
            matches!(&error, OwnershipError::Blocked(r) if r.contains("private")),
            "{error}"
        );
        assert!(!error.to_string().contains("qa-123"));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn c4_5_any_blocked_address_refuses_the_host() {
        let calls = Arc::new(AtomicUsize::new(0));
        let g =
            local(&["mixed.example", "metadata.example", "public.example"]).with_resolver(table(
                &[
                    ("mixed.example", "93.184.216.34"),
                    ("mixed.example", "192.168.0.10"),
                    ("metadata.example", "169.254.169.254"),
                    ("public.example", "93.184.216.34"),
                ],
                calls,
            ));
        for host in ["mixed.example", "metadata.example"] {
            let reason = g.vet(host, 80).await.unwrap_err();
            assert!(reason.contains("private"), "{reason}");
        }
        assert_eq!(
            g.vet("public.example", 80).await.unwrap(),
            [SocketAddr::from(([93, 184, 216, 34], 80))]
        );
        for literal in [
            "10.0.0.1",
            "169.254.169.254",
            "[fd00:ec2::254]",
            "127.0.0.2",
        ] {
            assert!(g.vet(literal, 80).await.is_err(), "{literal}");
        }
    }

    #[tokio::test]
    async fn c4_6_loopback_names_skip_dns_and_need_a_local_target() {
        let calls = Arc::new(AtomicUsize::new(0));
        let resolver = table(&[("localhost", "93.184.216.34")], calls.clone());
        let g = local(&[]).with_resolver(resolver.clone());
        let addrs = g.vet("localhost", 3000).await.unwrap();
        assert_eq!(
            addrs,
            [
                SocketAddr::from(([127, 0, 0, 1], 3000)),
                SocketAddr::from((Ipv6Addr::LOCALHOST, 3000))
            ]
        );
        assert!(g.vet("[::1]", 3000).await.is_ok());
        assert_eq!(calls.load(Ordering::SeqCst), 0, "never looked up in DNS");

        let live =
            guard("https://example.com", RunMode::Read, &["localhost"]).with_resolver(resolver);
        for host in ["localhost", "127.0.0.1", "[::1]"] {
            let reason = live.vet(host, 3000).await.unwrap_err();
            assert!(
                reason.contains("only when the target is localhost"),
                "{reason}"
            );
        }
    }

    #[tokio::test]
    async fn c4_6_local_runs_still_check_other_hosts() {
        let calls = Arc::new(AtomicUsize::new(0));
        let g =
            local(&["api.example"]).with_resolver(table(&[("api.example", "127.0.0.1")], calls));
        let reason = g
            .admit(Layer::Proxy, "GET", "http://api.example/")
            .await
            .unwrap_err();
        assert!(reason.contains("private"), "{reason}");
        assert_eq!(g.blocked()[0].layer, "proxy");
    }

    #[tokio::test]
    async fn unresolvable_hosts_are_refused() {
        let calls = Arc::new(AtomicUsize::new(0));
        let g = local(&["gone.example"]).with_resolver(table(&[], calls));
        let reason = g.vet("gone.example", 80).await.unwrap_err();
        assert_eq!(reason, "cannot resolve gone.example");
    }
}
