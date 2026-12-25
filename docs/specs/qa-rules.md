# Spec: qa-rules (issue #7)
Date: 2026-12-25   Status: draft (built on branch issue-7-qa-rules)

## My rough points (written before the interview)
Taken from issue #7, plan_v3 section 2 and SPEC.md section 3. Showmik agreed serde_yaml_ng for the YAML (docs/DECISIONS.md).

## What and why
Code, not the AI, decides how strict a run is and whether it failed. `qa-rules` turns what the doc declares and what the crawler saw into a `Profile` (app types, factors, score, tier). It loads the rule packs and picks the rules that apply. It then turns each check's outcome into a `Verdict` with a tier-aware severity, which `qa_core::verify::overall_status` compares with the tier's threshold.

## Acceptance criteria
### 1. Rule packs (`rules/*.yaml`, `pack.rs`)
1.1 Six packs ship in `rules/`: `base`, `auth`, `ugc`, `commerce`, `api`, `access`, with the security and functional rules of plan_v3 section 2
1.2 Each rule has exactly `id, pack, agent, check, severity, modes, min_tier, evidence`; an unknown or missing field is an error
1.3 A rule is rejected if: its `pack` isn't its file's name, its ID isn't like `HDR-01`, its agent is `report`, `check` or `evidence` is empty, or `modes` is empty or repeats a mode. IDs are unique across all packs. Every problem is reported together
1.4 `XSS-01` and `COM-01` run in `full` mode only
1.5 Each pack's SHA-256 (over the BOM- and CRLF-normalized text) is kept for `run.json`
1.6 `--rules-dir` replaces a bundled pack with `<dir>/<pack>.yaml` and sets `custom` (the `CUSTOM RULES` banner). A `.yaml` or `.yml` file there that isn't a known pack is an error, never ignored
1.7 `select` returns the rules of the profile's packs whose `modes` include the run mode and whose `min_tier` is at or below the tier

### 2. Profile (`profile.rs`)
2.1 App types are detected as in plan_v3 section 2, and an app can be several: `content` (post or comment forms), `saas` (login form or session cookie), `shop` (cart or checkout, or a payment provider host), `api` (JSON responses or an OpenAPI file), `admin` (`/admin` routes or role words), `static` (no forms and no login)
2.2 Each type adds its packs: always `base`; `content` adds `ugc`; `saas` adds `auth`; `shop` adds `auth` and `commerce`; `api` adds `api`; `admin` adds `auth` and `access`
2.3 Factors are the declared ones plus the detected ones. A declared factor can add to the score but never removes a detected one
2.4 Weights: login 2, pii 2, payments 3, file upload 2, user content 2, admin area 2, public API 1, third-party scripts 1, multi-tenant 3
2.5 Score 0–2 is L1, 3–6 is L2, 7 or more is L3. `payments` or `multi_tenant` is always L3, declared or detected
2.6 A request to a known payment provider (Stripe, PayPal, Razorpay and others) counts as `payments` even if the doc doesn't declare it
2.7 `TierPolicy` gives the rest of the tier table: retries 2/1/0, negative cases per P0 flow 0/1/2, and console errors checked on P0 flows at L3

### 3. Verdicts (`verdict.rs`)
3.1 A missing security header (`HDR-*`) is a warning at L1, a failure at L2 for CSP (`HDR-01`) and HSTS (`HDR-02`) only, and a failure for every header at L3. "Warning" means a `fail` verdict with a severity below the tier's threshold
3.2 Any other rule fails at its own severity, compared with the threshold (L1 critical, L2 high, L3 medium)
3.3 A failed requirement case (no rule) takes its severity from the requirement's priority: P0 critical, P1 high, P2 medium. So it fails the run exactly when the tier requires that priority to be covered
3.4 A failure whose rule or requirement ID appears in the doc's "Out of scope and known bugs" section becomes `known`
3.5 Passed, blocked, skipped and needs-review outcomes keep their status, with no severity
3.6 `impact` says whether a verdict is a pass, a warning, a failure or a known bug, matching `overall_status`

### 4. Checks
4.1 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` and `cargo test -p qa-rules --locked` pass (CI runs them on Windows)

## Out of scope
- Running the checks (#9) and writing `run.json` (#11). This crate decides; it doesn't fetch
- How the crawler spots each signal (#9). The profile takes the signals as input

## Choices to confirm
- Functional rules have their own IDs, since the plan names only the security ones: `LOGIN-01..04`, `POST-01..03`, `CART-01..02`, `SHAPE-01`, `ADMIN-01`
- Rules that need to log in or write (`AUTH-02`, `AUTH-03`, the login, post, cart and admin flows) are `full` mode only, because read mode blocks the POST they need
- 3.3: requirement priority sets a failed requirement's severity (P0 critical, P1 high, P2 medium)
- Every rule starts at `min_tier: L1`; the field is there for custom packs
