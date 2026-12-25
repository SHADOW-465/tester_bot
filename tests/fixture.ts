// Local fixture site: has known flaws on purpose, and a second "outside" site that must never be reached.
// Run by hand with `npm run fixture`, then: npm run qa -- run --url http://localhost:4000
import http from 'node:http';
import type { AddressInfo } from 'node:net';

export interface Fixture { url: string; outUrl: string; hits: string[]; outHits: string[]; close(): void }
const listen = (s: http.Server, port: number, host: string) => new Promise<number>(r => s.listen(port, host, () => r((s.address() as AddressInfo).port)));

export async function startFixture(opts: { host?: string; port?: number } = {}): Promise<Fixture> {
  const host = opts.host ?? '127.0.0.1';
  const outHits: string[] = [], hits: string[] = [];
  const outside = http.createServer((q, r) => { outHits.push(`${q.method} ${q.url}`); r.setHeader('access-control-allow-origin', '*'); r.end('outside'); });
  outside.on('upgrade', (q, s) => { outHits.push('WS ' + q.url); s.destroy(); });
  const outPort = await listen(outside, 0, '127.0.0.1');
  const out = `http://127.0.0.1:${outPort}`;
  const html = (r: http.ServerResponse, body: string, code = 200) => { r.writeHead(code, { 'content-type': 'text/html', 'set-cookie': 'session=abc123; Path=/' }); r.end(body); };
  const site = http.createServer((q, r) => {
    hits.push(`${q.method} ${q.url}`);
    const p = q.url!.split('?')[0];
    if (p === '/') return html(r, `<title>Home</title><a href="/about">About</a> <a href="/missing">Gone</a> <a href="/logout">Logout</a> <a href="/delete/1">Delete</a> <a href="${out}/link">Out</a>
<script>
console.error('boom on home');
const o='${out}';
fetch(o+'/fetch',{method:'POST',body:'x',mode:'no-cors'}).catch(()=>{});
new Image().src=o+'/img'; navigator.sendBeacon(o+'/beacon','x'); window.open(o+'/popup');
const f=document.createElement('iframe'); f.src=o+'/frame'; document.body.append(f);
try{new WebSocket(o.replace('http','ws')+'/ws')}catch(e){}
fetch('/api/thing',{method:'DELETE'}).catch(()=>{});
fetch('/api/thing',{method:'POST',body:'x'}).catch(()=>{});
</script>`);
    if (p === '/about') return html(r, '<title>About</title><a href="/">Home</a>');
    if (p === '/.env') { r.writeHead(200, { 'content-type': 'text/plain' }); return r.end('DB_PASSWORD=hunter2\n'); }
    if (p === '/.git/config') { r.writeHead(200, { 'content-type': 'text/plain' }); return r.end('[core]\n'); }
    r.writeHead(404, { 'content-type': 'text/plain' });
    r.end('not found');
  });
  const port = await listen(site, opts.port ?? 0, host);
  return { url: `http://${host === '127.0.0.1' ? 'localhost' : host}:${port}`, outUrl: out, hits, outHits, close: () => { site.closeAllConnections(); outside.closeAllConnections(); site.close(); outside.close(); } };
}

if (process.argv[1]?.endsWith('fixture.ts')) {
  const f = await startFixture({ port: 4000 });
  console.log(`Fixture site: ${f.url}  (outside site, must never be hit: ${f.outUrl})\nCtrl+C to stop`);
  process.on('SIGINT', () => { console.log('\noutside hits:', f.outHits.length ? f.outHits : 'none'); process.exit(0); });
}
