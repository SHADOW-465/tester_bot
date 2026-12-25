import type { Page, APIRequestContext, BrowserContext } from 'playwright-core';
import { decide } from './guard.ts';
import type { Guard } from './guard.ts';

export type Severity = 'high' | 'medium' | 'low';
export interface Finding { rule: string; title: string; severity: Severity; status: 'confirmed' | 'needs_review'; url: string; evidence: string; repro: string }
export interface PageInfo { url: string; status: number; from: string }

const HEADERS: [string, string, (h: Record<string, string>) => boolean, Severity, boolean][] = [
  ['HDR-01', 'content-security-policy', h => !!h['content-security-policy'], 'medium', false],
  ['HDR-02', 'strict-transport-security', h => !!h['strict-transport-security'], 'medium', true],
  ['HDR-03', 'x-content-type-options: nosniff', h => /nosniff/i.test(h['x-content-type-options'] ?? ''), 'low', false],
  ['HDR-04', 'frame-ancestors (or X-Frame-Options)', h => /frame-ancestors/i.test(h['content-security-policy'] ?? '') || !!h['x-frame-options'], 'medium', false],
  ['HDR-05', 'referrer-policy', h => !!h['referrer-policy'], 'low', false],
  ['HDR-06', 'permissions-policy', h => !!h['permissions-policy'], 'low', false],
];

export function checkHeaders(url: string, h: Record<string, string>): Finding[] {
  const https = url.startsWith('https:');
  return HEADERS.filter(([, , ok, , httpsOnly]) => (https || !httpsOnly) && !ok(h)).map(([rule, name, , severity]) => ({
    rule, title: `Missing security header: ${name}`, severity, status: 'confirmed' as const, url,
    evidence: `The response to ${url} has no ${name}.`, repro: `curl -I ${url}`,
  }));
}

export async function checkCookies(ctx: BrowserContext, base: string): Promise<Finding[]> {
  const https = base.startsWith('https:');
  const out: Finding[] = [];
  for (const c of await ctx.cookies()) {
    const session = /sess|auth|token|sid|jwt/i.test(c.name);
    const bad = [!c.httpOnly && 'HttpOnly', https && !c.secure && 'Secure', c.sameSite === 'None' && 'SameSite=Lax/Strict'].filter(Boolean);
    if (!bad.length) continue;
    out.push({ rule: 'CK-01', title: `Cookie "${c.name}" is missing ${bad.join(', ')}`, severity: session ? 'medium' : 'low', status: session ? 'confirmed' : 'needs_review',
      url: base, evidence: `Set by ${c.domain}${c.path}; looks like a ${session ? 'session' : 'non-session'} cookie. Value not recorded.`, repro: `Open ${base} and inspect cookies in DevTools > Application.` });
  }
  return out;
}

const EXPOSED: [string, RegExp | null][] = [
  ['/.env', /^[A-Z][A-Z0-9_]*\s*=/m], ['/.git/config', /\[core\]/], ['/.git/HEAD', /^ref:/],
  ['/.htpasswd', null], ['/backup.zip', null], ['/db.sqlite', null], ['/phpinfo.php', null], ['/server-status', null],
];

/** GET only, through the guard. Never stores the body (it may hold secrets). */
export async function checkExposed(api: APIRequestContext, g: Guard, origin: string): Promise<Finding[]> {
  const out: Finding[] = [];
  for (const [path, sig] of EXPOSED) {
    const url = origin + path;
    if (decide(g, 'filter', 'GET', url)) continue;
    const r = await api.get(url, { failOnStatusCode: false, timeout: 10000 }).catch(() => null);
    if (!r || r.status() !== 200) continue;
    const type = r.headers()['content-type'] ?? '';
    if (/html/i.test(type)) continue; // SPA fallback, not the file
    const body = await r.text().catch(() => '');
    const confirmed = !!sig && sig.test(body);
    if (sig && !confirmed) continue;
    out.push({ rule: 'EXP-01', title: `Sensitive file is publicly readable: ${path}`, severity: confirmed ? 'high' : 'medium', status: confirmed ? 'confirmed' : 'needs_review', url,
      evidence: `GET ${url} returned 200 (${type || 'no content-type'}, ${body.length} bytes). ${confirmed ? 'Content matches the expected file format.' : 'Content not inspected.'} Body deliberately not saved.`, repro: `curl -i ${url}` });
  }
  return out;
}

export async function checkTlsRedirect(api: APIRequestContext, g: Guard, base: string): Promise<Finding[]> {
  const u = new URL(base);
  if (u.protocol !== 'https:') return [];
  const url = `http://${u.hostname}/`;
  if (decide(g, 'filter', 'GET', url)) return []; // port 80 not listed: skipped, not failed
  const r = await api.get(url, { maxRedirects: 0, failOnStatusCode: false, timeout: 10000 }).catch(() => null);
  if (!r) return [];
  const loc = r.headers()['location'] ?? '';
  if (r.status() >= 300 && r.status() < 400 && loc.startsWith('https:')) return [];
  return [{ rule: 'TLS-01', title: 'HTTP does not redirect to HTTPS', severity: 'medium', status: 'confirmed', url, evidence: `GET ${url} returned ${r.status()}${loc ? ' to ' + loc : ''}.`, repro: `curl -I ${url}` }];
}

const SKIP_LINK = /logout|log-out|signout|sign-out|delete|remove|unsubscribe/i;
const norm = (s: string) => { try { const u = new URL(s); u.hash = ''; return u.href; } catch { return null; } };

export interface CrawlResult { pages: PageInfo[]; findings: Finding[]; headers: Record<string, string>; complete: boolean }

export async function crawl(page: Page, g: Guard, start: string, o: { maxPages: number; deadline: number; aborted: () => boolean; onPage: (p: PageInfo[]) => void }): Promise<CrawlResult> {
  const origin = new URL(start).origin;
  const queue: [string, string][] = [[start, '(start)']];
  const seen = new Set([norm(start)]);
  const res: CrawlResult = { pages: [], findings: [], headers: {}, complete: true };
  let current = start;
  const consoleSeen = new Set<string>();
  page.on('console', m => {
    if (m.type() !== 'error') return;
    const k = current + m.text();
    if (consoleSeen.has(k)) return;
    consoleSeen.add(k);
    res.findings.push({ rule: 'CON-01', title: 'Console error on page', severity: 'low', status: 'confirmed', url: current, evidence: m.text().slice(0, 300), repro: `Open ${current} with DevTools console.` });
  });
  page.on('requestfailed', r => {
    if (g.blocked.some(b => b.url === r.url())) return; // our own block, listed separately in the report
    res.findings.push({ rule: 'LNK-01', title: 'A request failed', severity: 'low', status: 'confirmed', url: current, evidence: `${r.method()} ${r.url()}: ${r.failure()?.errorText}`, repro: `Open ${current} with DevTools network tab.` });
  });
  page.on('response', r => {
    const s = r.status();
    if (s >= 400 && r.request().resourceType() !== 'document') res.findings.push({ rule: 'LNK-01', title: `Resource returned ${s}`, severity: 'low', status: 'confirmed', url: current, evidence: `${r.request().method()} ${r.url()} returned ${s}.`, repro: `curl -I ${r.url()}` });
    if (current.startsWith('https:') && r.url().startsWith('http:')) res.findings.push({ rule: 'MIX-01', title: 'HTTPS page loads an HTTP resource', severity: 'medium', status: 'confirmed', url: current, evidence: r.url(), repro: `Open ${current} and check the network tab.` });
  });

  while (queue.length) {
    if (res.pages.length >= o.maxPages || g.exhausted() || Date.now() > o.deadline || o.aborted()) break;
    const [url, from] = queue.shift()!;
    current = url;
    let status = 0;
    try {
      const r = await page.goto(url, { waitUntil: 'load', timeout: 15000 });
      status = r?.status() ?? 0;
      if (res.pages.length === 0 && r) res.headers = r.headers();
      if (status >= 400) res.findings.push({ rule: 'LNK-01', title: `Page returned ${status}`, severity: 'medium', status: 'confirmed', url, evidence: `${url} returned ${status}. Linked from ${from}.`, repro: `curl -I ${url}` });
      else if (/html/i.test(r?.headers()['content-type'] ?? '')) {
        for (const href of await page.$$eval('a[href]', as => as.map(a => (a as HTMLAnchorElement).href))) {
          const n = norm(href);
          if (!n || !n.startsWith(origin + '/') || seen.has(n) || SKIP_LINK.test(n.slice(origin.length))) continue;
          seen.add(n);
          queue.push([n, url]);
        }
      }
    } catch (e) {
      res.findings.push({ rule: 'LNK-01', title: 'Page failed to load', severity: 'medium', status: 'confirmed', url, evidence: `${(e as Error).message.split('\n')[0]}. Linked from ${from}.`, repro: `Open ${url} in a browser.` });
    }
    res.pages.push({ url, status, from });
    o.onPage(res.pages);
  }
  res.complete = queue.length === 0;
  return res;
}
