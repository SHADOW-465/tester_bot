// The guard: layer 1 = browser request filter (host + method), layer 2 = proxy (every connection + address vetting).
import http from 'node:http';
import net from 'node:net';
import dns from 'node:dns/promises';

export type Mode = 'full' | 'read';
export interface Blocked { layer: 'filter' | 'proxy'; method: string; url: string; reason: string }
export interface Guard {
  mode: Mode;
  allow: string[];
  checkPrivate: boolean;
  maxRequests: number;
  used: number;
  blocked: Blocked[];
  exhausted(): boolean;
  check(method: string, url: string): string | null;
}

const SAFE = ['GET', 'HEAD', 'OPTIONS'];
export const isLocalHost = (h: string) => ['localhost', '127.0.0.1', '[::1]'].includes(h);

export function makeGuard(o: { mode: Mode; allow: string[]; checkPrivate: boolean; maxRequests: number }): Guard {
  const g: Guard = {
    ...o, used: 0, blocked: [],
    exhausted: () => g.used >= g.maxRequests,
    check(method, url) {
      let u: URL;
      try { u = new URL(url); } catch { return 'bad url'; }
      if (!/^(https?|wss?):$/.test(u.protocol)) return null; // data:, blob:, about: never touch the network
      const port = u.port || (/s:$/.test(u.protocol) ? '443' : '80');
      const ok = g.allow.some(e => e.startsWith('*.') ? u.hostname.endsWith(e.slice(1)) : e.includes(':') && !e.endsWith(']') ? e === `${u.hostname}:${port}` : e === u.hostname);
      if (!ok) return `host ${u.host} is not listed`;
      if (g.mode === 'read' && method !== 'CONNECT' && !SAFE.includes(method)) return `${method} is not allowed in read-only mode`;
      return null;
    },
  };
  return g;
}

/** Record the attempt (every attempt uses budget, blocked or not). Returns the block reason or null. */
export function decide(g: Guard, layer: Blocked['layer'], method: string, url: string): string | null {
  if (layer === 'filter') g.used++; // the proxy sees the same requests again, so only layer 1 spends budget
  const reason = g.used > g.maxRequests ? 'request budget used up' : g.check(method, url);
  if (reason) g.blocked.push({ layer, method, url, reason });
  return reason;
}

export function isPrivate(ip: string): boolean {
  if (net.isIPv4(ip)) {
    const [a, b] = ip.split('.').map(Number);
    return a === 0 || a === 10 || a === 127 || (a === 169 && b === 254) || (a === 172 && b >= 16 && b <= 31) || (a === 192 && b === 168) || (a === 100 && b >= 64 && b <= 127) || a >= 224;
  }
  const x = ip.toLowerCase();
  if (x === '::1' || x === '::') return true;
  if (x.startsWith('::ffff:')) { const t = x.slice(7); return net.isIPv4(t) ? isPrivate(t) : true; }
  return /^f[cd]/.test(x) || /^fe[89ab]/.test(x);
}

type Lookup = (host: string, opts: any, cb: (...a: any[]) => void) => void;

/** Resolve once, vet every address, then connect only to those exact addresses (no second lookup). */
async function vet(g: Guard, hostname: string): Promise<Lookup | string> {
  const bare = hostname.replace(/^\[|\]$/g, '');
  let addrs: string[];
  try { addrs = net.isIP(bare) ? [bare] : (await dns.lookup(bare, { all: true })).map(a => a.address); } catch { return `cannot resolve ${hostname}`; }
  if (!addrs.length) return `cannot resolve ${hostname}`;
  if (g.checkPrivate && addrs.some(isPrivate)) return `${hostname} resolves to a private address`;
  return (_h, opts, cb) => {
    const list = addrs.map(address => ({ address, family: net.isIPv6(address) ? 6 : 4 }));
    opts?.all ? cb(null, list) : cb(null, list[0].address, list[0].family);
  };
}

export async function startProxy(g: Guard): Promise<{ port: number; close(): void }> {
  const p = http.createServer(async (q, r) => {
    let u: URL;
    try { u = new URL(q.url!); } catch { r.writeHead(400); return r.end(); }
    const reason = decide(g, 'proxy', q.method!, u.href) ?? null;
    const lk = reason ? reason : await vet(g, u.hostname);
    if (typeof lk === 'string') { if (!reason) g.blocked.push({ layer: 'proxy', method: q.method!, url: u.href, reason: lk }); r.writeHead(403); return r.end('blocked by qa guard: ' + lk); }
    const f = http.request({ host: u.hostname.replace(/^\[|\]$/g, ''), port: u.port || 80, path: u.pathname + u.search, method: q.method, headers: q.headers, lookup: lk as any },
      x => { r.writeHead(x.statusCode!, x.headers); x.pipe(r); });
    f.on('error', () => r.destroy());
    q.pipe(f);
  });
  p.on('connect', async (q, sock) => {
    sock.on('error', () => {});
    const [h, port] = [q.url!.replace(/:\d+$/, ''), q.url!.match(/:(\d+)$/)?.[1] ?? '443'];
    const reason = decide(g, 'proxy', 'CONNECT', `https://${h}:${port}/`);
    const lk = reason ?? await vet(g, h);
    if (typeof lk === 'string') { if (!reason) g.blocked.push({ layer: 'proxy', method: 'CONNECT', url: q.url!, reason: lk }); return void sock.end('HTTP/1.1 403 Forbidden\r\n\r\n'); }
    const c = net.connect({ host: h.replace(/^\[|\]$/g, ''), port: +port, lookup: lk as any }, () => { sock.write('HTTP/1.1 200 OK\r\n\r\n'); c.pipe(sock); sock.pipe(c); });
    c.on('error', () => sock.destroy());
    sock.on('close', () => c.destroy());
  });
  await new Promise<void>(r => p.listen(0, '127.0.0.1', r)); // 127.0.0.1 only: 0.0.0.0 triggers the Windows firewall prompt
  return { port: (p.address() as net.AddressInfo).port, close: () => { p.closeAllConnections(); p.close(); } };
}
