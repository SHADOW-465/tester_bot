# Spec: MVP steps 1 to 3 (guard, checks without AI, HTML report)
Date: 2026-12-25   Status: draft (built; waiting for Showmik's OK)

## My rough points (written before the interview)
1. Desktop-style app was asked for, but Showmik chose CLI only (see DECISIONS.md)
2. No AI in this MVP; judge whether the report is useful on a real app (plan_v3 step 3)
3. Guard must hold: nothing leaves the listed hosts

## What and why
`qa run --url <site>` crawls a site through the guard, runs fixed checks and writes `report.html` and `run.json`. Code decides every result. Done when the report is useful on one of Showmik's own apps.

## Acceptance criteria
1.1 With a fixture site as base, requests to an unlisted host never arrive, in full and in read-only mode (direct, redirect, fetch, image, beacon, popup, iframe, WebSocket)
1.2 In read-only mode the site's log shows no POST, PUT, PATCH or DELETE; in full mode they pass
1.3 A non-local URL without a matching ownership code is refused before any request is sent
1.4 A host that resolves to a private or loopback address is refused when the base is a live site
2.1 The crawler stays on the base origin, skips logout/delete/unsubscribe links, and stops at the page, request and time caps with state `incomplete`
2.2 Fixed checks give findings with rule ID, evidence and repro: HDR-01..06, CK-01, EXP-01, LNK-01, CON-01, MIX-01, TLS-01
2.3 EXP-01 never stores the body of an exposed file
3.1 `report.html` is one file, escapes all page-derived text, says "This is a basic check, not a penetration test. It does not cover the full OWASP Top 10." and lists what was not checked
3.2 `run.json` is written after every page; Ctrl+C leaves a readable report marked INCOMPLETE
3.3 No API key or ownership code is saved

## Edge cases
- Dev servers that bind only IPv6 `::1`: the proxy tries every address it vetted
- SPA fallback returning 200 HTML for `/.env` is not an exposed file

## Out of scope (later build steps)
AI agents, test doc loader, rule tiers (all findings use baseline severity), runner steps, gitleaks/OSV folder checks, axe accessibility, Windows ZIP

## Open questions
- Tested here: HTTP only. HTTPS, WebRTC and downloads are untested in the guard
- In read-only mode over HTTPS the proxy cannot see methods inside the tunnel; layer 1 (browser filter) enforces them
