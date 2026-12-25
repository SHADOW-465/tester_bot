import { isLocalHost } from './guard.ts';
import type { Mode } from './guard.ts';
import { randomBytes } from 'node:crypto';

export const newCode = () => 'qa-' + randomBytes(12).toString('hex');

export interface Config { url: string; mode: Mode; allow: string[]; code?: string; out: string; maxPages: number; maxRequests: number; maxSeconds: number; browser?: string }

/** Checks that need no network. A failure here means no request is sent at all. */
export function validateConfig(c: Config): string | null {
  let u: URL;
  try { u = new URL(c.url); } catch { return `Not a valid URL: ${c.url}`; }
  if (!/^https?:$/.test(u.protocol)) return 'Only http and https URLs are supported';
  if (!isLocalHost(u.hostname) && !c.code) return `${u.hostname} is not localhost, so I need proof you own it. Run "qa code", publish the code at ${u.origin}/.well-known/qa-check.txt, then pass --code <code>`;
  return null;
}

export const needsOwnership = (c: Config) => !isLocalHost(new URL(c.url).hostname);
