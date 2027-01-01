import { ApiError } from './api';
import { heldNow, hold } from './held';
import { dropLife, lostAtEnd, readLife, type Life } from './life';
import type { Source } from './hash';
import { newId } from './id';
import { isHere } from './owner';
import type { Classification, MissingReason } from './types';

// Recordings on this device. Every chunk is sealed with an AES-256-GCM key that the browser will not export. That
// protects copied files; it does not protect against someone who can use this browser profile. Chunks are written every second; after a crash
// everything up to the last chunk is still here.
//
// Everything here belongs to an account. Each function takes the owner first and finds, changes or deletes nothing of anybody else, whatever id it
// is given: ids stand in addresses, and those outlive a session. What a person does with a recording also needs that account to be the one that is signed in.

export interface Destination {
  workspace_id: string; title: string; classification: Classification; language_hints: string[]; translate_to: string[]; second_opinion: boolean;
}
export interface Recording {
  id: string; owner: string; created_at: string; mime: string; state: 'recording' | 'ready'; duration_ms: number; chunks: number; bytes: number;
  sha256: string | null; upload_id: string | null; item_id: string | null; destination: Destination | null;
  /** Where sound is missing, and whether it ended without anybody pressing Stop. */
  gaps?: readonly Gap[]; stopped?: Stopped | null;
  /** When the microphone was switched off. The recording is silent there. */
  mutes?: readonly Muted[];
  /** When it was stopped, and when the last piece of sound was stored. */
  ended_at?: string; last_at?: string;
  /** How long a person had paused it when the last piece was stored. Missing from an earlier version, which did not count that. */
  paused_ms?: number;
}
/** at_ms counts the stored sound before it. */
export interface Gap { at_ms: number; ms: number; noticed: string; reason?: MissingReason }
/** In the time that was recorded, without the pauses. to is null while it lasts. */
export interface Muted { from: number; to: number | null }
export interface Stopped { why: 'microphone' | 'recorder' | 'error' | 'crashed'; at: string; seen: boolean }
/** A picked file whose sending was cut short. The file itself is not kept, so the person chooses it again. */
export interface Pending { id: string; owner: string; started_at: string; name: string; size: number; sha256: string; destination: Destination }
interface Stored extends Omit<Recording, 'destination'> { sealed: Sealed | null }
interface Sealed { iv: Uint8Array<ArrayBuffer>; data: ArrayBuffer }

const DB = 'echoes-recordings';
let opening: Promise<IDBDatabase> | null = null;

function open(): Promise<IDBDatabase> {
  opening ??= new Promise<IDBDatabase>((resolve, reject) => {
    let r: IDBOpenDBRequest;
    // Some browsers refuse at once. The next try asks again all the same.
    try { r = indexedDB.open(DB, 1); } catch (e) { queueMicrotask(() => { opening = null; }); throw e; }
    r.onupgradeneeded = () => {
      r.result.createObjectStore('keys');
      r.result.createObjectStore('recordings', { keyPath: 'id' });
      r.result.createObjectStore('chunks');
      r.result.createObjectStore('pending', { keyPath: 'id' });
    };
    r.onsuccess = () => {
      r.result.onclose = () => { opening = null; };
      r.result.onversionchange = () => { r.result.close(); opening = null; };
      resolve(r.result);
    };
    r.onerror = () => { opening = null; reject(r.error ?? new Error('Storage could not be opened')); };
  });
  return opening;
}
async function tx<T>(stores: string[], mode: IDBTransactionMode, work: (s: (name: string) => IDBObjectStore) => IDBRequest<T> | null): Promise<T | undefined> {
  let begun = false;
  const run = (db: IDBDatabase) => new Promise<T | undefined>((resolve, reject) => {
    const t = db.transaction(stores, mode, { durability: 'strict' });
    begun = true;
    const req = work((n) => t.objectStore(n));
    t.oncomplete = () => resolve(req ? req.result : undefined);
    // Only here is it known why: while the error of a request is still on its way up, the transaction has none yet.
    t.onabort = () => reject(t.error ?? new DOMException('Storage failed', 'AbortError'));
  });
  try { return await run(await open()); } catch (e) {
    // Phones drop the connection of a page that was in the background, and do not always say so. Then it is opened once more, and only once.
    if (begun || !(e instanceof DOMException && e.name === 'InvalidStateError')) throw e;
    opening = null;
    return run(await open());
  }
}
const storedKey = () => tx<CryptoKey | undefined>(['keys'], 'readonly', (s) => s('keys').get('device') as IDBRequest<CryptoKey | undefined>);
async function key(): Promise<CryptoKey> {
  const old = await storedKey();
  if (old) return old;
  const fresh = await crypto.subtle.generateKey({ name: 'AES-GCM', length: 256 }, false, ['encrypt', 'decrypt']);
  // Two tabs may race here: add() fails for the second one because there is a key now, and it uses that. Any other failure is told, and not tried again here.
  try { await tx(['keys'], 'readwrite', (s) => s('keys').add(fresh, 'device')); } catch (e) { if (!(e instanceof DOMException && e.name === 'ConstraintError')) throw e; }
  const kept = await storedKey();
  if (!kept) throw new DOMException('The key of this device was not kept', 'InvalidStateError');
  return kept;
}
const bind = (s: string) => new TextEncoder().encode(s);
async function seal(plain: ArrayBuffer | Uint8Array<ArrayBuffer>, where: string): Promise<Sealed> {
  const iv = crypto.getRandomValues(new Uint8Array(12));
  return { iv, data: await crypto.subtle.encrypt({ name: 'AES-GCM', iv, additionalData: bind(where) }, await key(), plain) };
}
async function unseal(s: Sealed, where: string): Promise<ArrayBuffer> {
  return crypto.subtle.decrypt({ name: 'AES-GCM', iv: s.iv, additionalData: bind(where) }, await key(), s.data);
}

/** The one place that decides whose something is. */
const own = <T extends { owner: string }>(r: T | undefined, owner: string): T | undefined => (r?.owner === owner ? r : undefined);
/** For what a person does: the account has to be signed in now, in this tab and as far as the others have said. */
function present(owner: string) { if (!isHere(owner)) throw new ApiError(403, 'other_account', ''); }
const anyRow = (id: string) => tx<Stored | undefined>(['recordings'], 'readonly', (s) => s('recordings').get(id) as IDBRequest<Stored | undefined>);
const readRow = async (owner: string, id: string) => own(await anyRow(id), owner);
/** Whether an address leads to a recording of this person, of somebody else, or to none. Nothing else about it is told. */
export async function whose(owner: string, id: string): Promise<'mine' | 'other' | 'none'> { const r = await anyRow(id); return !r ? 'none' : own(r, owner) ? 'mine' : 'other'; }
async function toRecording(row: Stored): Promise<Recording> {
  const { sealed, ...rest } = row;
  // One that cannot be read is chosen again. It must not hide the others.
  const destination = sealed ? await unseal(sealed, row.id + ':destination').then((b) => JSON.parse(new TextDecoder().decode(b)) as Destination, () => null) : null;
  return { ...rest, destination };
}

/** Fails when the key for the sound cannot be kept: then nothing that is recorded could be kept either. */
export async function createRecording(owner: string, mime: string, id = newId()): Promise<string> {
  await key();
  const row: Stored = { id, owner, created_at: new Date().toISOString(), mime, state: 'recording', duration_ms: 0, chunks: 0, bytes: 0, sha256: null, upload_id: null, item_id: null, sealed: null };
  await tx(['recordings'], 'readwrite', (s) => s('recordings').put(row));
  return row.id;
}
/** Saves one chunk and the new totals together, so the count never claims a chunk that is not there. */
export async function addChunk(owner: string, id: string, n: number, blob: Blob, durationMs: number, pausedMs = 0): Promise<void> {
  const sealed = await seal(await blob.arrayBuffer(), id + ':' + n);
  let found = false;
  await tx(['recordings', 'chunks'], 'readwrite', (s) => {
    const r = s('recordings').get(id) as IDBRequest<Stored | undefined>;
    r.onsuccess = () => {
      if (!own(r.result, owner)) return;
      found = true;
      s('chunks').put(sealed, [id, n]);
      s('recordings').put({ ...r.result!, chunks: n + 1, bytes: r.result!.bytes + blob.size, duration_ms: durationMs, last_at: new Date().toISOString(), paused_ms: Math.round(pausedMs) } satisfies Stored);
    };
    return null;
  });
  if (!found) throw new Error('This recording was removed');
}
/** False when this person has no such recording. */
async function change(owner: string, id: string, f: (r: Stored) => Stored): Promise<boolean> {
  let found = false;
  await tx(['recordings'], 'readwrite', (s) => {
    const r = s('recordings').get(id) as IDBRequest<Stored | undefined>;
    r.onsuccess = () => { const mine = own(r.result, owner); if (mine) { found = true; s('recordings').put(f(mine)); } };
    return null;
  });
  return found;
}
export const markReady = (owner: string, id: string) => change(owner, id, (r) => ({ ...r, state: 'ready' }));
export const closeRecording = (owner: string, id: string, gaps: readonly Gap[], stopped: Stopped | null, more: Pick<Recording, 'ended_at' | 'mutes' | 'paused_ms'> = {}) => change(owner, id, (r) => ({ ...r, state: 'ready', gaps, stopped, ...more }));
/** Nobody closed it. It ended when the last piece was stored, or later when the device was still recording and could not store. Somebody has to say that they have seen it. */
const closeCrashed = (owner: string, id: string, life: Life | null) => change(owner, id, (r) => {
  const lost = lostAtEnd(r, life);
  return { ...r, state: 'ready', ...(lost ? { gaps: [...(r.gaps ?? []), lost], paused_ms: Math.round(life!.paused) } : {}), stopped: { why: 'crashed', at: lost ? life!.at : r.last_at ?? new Date(Date.parse(r.created_at) + r.duration_ms).toISOString(), seen: false } };
});
export const noteMutes = (owner: string, id: string, mutes: readonly Muted[]) => change(owner, id, (r) => ({ ...r, mutes }));
export const noteGaps = (owner: string, id: string, gaps: readonly Gap[]) => change(owner, id, (r) => ({ ...r, gaps }));
export async function noteSeen(owner: string, id: string) {
  await change(owner, id, (r) => (r.stopped ? { ...r, stopped: { ...r.stopped, seen: true } } : r));
  // One of which nothing at all could be stored was kept only to be told.
  if ((await readRow(owner, id))?.chunks === 0) await removeRecording(owner, id);
}
/** The newest of this person's recordings that stopped by itself without anybody knowing yet. */
export async function unseenStop(owner: string): Promise<(Stopped & { id: string; owner: string; kept_ms: number }) | null> {
  if (!canKeep()) return null;
  const r = (await listRecordings(owner)).mine.find((x) => x.stopped && !x.stopped.seen);
  return r?.stopped ? { ...r.stopped, id: r.id, owner, kept_ms: r.duration_ms } : null;
}
/** Takes away a recording that was never begun. One that holds any sound stays. */
export async function dropBegun(owner: string, id: string) {
  await tx(['recordings'], 'readwrite', (s) => {
    const r = s('recordings').get(id) as IDBRequest<Stored | undefined>;
    r.onsuccess = () => { if (own(r.result, owner)?.chunks === 0) s('recordings').delete(id); };
    return null;
  });
}
/** Remembers how far sending got, so that it can carry on after the page is closed. */
export const setSending = (owner: string, id: string, s: Partial<Pick<Recording, 'sha256' | 'upload_id' | 'item_id'>>) => change(owner, id, (r) => ({ ...r, ...s }));
export async function setDestination(owner: string, id: string, d: Destination) {
  present(owner);
  const sealed = await seal(bind(JSON.stringify(d)), id + ':destination');
  if (!await change(owner, id, (r) => ({ ...r, sealed }))) throw new ApiError(400, 'recording_gone', '');
}
export async function getRecording(owner: string, id: string): Promise<Recording | null> {
  present(owner);
  const row = await readRow(owner, id);
  return row ? toRecording(row) : null;
}
/** A person sees only their own recordings. Others are counted, so nobody clears a shared device by mistake. */
export async function listRecordings(owner: string): Promise<{ mine: Recording[]; others: number }> {
  const rows = (await tx<Stored[]>(['recordings'], 'readonly', (s) => s('recordings').getAll() as IDBRequest<Stored[]>)) ?? [];
  const mine = rows.filter((r) => r.owner === owner).sort((a, b) => b.created_at.localeCompare(a.created_at));
  return { mine: await Promise.all(mine.map(toRecording)), others: rows.length - mine.length };
}
const AHEAD = 64, TAG = 16;
/** The next piece, and where in the recording it begins. */
export interface Place { n: number; at: number }
/** The bytes of a recording between two places. Pieces before them are passed over. */
export async function readPieces(owner: string, id: string, place: Place, from: number, to: number): Promise<{ data: ArrayBuffer; place: Place }> {
  let { n, at } = place, ahead: Sealed[] = [];
  if (!await readRow(owner, id)) throw new Error('This recording is no longer on this device');
  const out = new Uint8Array(to - from);
  while (at < to) {
    if (!ahead.length) ahead = await tx<Sealed[]>(['chunks'], 'readonly', (s) => s('chunks').getAll(IDBKeyRange.bound([id, n], [id, n + AHEAD - 1])) as IDBRequest<Sealed[]>) ?? [];
    const s = ahead[0];
    if (!s) throw new Error('Part ' + (n + 1) + ' of this recording is missing');
    const end = at + s.data.byteLength - TAG;
    if (end > from) out.set(new Uint8Array(await unseal(s, id + ':' + n)).subarray(Math.max(0, from - at), to - at), Math.max(0, at - from));
    if (end > to) break;
    ahead.shift(); n++; at = end;
  }
  return { data: out.buffer, place: { n, at } };
}
/**
 * The same in a worker that ends afterwards. What storage hands over stays in memory until the browser tidies up, and it does not count
 * those bytes: sending three hours took 300 MB more than sending ten minutes. A worker takes all of it with it.
 */
function readAway(owner: string, id: string, place: Place, from: number, to: number): ReturnType<typeof readPieces> {
  if (typeof Worker === 'undefined') return readPieces(owner, id, place, from, to);
  return new Promise((resolve, reject) => {
    const w = new Worker(new URL('./read.worker.ts', import.meta.url), { type: 'module' });
    w.onmessage = (e: MessageEvent<Awaited<ReturnType<typeof readPieces>> | string>) => { w.terminate(); if (typeof e.data === 'string') reject(new Error(e.data)); else resolve(e.data); };
    w.onerror = () => { w.terminate(); reject(new Error('This recording could not be read')); };
    w.postMessage([owner, id, place, from, to]);
  });
}
/** A recording that is read in slices, best from its beginning to its end. Going back begins again. */
export async function openRecording(owner: string, id: string): Promise<Source> {
  present(owner);
  const row = await readRow(owner, id);
  if (!row) throw new Error('This recording is no longer on this device');
  let place: Place = { n: 0, at: 0 };
  return { size: row.bytes, read: async (from, to) => {
    present(owner);
    const r = await readAway(owner, id, from < place.at ? { n: 0, at: 0 } : place, from, to);
    place = r.place;
    return r.data;
  } };
}
/** All of it at once, only to save a copy. */
export async function readRecording(owner: string, id: string): Promise<Blob> {
  const src = await openRecording(owner, id), row = await readRow(owner, id), parts: Blob[] = [], step = 8 * 1024 * 1024;
  for (let at = 0; at < src.size; at += step) parts.push(new Blob([await src.read(at, Math.min(src.size, at + step))]));
  return new Blob(parts, { type: row!.mime });
}
export async function removeRecording(owner: string, id: string): Promise<void> {
  await tx(['recordings', 'chunks'], 'readwrite', (s) => {
    const r = s('recordings').get(id) as IDBRequest<Stored | undefined>;
    r.onsuccess = () => {
      // Whatever went wrong elsewhere: what is still being recorded is never deleted.
      if (!own(r.result, owner) || r.result!.state === 'recording') return;
      s('chunks').delete(IDBKeyRange.bound([id], [id, []]));
      s('recordings').delete(id);
    };
    return null;
  });
}
/** A recording without any sound this young may just be starting in another tab. */
const YOUNG_MS = 60_000;
export interface Kept extends Recording { /** Being recorded, sent or deleted at this moment, here or in another tab. */ held: boolean }
let looking: Promise<unknown> = Promise.resolve();
/** One look at a time: two at once would each take the other for a tab that is still recording. */
export function recover(owner: string): Promise<Kept[]> {
  const next = looking.then(() => recoverNow(owner));
  looking = next.catch(() => { /* told to whoever asked */ });
  return next;
}
/**
 * The person's own recordings as they are now. One that says "recording" while nobody holds it was cut short by a crash or
 * a flat battery: what was saved is a whole recording up to that point.
 */
async function recoverNow(owner: string): Promise<Kept[]> {
  const { mine } = await listRecordings(owner);
  const held = await heldNow(mine.map((r) => r.id));
  let changed = false;
  for (const r of mine) {
    if (r.state !== 'recording' || held.has(r.id)) continue;
    if (!r.chunks && Date.now() - Date.parse(r.created_at) < YOUNG_MS) continue;
    const h = await hold(r.id, 200);
    if (!h) { held.add(r.id); continue; }
    try { await closeCrashed(owner, r.id, readLife(r.id)); dropLife(r.id); const now = await readRow(owner, r.id); if (now && !now.chunks && !now.gaps?.length) await removeRecording(owner, r.id); changed = true; } finally { h.release(); }
  }
  return (changed ? (await listRecordings(owner)).mine : mine).map((r) => ({ ...r, held: held.has(r.id) }));
}

interface StoredPending { id: string; owner: string; started_at: string; sealed: Sealed }
export const canKeep = () => typeof indexedDB !== 'undefined' && !!crypto.subtle && !!navigator.locks;
export async function savePending(p: Pending) {
  const { id, owner, started_at, ...secret } = p;
  const row: StoredPending = { id, owner, started_at, sealed: await seal(bind(JSON.stringify(secret)), id + ':pending') };
  await tx(['pending'], 'readwrite', (s) => s('pending').put(row));
}
export async function listPending(owner: string): Promise<Pending[]> {
  const rows = (await tx<StoredPending[]>(['pending'], 'readonly', (s) => s('pending').getAll() as IDBRequest<StoredPending[]>)) ?? [];
  return Promise.all(rows.filter((r) => r.owner === owner).map(async ({ sealed, ...r }) => ({ ...r, ...(JSON.parse(new TextDecoder().decode(await unseal(sealed, r.id + ':pending'))) as Omit<Pending, 'id' | 'owner' | 'started_at'>) })));
}
export const removePending = (owner: string, id: string) => tx(['pending'], 'readwrite', (s) => {
  const r = s('pending').get(id) as IDBRequest<StoredPending | undefined>;
  r.onsuccess = () => { if (own(r.result, owner)) s('pending').delete(id); };
  return null;
});
