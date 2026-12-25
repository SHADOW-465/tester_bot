import { parseArgs } from 'node:util';
import path from 'node:path';
import { runCheck } from './run.ts';
import { newCode } from './scope.ts';
import { isLocalHost } from './guard.ts';
import type { Mode } from './guard.ts';

const USAGE = `Website QA & Safety Checker (MVP: no AI)

  qa run --url <url> [--mode full|read] [--allow host,host] [--code <ownership code>]
         [--out dir] [--max-pages 25] [--max-requests 500] [--max-seconds 120] [--browser path]
  qa code        print a new ownership code to publish at /.well-known/qa-check.txt
  qa version

Localhost defaults to full mode; any other site is read-only and needs --code.`;

const { positionals, values: v } = parseArgs({ allowPositionals: true, options: {
  url: { type: 'string' }, mode: { type: 'string' }, allow: { type: 'string' }, code: { type: 'string' }, out: { type: 'string', default: 'qa-runs' },
  'max-pages': { type: 'string', default: '25' }, 'max-requests': { type: 'string', default: '500' }, 'max-seconds': { type: 'string', default: '120' }, browser: { type: 'string' },
} });

const cmd = positionals[0];
if (cmd === 'version') console.log(`qa 0.1.0 (node ${process.versions.node})`);
else if (cmd === 'code') console.log(newCode());
else if (cmd === 'run' && v.url) {
  let host = '';
  try { host = new URL(v.url).hostname; } catch {}
  const mode = (v.mode ?? (isLocalHost(host) ? 'full' : 'read')) as Mode;
  if (mode !== 'full' && mode !== 'read') { console.error('--mode must be full or read'); process.exit(2); }
  const ac = new AbortController();
  process.once('SIGINT', () => { console.error('\nStopping... writing a partial report (Ctrl+C again to quit now)'); ac.abort(); process.once('SIGINT', () => process.exit(130)); });
  const run = await runCheck({
    url: v.url, mode, allow: v.allow?.split(',').map(s => s.trim()).filter(Boolean) ?? [], code: v.code ?? process.env.QA_OWNERSHIP_CODE, out: path.resolve(v.out!),
    maxPages: +v['max-pages']!, maxRequests: +v['max-requests']!, maxSeconds: +v['max-seconds']!, browser: v.browser,
  }, ac.signal);
  const n = (s: string) => run.findings.filter(f => f.severity === s).length;
  console.log(`${run.state.toUpperCase()}${run.note ? ': ' + run.note : ''}\n${run.pages.length} pages, ${n('high')} high / ${n('medium')} medium / ${n('low')} low findings, ${run.blocked.length} blocked\nReport: ${path.join(run.dir, 'report.html')}`);
  process.exit(run.state === 'rejected' || run.state === 'failed' ? 2 : 0);
} else { console.log(USAGE); process.exit(cmd ? 2 : 0); }
