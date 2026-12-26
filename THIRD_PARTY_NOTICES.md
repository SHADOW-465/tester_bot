# Third-party notices

The Windows release ships or downloads these programs. Each keeps its own licence.

| Program | Licence | Where it comes from |
| :--- | :--- | :--- |
| Node.js (`node.exe`, unchanged and signed) | MIT | https://nodejs.org |
| Playwright (`playwright-core`) | Apache-2.0 | https://github.com/microsoft/playwright |
| axe-core (`@axe-core/playwright`) | MPL-2.0 | https://github.com/dequelabs/axe-core |
| Chromium headless shell (downloaded by `qa setup`) | BSD-3-Clause and others | https://playwright.dev |
| gitleaks (downloaded by `qa setup`, SHA-256 checked) | MIT | https://github.com/gitleaks/gitleaks |
| camofox-browser (research ZIP) | MIT | https://github.com/jo-inc/camofox-browser |
| Camoufox (research ZIP) | MPL-2.0 | https://github.com/daijro/camoufox |

Camoufox is a modified Firefox. Its source code, which the MPL-2.0 asks us to point to, is at
https://github.com/daijro/camoufox. The Rust crates the tool is built from are listed in `Cargo.lock`.
