// Playwright sidecar for qa-runner (docs/specs/qa-runner.md). It drives the browser and reports what it
// saw; Rust decides everything. Protocol: one JSON object per line on stdin and stdout.
//   Rust -> here:  {"id": 1, "cmd": "visit", ...}        here -> Rust: {"id": 1, "ok": true, "result": {...}}
//   here -> Rust:  {"check": 7, "method": "GET", "url"}  Rust -> here: {"check": 7, "allow": true}
// stderr is for diagnostics only and never carries cookie or password values.
import readline from 'node:readline';
import { chromium, request } from 'playwright-core';
import type { APIRequestContext, Browser, BrowserContext, Locator, Page, Response } from 'playwright-core';
import { AxeBuilder } from '@axe-core/playwright';

type Json = Record<string, any>;
type Step = Json & { step: string };
type StorageState = Awaited<ReturnType<BrowserContext['storageState']>>;

const STEP_TIMEOUT = 10_000;
const NAV_TIMEOUT = 15_000;
const CHECK_TIMEOUT = 10_000;
const MAX_BODY = 64 * 1024;
const MARKER_TEXT = 'mk';

/** Console errors from the app, not the "blocked by client" noise our own refusals cause. */
const isAppError = (type: string, text: string) => type === 'error' && !text.includes('ERR_BLOCKED_BY_CLIENT');

const send = (message: Json) => process.stdout.write(JSON.stringify(message) + '\n');

// ---- The filter layer: every browser request is put to the Rust guard. No answer means no.
let nextCheck = 1;
const answers = new Map<number, (allow: boolean) => void>();
const refused = new Set<string>();

function ask(method: string, url: string): Promise<boolean> {
  const id = nextCheck++;
  return new Promise(resolve => {
    const timer = setTimeout(() => finish(false), CHECK_TIMEOUT);
    function finish(allow: boolean) {
      clearTimeout(timer);
      answers.delete(id);
      if (!allow) refused.add(url);
      resolve(allow);
    }
    answers.set(id, finish);
    send({ check: id, method, url });
  });
}

// ---- Browser state
let browser: Browser | undefined;
let proxy: { server: string } | undefined;
let base = '';
let crawlContext: BrowserContext | undefined;
let functionalContext: BrowserContext | undefined;
let saved: StorageState | undefined;

async function guardedContext(state?: StorageState): Promise<BrowserContext> {
  if (!browser) throw new Error('open first');
  const context = await browser.newContext({ serviceWorkers: 'block', acceptDownloads: false, storageState: state });
  await context.route('**/*', async route => {
    const r = route.request();
    if (await ask(r.method(), r.url())) await route.continue();
    else await route.abort('blockedbyclient');
  });
  return context;
}

/** A request context for `request` steps and fixed checks. It has no route hook, so each request is asked first. */
async function apiContext(state?: StorageState, cookieHeader?: string): Promise<APIRequestContext> {
  return request.newContext({
    proxy, storageState: state, maxRedirects: 0,
    extraHTTPHeaders: cookieHeader ? { cookie: cookieHeader } : undefined,
  });
}

const absolute = (target: string) => new URL(target, base).href;
const lower = (headers: Record<string, string>) => Object.fromEntries(Object.entries(headers).map(([k, v]) => [k.toLowerCase(), v]));
const truncate = (text: string) => (text.length > MAX_BODY ? text.slice(0, MAX_BODY) : text);
const firstLine = (e: unknown) => String((e as Error)?.message ?? e).split('\n')[0];

function locate(page: Page, target: string): Locator {
  const at = target.indexOf('=');
  const kind = at > 0 ? target.slice(0, at) : '';
  const value = target.slice(at + 1);
  switch (kind) {
    case 'label': return page.getByLabel(value);
    case 'testid': return page.getByTestId(value);
    case 'text': return page.getByText(value);
    case 'css': return page.locator(value);
    case 'role': {
      const m = /^([a-z]+)(?:\[name=(['"])(.*)\2\])?$/.exec(value);
      if (!m) throw new Error(`cannot read the role locator ${target}`);
      return page.getByRole(m[1] as Parameters<Page['getByRole']>[0], m[3] === undefined ? {} : { name: m[3] });
    }
    default: throw new Error(`unsupported locator ${target}: use label=, role=, testid=, text= or css=`);
  }
}

// ---- Commands
async function open(args: Json) {
  proxy = { server: args.proxy };
  base = args.base;
  browser = await chromium.launch({
    headless: true, channel: args.channel ?? undefined, executablePath: args.channel ? undefined : args.browser ?? undefined, proxy: { server: args.proxy, bypass: '<-loopback>' },
    args: ['--force-webrtc-ip-handling-policy=disable_non_proxied_udp', '--disable-background-networking', '--disable-component-update', '--no-first-run'],
  });
  crawlContext = await guardedContext();
  return { version: browser.version() };
}

async function visit(args: Json) {
  if (!crawlContext) throw new Error('open first');
  const page = await crawlContext.newPage();
  const requests: Json[] = [];
  const consoleErrors: string[] = [];
  page.on('console', m => { if (isAppError(m.type(), m.text())) consoleErrors.push(m.text().slice(0, 300)); });
  page.on('requestfinished', async r => {
    const response = await r.response().catch(() => null);
    requests.push({ url: r.url(), method: r.method(), type: r.resourceType(), status: response?.status() ?? 0, content_type: response?.headers()['content-type'] ?? '' });
  });
  page.on('requestfailed', r => {
    requests.push({ url: r.url(), method: r.method(), type: r.resourceType(), status: 0, failed: r.failure()?.errorText ?? 'failed', refused: refused.has(r.url()) });
  });
  let response: Response | null = null;
  let error: string | undefined;
  try {
    response = await page.goto(args.url, { waitUntil: 'load', timeout: NAV_TIMEOUT });
  } catch (e) {
    error = firstLine(e);
  }
  await page.waitForLoadState('networkidle', { timeout: 3000 }).catch(() => {});
  const html = /html/i.test(response?.headers()['content-type'] ?? '');
  const facts = html ? await page.evaluate(() => ({
    links: [...document.querySelectorAll('a[href]')].map(a => (a as HTMLAnchorElement).href),
    forms: [...document.querySelectorAll('form')].map(f => ({
      method: (f.getAttribute('method') ?? 'get').toLowerCase(),
      has_password: !!f.querySelector('input[type=password]'),
      has_file: !!f.querySelector('input[type=file]'),
      has_textarea: !!f.querySelector('textarea'),
      fields: [...f.querySelectorAll('input, textarea, select')].map(i => `${i.getAttribute('name') ?? ''} ${i.getAttribute('autocomplete') ?? ''} ${i.getAttribute('type') ?? ''}`.trim().toLowerCase()),
    })),
    text: (document.body?.innerText ?? '').slice(0, 20_000),
  })).catch(() => ({ links: [], forms: [], text: '' })) : { links: [], forms: [], text: '' };
  const cookies = (await crawlContext.cookies()).map(c => ({ name: c.name, domain: c.domain, path: c.path, http_only: c.httpOnly, secure: c.secure, same_site: c.sameSite }));
  await page.close();
  return {
    url: args.url, final_url: page.url(), status: response?.status() ?? 0, error,
    headers: response ? lower(response.headers()) : {}, html, ...facts, cookies, requests, console_errors: consoleErrors,
  };
}

/** One request, asked first and never following redirects. The body is returned to Rust, never stored. */
async function fetchOnce(args: Json) {
  const url = absolute(args.url);
  if (!(await ask(args.method ?? 'GET', url))) return { refused: true, status: 0, headers: {}, body: '', set_cookies: [] };
  const api = await apiContext(args.auth === 'session' ? saved : undefined, args.cookie_header);
  try {
    const r = await api.fetch(url, { method: args.method ?? 'GET', headers: args.headers, data: args.body, failOnStatusCode: false, timeout: NAV_TIMEOUT });
    const body = truncate(await r.text().catch(() => ''));
    const setCookies = r.headersArray().filter(h => h.name.toLowerCase() === 'set-cookie').map(h => h.value);
    return { refused: false, status: r.status(), headers: lower(r.headers()), body, set_cookies: setCookies };
  } catch (e) {
    return { refused: refused.has(url), status: 0, headers: {}, body: '', set_cookies: [], error: firstLine(e) };
  } finally {
    await api.dispose();
  }
}

class StepFailed extends Error {
  blocked: boolean;
  constructor(message: string, blocked = false) { super(message); this.blocked = blocked; }
}

async function navigate(page: Page, target: string): Promise<Response | null> {
  const url = absolute(target);
  try {
    return await page.goto(url, { waitUntil: 'load', timeout: NAV_TIMEOUT });
  } catch (e) {
    throw new StepFailed(firstLine(e), refused.has(url));
  }
}

async function runFunctional(args: Json) {
  if (!functionalContext) functionalContext = await guardedContext();
  const page = await functionalContext.newPage();
  const consoleErrors: string[] = [];
  page.on('console', m => { if (isAppError(m.type(), m.text())) consoleErrors.push(m.text().slice(0, 300)); });
  const steps: Step[] = args.case.steps;
  try {
    for (const [index, step] of steps.entries()) {
      try {
        await functionalStep(page, step, consoleErrors);
      } catch (e) {
        const blocked = e instanceof StepFailed ? e.blocked : false;
        return { passed: false, blocked, failed_step: index, error: firstLine(e) };
      }
    }
    return { passed: true, blocked: false };
  } finally {
    await page.close();
  }
}

async function functionalStep(page: Page, step: Step, consoleErrors: string[]) {
  const timeout = STEP_TIMEOUT;
  switch (step.step) {
    case 'goto': await navigate(page, step.target); return;
    case 'click': await locate(page, step.target).first().click({ timeout }); await page.waitForLoadState('load', { timeout: NAV_TIMEOUT }); return;
    case 'fill': await locate(page, step.target).first().fill(step.value, { timeout }); return;
    // A string matches an option's value or its label.
    case 'select': await locate(page, step.target).first().selectOption(step.value, { timeout }); return;
    case 'assert_visible': await locate(page, step.target).first().waitFor({ state: 'visible', timeout }); return;
    case 'assert_text': {
      const scope = step.target ? locate(page, step.target).first() : page.locator('body');
      await scope.getByText(step.value).first().waitFor({ state: 'visible', timeout });
      return;
    }
    case 'assert_url': {
      const want: string = step.value;
      await page.waitForURL(u => (want.startsWith('/') ? u.pathname === want : u.href.includes(want)), { timeout });
      return;
    }
    case 'assert_no_console_errors':
      if (consoleErrors.length) throw new StepFailed(`console errors: ${consoleErrors.slice(0, 3).join(' | ')}`);
      return;
    default: throw new StepFailed(`unknown functional step ${step.step}`);
  }
}

function saveState() {
  if (!functionalContext) return { saved: false };
  return functionalContext.storageState().then(state => { saved = state; return { saved: true, cookies: state.cookies.length }; });
}

/** The saved logged-in state's cookies: names and flags only, never values. */
function stateCookies() {
  return { cookies: (saved?.cookies ?? []).map(c => ({ name: c.name, domain: c.domain, path: c.path, http_only: c.httpOnly, secure: c.secure, same_site: c.sameSite })) };
}

const SESSION_LIKE = /sess|auth|token|sid|jwt/i;
const globMatch = (pattern: string, name: string) =>
  pattern === '*session*' ? SESSION_LIKE.test(name)
    : new RegExp('^' + pattern.split('*').map(p => p.replace(/[.+?^${}()|[\]\\]/g, '\\$&')).join('.*') + '$', 'i').test(name);

interface Last { status: number; headers: Record<string, string>; body: string; setCookies: string[] }

async function runSecurity(args: Json) {
  const steps: Step[] = args.case.steps;
  const session = await guardedContext(saved);
  const anonymous = await guardedContext();
  // The cookies held before any logout in this case, for `replay_captured_cookie`.
  const captured = (saved?.cookies ?? []).map(c => `${c.name}=${c.value}`).join('; ');
  let last: Last | undefined;
  let lastContext: BrowserContext = session;
  try {
    for (const [index, step] of steps.entries()) {
      try {
        const result = await securityStep(step, session, anonymous, captured, last, lastContext);
        if (result) { last = result.last ?? last; lastContext = result.context ?? lastContext; }
      } catch (e) {
        const blocked = e instanceof StepFailed ? e.blocked : false;
        return { passed: false, blocked, failed_step: index, error: firstLine(e) };
      }
    }
    return { passed: true, blocked: false };
  } finally {
    await session.close();
    await anonymous.close();
  }
}

async function securityStep(step: Step, session: BrowserContext, anonymous: BrowserContext, captured: string, last: Last | undefined, lastContext: BrowserContext)
  : Promise<{ last?: Last; context?: BrowserContext } | undefined> {
  const need = () => { if (!last) throw new StepFailed(`${step.step} needs a goto or request before it`); return last; };
  switch (step.step) {
    case 'goto': {
      const context = step.auth === 'none' ? anonymous : session;
      const page = await context.newPage();
      try {
        const r = await navigate(page, step.target);
        const body = truncate((await r?.text().catch(() => '')) ?? '') + '\n' + (await page.locator('body').innerText().catch(() => ''));
        const setCookies = r ? (await r.headersArray()).filter(h => h.name.toLowerCase() === 'set-cookie').map(h => h.value) : [];
        return { last: { status: r?.status() ?? 0, headers: r ? lower(r.headers()) : {}, body, setCookies }, context };
      } finally {
        await page.close();
      }
    }
    case 'request': {
      const auth = step.auth ?? 'session';
      const r = await fetchOnce({
        url: step.target, method: step.method, headers: step.headers,
        body: step.body === undefined ? undefined : JSON.stringify(step.body),
        auth: auth === 'session' ? 'session' : 'none', cookie_header: auth === 'replay_captured_cookie' ? captured : undefined,
      });
      if (r.refused) throw new StepFailed(`the guard refused ${step.method} ${step.target}`, true);
      if (r.error) throw new StepFailed(r.error);
      return { last: { status: r.status, headers: r.headers, body: r.body, setCookies: r.set_cookies } };
    }
    case 'check_header': {
      const value = need().headers[String(step.name).toLowerCase()];
      if (step.must_exist === true && value === undefined) throw new StepFailed(`header ${step.name} is missing`);
      if (step.must_exist === false && value !== undefined) throw new StepFailed(`header ${step.name} is present`);
      if (value !== undefined) {
        for (const bad of step.must_not_contain ?? []) if (value.toLowerCase().includes(String(bad).toLowerCase())) throw new StepFailed(`header ${step.name} contains ${bad}`);
        if (step.must_match !== undefined && !new RegExp(step.must_match, 'i').test(value)) throw new StepFailed(`header ${step.name} does not match ${step.must_match}`);
        if (step.must_not_equal !== undefined && value.trim().toLowerCase() === String(step.must_not_equal).trim().toLowerCase()) throw new StepFailed(`header ${step.name} equals ${step.must_not_equal}`);
      } else if (step.must_match !== undefined) {
        throw new StepFailed(`header ${step.name} is missing`);
      }
      return undefined;
    }
    case 'check_cookie': {
      const fromContext = (await lastContext.cookies()).map(c => ({ name: c.name, httpOnly: c.httpOnly, secure: c.secure, sameSite: c.sameSite as string }));
      const fromHeaders = (last?.setCookies ?? []).map(parseSetCookie);
      const cookies = [...fromContext, ...fromHeaders].filter(c => globMatch(step.name, c.name));
      if (!cookies.length) throw new StepFailed(`no cookie matches ${step.name}`);
      for (const c of cookies) {
        if (step.http_only !== undefined && c.httpOnly !== step.http_only) throw new StepFailed(`cookie ${c.name}: HttpOnly is ${c.httpOnly}`);
        if (step.secure !== undefined && c.secure !== step.secure) throw new StepFailed(`cookie ${c.name}: Secure is ${c.secure}`);
        if (step.same_site?.length && !step.same_site.includes(c.sameSite)) throw new StepFailed(`cookie ${c.name}: SameSite is ${c.sameSite}`);
      }
      return undefined;
    }
    case 'probe_reflect': return { last: await probeReflect(step, session) };
    case 'assert_status': {
      const status = need().status;
      if (!step.expected.includes(status)) throw new StepFailed(`status ${status}, expected ${step.expected.join(' or ')}`);
      return undefined;
    }
    case 'assert_text_absent': {
      const body = need().body;
      const found = (step.values as string[]).filter(v => body.includes(v));
      if (found.length) throw new StepFailed(`found ${found.map(v => JSON.stringify(v)).join(', ')}`);
      return undefined;
    }
    default: throw new StepFailed(`unknown security step ${step.step}`);
  }
}

function parseSetCookie(header: string) {
  const [pair, ...attrs] = header.split(';').map(s => s.trim());
  const flags = attrs.map(a => a.toLowerCase());
  const same = flags.find(f => f.startsWith('samesite='))?.slice(9) ?? '';
  return {
    name: pair.split('=')[0], httpOnly: flags.includes('httponly'), secure: flags.includes('secure'),
    sameSite: same ? same[0].toUpperCase() + same.slice(1) : 'Lax',
  };
}

/** Submits the harmless marker and passes only if it shows as text and no <b> element was created. */
async function probeReflect(step: Step, session: BrowserContext): Promise<Last> {
  const page = await session.newPage();
  try {
    await navigate(page, step.target);
    const field = page.getByLabel(step.field).or(page.locator(`[name="${String(step.field).replace(/"/g, '')}"]`)).first();
    await field.fill(step.marker, { timeout: STEP_TIMEOUT });
    await field.press('Enter', { timeout: STEP_TIMEOUT });
    await page.waitForLoadState('load', { timeout: NAV_TIMEOUT });
    const shown = await page.locator('body').innerText();
    const bold = await page.evaluate(text => [...document.querySelectorAll('b')].some(b => b.textContent === text), MARKER_TEXT);
    if (bold) throw new StepFailed('the marker was rendered as HTML: a <b> element was created');
    if (!shown.includes(step.marker)) throw new StepFailed('the marker did not show on the page');
    return { status: 200, headers: {}, body: shown, setCookies: [] };
  } finally {
    await page.close();
  }
}

async function axe(args: Json) {
  if (!crawlContext) throw new Error('open first');
  const page = await crawlContext.newPage();
  try {
    await page.goto(args.url, { waitUntil: 'load', timeout: NAV_TIMEOUT });
    const results = await new AxeBuilder({ page }).withTags(['wcag2a', 'wcag2aa']).analyze();
    return { violations: results.violations.map(v => ({ id: v.id, impact: v.impact ?? null, help: v.help, nodes: v.nodes.length })) };
  } finally {
    await page.close();
  }
}

async function close() {
  await browser?.close().catch(() => {});
  browser = undefined;
  return { closed: true };
}

const COMMANDS: Record<string, (args: Json) => Promise<Json> | Json> = {
  open, visit, fetch: fetchOnce, run_functional: runFunctional, save_state: saveState, state_cookies: stateCookies,
  run_security: runSecurity, axe, close,
};

// ---- Main loop
const lines = readline.createInterface({ input: process.stdin });
lines.on('line', async line => {
  let message: Json;
  try { message = JSON.parse(line); } catch { process.stderr.write('sidecar: a line was not JSON\n'); return; }
  if (typeof message.check === 'number') { answers.get(message.check)?.(message.allow === true); return; }
  const command = COMMANDS[message.cmd];
  try {
    if (!command) throw new Error(`unknown command ${message.cmd}`);
    send({ id: message.id, ok: true, result: await command(message) });
  } catch (e) {
    send({ id: message.id, ok: false, error: firstLine(e) });
  }
  if (message.cmd === 'close') process.exit(0);
});
lines.on('close', async () => { await close(); process.exit(0); });
