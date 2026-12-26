---
app: Fixture Site
version: 1.0
base_url: http://localhost:4000
mode: full
app_type: static
factors: third_party_scripts
allowed_hosts: localhost:4000
---
# Fixture Site test document

## 1. Overview
A tiny public test site with a few deliberate flaws.

## 2. Routes
| Path | Login |
| :- | :- |
| / | no |
| /about | no |

## 3. Functional requirements
- FR-01 [P0] Given a visitor, when they open /, then the page loads without console errors.
- FR-02 [P1] Given a visitor, when they open /about, then it shows a link back to Home.

## 4. Security requirements
- SR-01 [P0] Secret files such as /.env and /.git/config must not be served.
- SR-02 [P1] The site must not send requests to hosts that are not on the allowed list.

## 5. Data rules
- DR-01 [P2] The site stores no user data.

## 6. Outside services
None.

## 7. Out of scope and known bugs
- The /missing page is intentionally absent.
