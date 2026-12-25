import fs from 'node:fs';
import path from 'node:path';
import { chromium, request } from 'playwright-core';
import type { Browser, BrowserContext, APIRequestContext } from 'playwright-core';
import { decide, startProxy } from './guard.ts';
import type { Guard } from './guard.ts';

export function findChromium(): string {
  const root = path.join(process.env.LOCALAPPDATA ?? '', 'ms-playwright');
  const dir = fs.existsSync(root) ? fs.readdirSync(root).filter(d => /^chromium-\d+$/.test(d)).sort().at(-1) : undefined;
  const exe = dir && fs.readdirSync(path.join(root, dir), { recursive: true }).map(String).find(f => /chrome\.exe$/.test(f));
  if (!dir || !exe) throw new Error('No Chromium found in %LOCALAPPDATA%\ms-playwright. Run: npx playwright-core install chromium  (or pass --browser <path>)');
  return path.join(root, dir, exe);
}

export interface Session { browser: Browser; context: BrowserContext; api: APIRequestContext; close(): Promise<void> }

/** Everything (pages, subresources, API calls) goes through the same filter + proxy. */
export async function openSession(g: Guard, exe: string): Promise<Session> {
  const px = await startProxy(g);
  const proxy = { server: `http://127.0.0.1:${px.port}`, bypass: '<-loopback>' };
  const browser = await chromium.launch({ executablePath: exe, headless: true, proxy, args: ['--force-webrtc-ip-handling-policy=disable_non_proxied_udp', '--disable-background-networking', '--disable-component-update', '--no-first-run'] });
  const context = await browser.newContext({ serviceWorkers: 'block', acceptDownloads: false });
  await context.route('**/*', r => {
    const q = r.request();
    return decide(g, 'filter', q.method(), q.url()) ? r.abort() : r.continue();
  });
  const api = await request.newContext({ proxy, maxRedirects: 0 } as any);
  return { browser, context, api, close: async () => { await api.dispose(); await browser.close().catch(() => {}); px.close(); } };
}
