---
app: My Web App
version: "1.0.0"
base_url: http://localhost:3000
mode: full
app_type:
  - saas
factors:
  - login
  - pii
allowed_hosts:
  - localhost:3000
test_accounts:
  user:
    - TEST_USER_EMAIL
    - TEST_USER_PASS
---
# My Web App — Test Document (`qa-doc.md`)

## 1. Overview
Describe what this application does, who uses it, and the primary goal of the run.
Note: Keep the whole file under ~8,000 tokens (~32,000 characters); never embed real passwords or API keys.

## 2. Routes
| Path | Login Required | Role / Notes |
| :--- | :--- | :--- |
| `/` | no | Public landing page |
| `/login` | no | Email + password sign-in form |
| `/dashboard` | yes | Signed-in user workspace |
| `/api/items` | yes | JSON API for user items |

## 3. Functional requirements
- FR-01 [P0] Given a registered user with `${TEST_USER_EMAIL}` and `${TEST_USER_PASS}`, when they log in on `/login`, then `/dashboard` loads and shows "Dashboard".
- FR-02 [P1] Given a signed-in user on `/dashboard`, when they submit a new item via `label=Title` and `role=button[name='Save']`, then the item appears in the list after reloading `/dashboard`.
- FR-03 [P2] Given a signed-in user on `/dashboard`, when they click `role=button[name='Log out']`, then `/login` loads and protected UI content is no longer visible.

## 4. Security requirements
- SR-01 [P0] `/dashboard` and `/api/items` require authentication; unauthenticated requests return `401`/`403` or redirect to `/login` without exposing user data.
- SR-02 [P0] Session cookies set by login must enable `HttpOnly` and `SameSite=Lax` (plus `Secure` on `https://` targets).
- SR-03 [P1] User-supplied text rendered in `/dashboard` must escape HTML markup safely without executing or injecting raw tags.

## 5. Data rules
- DR-01 [P1] Item title must be between 1 and 120 characters; empty or 121-character titles are rejected with a visible validation error.

## 6. Outside services
| Host | Purpose | Needed in `allowed_hosts`? |
| :--- | :--- | :--- |
| `localhost:3000` | Application server under test | yes |

## 7. Out of scope and known bugs
- Out of scope: External password-reset email inbox delivery and production payment settlement.
- Known bugs:
  - FR-03: Refreshing immediately after logout may briefly flash stale client cache before redirecting.
