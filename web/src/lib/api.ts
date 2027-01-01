import { nowBoth, used } from './idle';
import type { Page } from './types';

export const BASE = '/api/v1';

export class ApiError extends Error {
  readonly status: number;
  readonly code: string;
  readonly requestId: string | null;
  readonly retryAfter: number | null;
  /** Whose signatures are missing. */
  readonly signers: readonly string[];
  /** Which file of a list it is about, counted from 1. */
  file: number | null = null;
  constructor(status: number, code: string, message: string, requestId: string | null = null, retryAfter: number | null = null, signers: readonly string[] = []) {
    super(message);
    this.name = 'ApiError';
    this.status = status;
    this.code = code;
    this.requestId = requestId;
    this.retryAfter = retryAfter;
    this.signers = signers;
  }
  get offline() { return this.status === 0; }
}

const BACKGROUND = 'X-Echoes-Background';
type Method = 'GET' | 'POST' | 'PUT' | 'PATCH' | 'DELETE';
let onSignedOut: () => void = () => {}, onHandedOver: () => void = () => {};
/** Called when a request finds that the session has ended, or that the device is in the hands of a witness. */
export function setSessionHandlers(signedOut: () => void, handedOver: () => void) { onSignedOut = signedOut; onHandedOver = handedOver; }
export const isSignedOut = (e: unknown) => e instanceof ApiError && e.status === 401 && e.code === 'unauthenticated';
export const isHandedOver = (e: unknown) => e instanceof ApiError && e.status === 403 && e.code === 'handed_over';
/** After such an error the page may show something else than the server has: another person was first, or the work was done and only the answer was lost. */
export const isOutdated = (e: unknown) => isPassing(e) || (e instanceof ApiError && (e.code === 'revision_conflict' || e.code === 'seen_changed'));
/** It may work a little later without anything being changed. */
export const isPassing = (e: unknown) => e instanceof ApiError && (e.offline || e.status === 429 || e.status === 408 || (e.status >= 500 && e.status !== 507));
function notice(e: ApiError) { if (isSignedOut(e)) onSignedOut(); else if (isHandedOver(e)) onHandedOver(); }

export function parseError(status: number, body: string, retryAfter: string | null = null): ApiError {
  let code = 'http_' + status;
  let message = '';
  let rid: string | null = null, signers: string[] = [], file: number | null = null;
  try {
    const e = (JSON.parse(body) as { error?: { code?: unknown; message?: unknown; request_id?: unknown; signers?: unknown; file?: unknown } }).error;
    if (typeof e?.code === 'string') code = e.code;
    if (typeof e?.message === 'string') message = e.message;
    if (typeof e?.request_id === 'string') rid = e.request_id;
    if (typeof e?.file === 'number') file = e.file;
    if (Array.isArray(e?.signers)) signers = e.signers.filter((x) => ['witness', 'interpreter', 'officer'].includes(x as string)) as string[];
  } catch { /* a proxy may answer with HTML; the status still tells us enough */ }
  const wait = retryAfter ? Number(retryAfter) : NaN;
  const err = new ApiError(status, code, message, rid, Number.isFinite(wait) ? wait : null, signers);
  err.file = file;
  return err;
}

let writing = 0, wrote = -Infinity;
/** This page changed something a moment ago, so news of a change by the same person is most likely its own. */
export const justWrote = () => writing > 0 || performance.now() - wrote < 3000;

export async function request<T>(method: Method, path: string, body?: unknown, signal?: AbortSignal, more: Record<string, string> = {}): Promise<T> {
  if (method === 'GET' || path.startsWith('/uploads')) return ask<T>(method, path, body, signal, more);
  writing++;
  try { return await ask<T>(method, path, body, signal, more); } finally { writing--; wrote = performance.now(); }
}
async function ask<T>(method: Method, path: string, body: unknown, signal: AbortSignal | undefined, more: Record<string, string>): Promise<T> {
  const headers: Record<string, string> = { Accept: 'application/json', ...more };
  if (method !== 'GET') headers['X-Echoes'] = '1';
  if (body !== undefined && !(body instanceof FormData)) headers['Content-Type'] = 'application/json';
  const asked = nowBoth();
  let res: Response;
  try {
    res = await fetch(BASE + path, {
      method, headers, signal: signal ?? null, credentials: 'same-origin', cache: 'no-store',
      body: body === undefined ? null : body instanceof FormData ? body : JSON.stringify(body),
    });
  } catch (e) {
    if (e instanceof DOMException && e.name === 'AbortError') throw e;
    throw new ApiError(0, 'offline', '');
  }
  const text = await res.text();
  if (!res.ok) {
    const err = parseError(res.status, text, res.headers.get('Retry-After'));
    notice(err);
    throw err;
  }
  if (!(BACKGROUND in more)) used(asked, path);
  return (text ? JSON.parse(text) : undefined) as T;
}

/** Marks a request that the page makes by itself: it is answered, but it does not keep the session alive. */
export const BY_ITSELF = { [BACKGROUND]: '1' };
export const get = <T,>(path: string, signal?: AbortSignal, byItself = false) => request<T>('GET', path, undefined, signal, byItself ? BY_ITSELF : {});
export const post = <T = void,>(path: string, body: unknown = {}, headers?: Record<string, string>) => request<T>('POST', path, body, undefined, headers);
export const put = <T = void,>(path: string, body: unknown) => request<T>('PUT', path, body);
export const patch = <T = void,>(path: string, body: unknown) => request<T>('PATCH', path, body);
export const del = <T = void,>(path: string) => request<T>('DELETE', path);

/** Builds a query string and leaves out empty values. */
export function qs(params: Record<string, string | number | boolean | null | undefined>): string {
  const p = new URLSearchParams();
  for (const [k, v] of Object.entries(params)) if (v !== undefined && v !== null && v !== '') p.set(k, String(v));
  const s = p.toString();
  return s ? '?' + s : '';
}

/** Reads every page of a list. The limit stops a server fault from looping for ever. */
export async function getAll<T>(path: string, maxPages = 100): Promise<T[]> {
  const out: T[] = [];
  let cursor: string | null = null;
  for (let i = 0; i < maxPages; i++) {
    const sep = path.includes('?') ? '&' : '?';
    const page: Page<T> = await get<Page<T>>(cursor ? path + sep + 'cursor=' + encodeURIComponent(cursor) : path);
    out.push(...page.items);
    cursor = page.next;
    if (!cursor) break;
  }
  return out;
}

/** Sends one part of a file. XMLHttpRequest, because fetch cannot report how much has gone out. */
export function sendPart(path: string, part: ArrayBuffer, sha256: string, onProgress: (bytes: number) => void, signal?: AbortSignal): Promise<{ received: number[]; /** The last part was the end of it. */ item_id?: string }> {
  return new Promise((resolve, reject) => {
    const x = new XMLHttpRequest(), asked = nowBoth();
    x.open('PUT', BASE + path);
    x.setRequestHeader('X-Echoes', '1');
    x.setRequestHeader('X-Part-Sha256', sha256);
    x.setRequestHeader('Content-Type', 'application/octet-stream');
    // A part that has made no progress for this long is stuck: give up and send it again.
    let alive = window.setTimeout(() => x.abort(), 60_000);
    let stuck = true;
    const stop = () => { stuck = false; x.abort(); };
    // Afterwards nothing may hold on to the part that was sent.
    x.onloadend = () => signal?.removeEventListener('abort', stop);
    const beat = () => { clearTimeout(alive); alive = window.setTimeout(() => x.abort(), 60_000); };
    x.upload.onprogress = (e) => { beat(); onProgress(e.loaded); };
    x.onload = () => {
      clearTimeout(alive);
      if (x.status >= 200 && x.status < 300) { used(asked, path); resolve(JSON.parse(x.responseText) as { received: number[]; item_id?: string }); return; }
      const err = parseError(x.status, x.responseText, x.getResponseHeader('Retry-After'));
      notice(err);
      reject(err);
    };
    x.onerror = () => { clearTimeout(alive); reject(new ApiError(0, 'offline', '')); };
    x.onabort = () => { clearTimeout(alive); reject(stuck ? new ApiError(0, 'offline', '') : new DOMException('Stopped', 'AbortError')); };
    signal?.addEventListener('abort', stop, { once: true });
    x.send(new Blob([part]));
  });
}
