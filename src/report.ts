import type { Run } from './run.ts';

const esc = (s: unknown) => String(s).replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]!);
const ORDER = { high: 0, medium: 1, low: 2 };

export const NOT_CHECKED = [
  'Access control between users (can user A see user B\'s data)',
  'Logged-in flows, forms and business logic (needs the AI and runner steps, not built yet)',
  'Accessibility (axe), known vulnerable packages (OSV) and secrets in code (gitleaks)',
  'Most of the OWASP Top 10: injection, XSS, CSRF, SSRF and more',
];

export function renderReport(r: Run): string {
  const fs = [...r.findings].sort((a, b) => ORDER[a.severity] - ORDER[b.severity]);
  const banner = r.state === 'completed' ? '' : `<p class="warn"><b>${r.state.toUpperCase()}</b>: ${esc(r.note ?? 'The run stopped before every check finished.')}</p>`;
  return `<!doctype html><html lang="en"><meta charset="utf-8"><title>QA report: ${esc(r.url)}</title>
<style>body{font:15px/1.5 system-ui,sans-serif;max-width:60rem;margin:2rem auto;padding:0 1rem;color:#1b1f23}h1{margin-bottom:0}.sub{color:#57606a}
.warn{background:#fff8c5;border:1px solid #d4a72c;padding:.6rem 1rem;border-radius:6px}.card{border:1px solid #d0d7de;border-radius:6px;padding:.6rem 1rem;margin:.6rem 0}
.high{border-left:6px solid #cf222e}.medium{border-left:6px solid #bf8700}.low{border-left:6px solid #6e7781}
code,pre{background:#f6f8fa;padding:.1rem .3rem;border-radius:4px}pre{padding:.5rem;overflow:auto}.tag{font-size:12px;border:1px solid #d0d7de;border-radius:10px;padding:0 .5rem;margin-left:.3rem}
table{border-collapse:collapse;width:100%}td,th{text-align:left;border-bottom:1px solid #eaeef2;padding:.25rem .5rem}</style>
<h1>Website QA &amp; safety report</h1><p class="sub">${esc(r.url)} &middot; mode: ${esc(r.mode)} &middot; ${esc(r.startedAt)} &middot; state: <b>${esc(r.state)}</b></p>
${banner}
<p><b>${fs.filter(f => f.severity === 'high').length}</b> high, <b>${fs.filter(f => f.severity === 'medium').length}</b> medium, <b>${fs.filter(f => f.severity === 'low').length}</b> low &middot; ${r.pages.length} pages crawled &middot; ${r.blocked.length} requests blocked by the guard</p>
<p><i>This is a basic check, not a penetration test. It does not cover the full OWASP Top 10.</i></p>
<h2>Findings</h2>${fs.length ? fs.map(f => `<div class="card ${f.severity}"><b>${esc(f.title)}</b><span class="tag">${esc(f.rule)}</span><span class="tag">${f.status === 'confirmed' ? 'confirmed' : 'needs a human look'}</span>
<div class="sub">${esc(f.url)}</div><p>${esc(f.evidence)}</p><p>Reproduce: <code>${esc(f.repro)}</code></p></div>`).join('') : '<p>No findings from the checks that ran.</p>'}
<h2>Not checked</h2><ul>${NOT_CHECKED.map(n => `<li>${esc(n)}</li>`).join('')}</ul>
<h2>Blocked by the guard</h2>${r.blocked.length ? `<p class="sub">If your app needs one of these hosts, list it with <code>--allow</code>.</p><table><tr><th>Layer</th><th>Request</th><th>Why</th></tr>${r.blocked.slice(0, 100).map(b => `<tr><td>${b.layer}</td><td>${esc(b.method)} ${esc(b.url)}</td><td>${esc(b.reason)}</td></tr>`).join('')}</table>` : '<p>Nothing was blocked.</p>'}
<h2>Pages crawled</h2><table><tr><th>Status</th><th>URL</th><th>Linked from</th></tr>${r.pages.map(p => `<tr><td>${p.status}</td><td>${esc(p.url)}</td><td>${esc(p.from)}</td></tr>`).join('')}</table>
<h2>Run settings</h2><pre>${esc(JSON.stringify({ mode: r.mode, allow: r.allow, limits: r.limits, requestsUsed: r.requestsUsed }, null, 2))}</pre></html>`;
}
