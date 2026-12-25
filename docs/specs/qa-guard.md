# Spec: qa-guard (issue #5)
Date: 2026-12-25   Status: draft (built on branch issue-5-qa-guard)

## My rough points (written before the interview)
Taken from issue #5, spec_v2 section 4 and the TypeScript guard in `src/guard.ts`. Showmik chose tokio + hyper for the proxy and reqwest + rustls for the ownership fetch (docs/DECISIONS.md).

## What and why
The guard is the one way out to the network. It decides whether a request may go (host, mode, budget, ownership), and its proxy connects only to addresses it has checked itself. Later crates call it: the browser sidecar (#9) asks it about every request and points Chromium at its proxy.

Two layers, as in spec v2:
- **Filter** (`Guard::check`): asked about every request before it leaves the browser. It sees the method of HTTPS requests too, and it is the only layer that spends the request budget
- **Proxy**: every connection, including redirects, WebSockets and anything the filter missed. It resolves the host itself and connects to that exact address

## Acceptance criteria
### 1. Addresses (`addr.rs`)
1.1 Blocked: `0.0.0.0/8`, `10/8`, `100.64/10`, `127/8`, `169.254/16` (cloud metadata `169.254.169.254` included), `172.16/12`, `192.0.0/24`, `192.0.2/24`, `192.88.99/24`, `192.168/16`, `198.18/15`, `198.51.100/24`, `203.0.113/24`, `224/4` and `240/4` (broadcast included)
1.2 Blocked: `::`, `::1`, `::/96`, `fc00::/7` (so `fd00:ec2::254` too), `fe80::/10`, `fec0::/10`, `ff00::/8`, `100::/64`, `2001::/32` (Teredo), `2001:2::/48`, `2001:db8::/32`, `3fff::/20`, `64:ff9b:1::/48`
1.3 IPv6 forms that carry an IPv4 address (`::ffff:a.b.c.d`, `64:ff9b::a.b.c.d`, `2002:aabb:ccdd::`) are judged by that IPv4 address
1.4 Ordinary public addresses (for example `93.184.216.34`, `2606:4700::1111`) are not blocked

### 2. The filter (`Guard::check`)
2.1 The target's own host and port are always allowed. Other hosts must be listed: `host` (any port), `host:port` (that port only; 80 and 443 are filled in from the scheme), `*.domain` (subdomains, not the domain itself), `[v6]` and `[v6]:port`
2.2 A request to a host that isn't listed is refused, and recorded with host, URL, method, layer and reason
2.3 Read mode allows only `GET`, `HEAD` and `OPTIONS`. `POST`, `PUT`, `PATCH`, `DELETE` and the rest are refused at both layers
2.4 Each filter call for a network URL spends one request from the budget, refused or not. After the budget is spent, everything is refused with "request budget used up". The proxy doesn't spend budget, because it sees the same requests again
2.5 `data:`, `blob:` and `about:` URLs pass without spending budget. Any other non-HTTP scheme, and any URL that doesn't parse, is refused
2.6 A recorded URL never keeps its query string, fragment, user name or password
2.7 A bad allowed-host entry is an error when the guard is built, not a silent skip

### 3. Ownership (`Guard::verify_ownership`)
3.1 A localhost target (`localhost`, `127.0.0.1`, `[::1]`) needs no code and sends no request
3.2 A live target with no code is refused before anything is sent. Not even a DNS lookup happens
3.3 Until ownership is verified, every request to a live target is refused, except the one to `/.well-known/qa-check.txt`
3.4 That one request goes through the same checks and address pinning as any other, follows no redirect, ignores any system proxy, stops after 10 seconds, and reads at most 4 KiB
3.5 It passes only on status 200 with a body that, trimmed, equals the code. Errors never repeat the code or the body

### 4. The proxy (`Proxy::start`)
4.1 It listens on `127.0.0.1` only, on a port the OS picks
4.2 It forwards allowed plain-HTTP requests (with the path, not the full URL) and tunnels allowed `CONNECT` requests
4.3 A refused request gets `403` and the guard never opens a connection for it
4.4 Each request resolves the host once, and connects only to the addresses that were checked (no second lookup, so no DNS rebinding)
4.5 A host is refused if any of its addresses is blocked, even when another one is public
4.6 Loopback names (`localhost`, `127.0.0.1`, `[::1]`) are never looked up in DNS. They are allowed only when the target itself is localhost
4.7 Hop-by-hop and `Proxy-*` headers are not passed on, in either direction
4.8 `Proxy::close` stops it, including open connections and tunnels

### 5. Checks
5.1 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` and `cargo test -p qa-guard --locked` pass (CI runs them on Windows)

## Edge cases
- In read mode, HTTPS methods are hidden from the proxy inside the tunnel. The filter layer is what refuses a `POST` there
- During a localhost run, any other allowed host is still checked for private addresses (the TypeScript guard skipped that check on local runs)
- A staging site on a private network address is refused. `Guard::allow_private_addresses` lifts the block, and only tests use it so far

## Out of scope
- Wiring the guard into the browser and crawler (#9) and the CLI (#11). The TypeScript guard in `src/` stays in use until then
- `blocked_hosts` advice text for the report (#9, #11). The guard records the raw entries
- HTTPS inspection: the proxy tunnels TLS and never decrypts it
- WebRTC and downloads: browser settings, handled in #9
