import fs from 'node:fs';
import path from 'node:path';
import { makeGuard, decide, isLocalHost } from './guard.ts';
import type { Blocked, Mode } from './guard.ts';
import { findChromium, openSession } from './browser.ts';
import { checkHeaders, checkCookies, checkExposed, checkTlsRedirect, crawl } from './checks.ts';
import type { Finding, PageInfo } from './checks.ts';
import { validateConfig, needsOwnership } from './scope.ts';
import type { Config } from './scope.ts';
import { renderReport } from './report.ts';

export interface Run {
  id: string; dir: string; url: string; mode: Mode; allow: string[]; limits: { maxPages: number; maxRequests: number; maxSeconds: number };
  state: 'running' | 'completed' | 'incomplete' | 'rejected' | 'failed'; note?: string; startedAt: string;
  requestsUsed: number; pages: PageInfo[]; findings: Finding[]; blocked: Blocked[];
}

export async function runCheck(c: Config, signal: AbortSignal): Promise<Run> {
  const bad = validateConfig(c);
  const base = new URL(bad ? "http://invalid.invalid" : c.url); // rejected configs never use it
  const id = new Date().toISOString().replace(/[-:T]/g, '').slice(0, 14);
  const dir = path.join(c.out, id);
  const g = makeGuard({ mode: c.mode, allow: [base.host, ...c.allow], checkPrivate: !isLocalHost(base.hostname), maxRequests: c.maxRequests });
  const run: Run = { id, dir, url: c.url, mode: c.mode, allow: g.allow, limits: { maxPages: c.maxPages, maxRequests: c.maxRequests, maxSeconds: c.maxSeconds },
    state: 'running', startedAt: new Date().toISOString(), requestsUsed: 0, pages: [], findings: [], blocked: g.blocked };
  fs.mkdirSync(dir, { recursive: true });
  const save = () => { run.requestsUsed = g.used; fs.writeFileSync(path.join(dir, 'run.json'), JSON.stringify(run, null, 2)); }; // no keys or ownership code in run
  const finish = (state: Run['state'], note?: string) => { run.state = state; run.note = note; save(); fs.writeFileSync(path.join(dir, 'report.html'), renderReport(run)); return run; };
  save();

  if (bad) return finish('rejected', bad); // before any browser or request exists

  let session;
  try {
    session = await openSession(g, c.browser ?? findChromium());
    if (needsOwnership(c)) {
      const url = `${base.origin}/.well-known/qa-check.txt`;
      const r = decide(g, 'filter', 'GET', url) ? null : await session.api.get(url, { failOnStatusCode: false, timeout: 10000 }).catch(() => null);
      if (!r || r.status() !== 200 || (await r.text()).trim() !== c.code) return finish('rejected', `Ownership code not found at ${url}`);
    }
    const page = await session.context.newPage();
    const crawled = await crawl(page, g, base.href, { maxPages: c.maxPages, deadline: Date.now() + c.maxSeconds * 1000, aborted: () => signal.aborted, onPage: p => { run.pages = p; save(); } });
    run.pages = crawled.pages;
    run.findings.push(...crawled.findings, ...checkHeaders(base.href, crawled.headers), ...await checkCookies(session.context, base.href));
    save();
    if (!signal.aborted) run.findings.push(...await checkExposed(session.api, g, base.origin), ...await checkTlsRedirect(session.api, g, base.href));
    const why = signal.aborted ? 'Stopped by the user (Ctrl+C).' : g.exhausted() ? 'Request budget used up.' : !crawled.complete ? 'Page or time limit reached before the whole site was crawled.' : '';
    return finish(why ? 'incomplete' : 'completed', why || undefined);
  } catch (e) {
    return finish('failed', (e as Error).message);
  } finally {
    await session?.close();
  }
}
