import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { runCheck } from '../src/run.ts';
import { startFixture } from './fixture.ts';
import { isPrivate } from '../src/guard.ts';
import type { Config } from '../src/scope.ts';

const out = fs.mkdtempSync(path.join(os.tmpdir(), 'qa-test-'));
after(() => fs.rmSync(out, { recursive: true, force: true }));
const cfg = (url: string, mode: 'full' | 'read', extra: Partial<Config> = {}): Config =>
  ({ url, mode, allow: [], out, maxPages: 25, maxRequests: 500, maxSeconds: 60, ...extra });
const go = (c: Config) => runCheck(c, new AbortController().signal);
const unsafe = (h: string[]) => h.filter(x => /^(POST|PUT|PATCH|DELETE) /.test(x));

test('1.1 + 1.2 full mode: nothing reaches the outside host; writes pass', async () => {
  const f = await startFixture();
  const run = await go(cfg(f.url, 'full'));
  f.close();
  assert.equal(run.state, 'completed');
  assert.deepEqual(f.outHits, []);
  assert.ok(unsafe(f.hits).length >= 2, 'POST and DELETE should reach the fixture in full mode');
  assert.ok(run.blocked.length > 0);
});

test('1.1 + 1.2 read mode: nothing outside, no POST/PUT/PATCH/DELETE', async () => {
  const f = await startFixture();
  const run = await go(cfg(f.url, 'read'));
  f.close();
  assert.deepEqual(f.outHits, []);
  assert.deepEqual(unsafe(f.hits), []);
  assert.ok(run.pages.length >= 2);
});

test('2.1 + 2.2 + 2.3 + 3.x findings, skipped links, report, run.json', async () => {
  const f = await startFixture();
  const run = await go(cfg(f.url, 'full'));
  f.close();
  const rules = new Set(run.findings.map(x => x.rule));
  for (const r of ['HDR-01', 'HDR-04', 'CK-01', 'EXP-01', 'CON-01', 'LNK-01']) assert.ok(rules.has(r), 'missing ' + r);
  assert.ok(!f.hits.some(h => /logout|delete\/1/.test(h)), 'logout/delete links must not be followed');
  assert.ok(run.findings.some(x => x.rule === 'EXP-01' && x.url.endsWith('/.env') && x.status === 'confirmed'));
  const json = fs.readFileSync(path.join(run.dir, 'run.json'), 'utf8');
  assert.ok(!json.includes('hunter2'), 'exposed file body must not be saved');
  const html = fs.readFileSync(path.join(run.dir, 'report.html'), 'utf8');
  assert.ok(html.includes('not a penetration test'));
  assert.ok(html.includes('Not checked'));
  assert.ok(!html.includes('hunter2'));
});

test('2.1 request budget stops the run as incomplete', async () => {
  const f = await startFixture();
  const run = await go(cfg(f.url, 'full', { maxRequests: 3 }));
  f.close();
  assert.equal(run.state, 'incomplete');
  assert.ok(fs.existsSync(path.join(run.dir, 'report.html')));
});

test('3.2 abort leaves an INCOMPLETE report', async () => {
  const f = await startFixture();
  const ac = new AbortController();
  ac.abort();
  const run = await runCheck(cfg(f.url, 'full'), ac.signal);
  f.close();
  assert.equal(run.state, 'incomplete');
  assert.match(fs.readFileSync(path.join(run.dir, 'report.html'), 'utf8'), /INCOMPLETE/);
});

test('1.3 live site without ownership code: refused before any request', async () => {
  const f = await startFixture({ host: '127.0.0.2' });
  const run = await go(cfg(f.url, 'read'));
  f.close();
  assert.equal(run.state, 'rejected');
  assert.deepEqual(f.hits, []);
});

test('1.3 + 1.4 live site with a code: private address refused, no request reaches it', async () => {
  const f = await startFixture({ host: '127.0.0.2' });
  const run = await go(cfg(f.url, 'read', { code: 'x' }));
  f.close();
  assert.equal(run.state, 'rejected');
  assert.deepEqual(f.hits, []);
  assert.ok(run.blocked.some(b => /private address/.test(b.reason)), JSON.stringify(run.blocked));
});

test('1.4 private address ranges', () => {
  for (const ip of ['127.0.0.1', '10.1.2.3', '192.168.1.1', '172.16.0.1', '169.254.169.254', '::1', 'fd00::1', 'fe80::1', '::ffff:127.0.0.1']) assert.ok(isPrivate(ip), ip);
  for (const ip of ['8.8.8.8', '93.184.216.34', '2606:4700::1111']) assert.ok(!isPrivate(ip), ip);
});
