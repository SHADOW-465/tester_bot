---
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
