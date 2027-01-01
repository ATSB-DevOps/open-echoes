import { useSyncExternalStore } from 'react';
import { captureOf } from './capture';
import { ApiError, del, get, isHandedOver, isPassing, isSignedOut, post, sendPart } from './api';
import { fromFile, hashFile, type Source } from './hash';
import { hold, type Hold } from './held';
import { newId } from './id';
import { byItself, invalidate } from './query';
import { isAnother, isHere } from './owner';
import { onLeave } from './session';
import type { Handover, Item, Me, SentCapture, UploadDone, UploadState } from './types';
import { canKeep, getRecording, openRecording, removePending, removeRecording, savePending, setSending, type Destination, type Pending, type Recording } from './vault';

export type Phase = 'reading' | 'sending' | 'checking' | 'waiting' | 'done' | 'failed';
export interface Upload { id: string; name: string; phase: Phase; progress: number; item: Item | null; error: unknown; recordingId: string | null }
interface Task {
  up: Upload; owner: string; load: () => Promise<Source>; dest: Destination; source: 'upload' | 'recording';
  hash: string | null; uploadId: string | null; itemId: string | null; mustMatch: string | null; stop: AbortController;
  /** The same try asks under the same key, so a lost answer never makes a second upload. */
  key: string;
  /** What this device knows about its own recording. */
  capture: SentCapture | null;
}

const tasks = new Map<string, Task>();
const subs = new Set<() => void>();
let list: Upload[] = [];
let working = false;
let retry = 0;

const unfinished = (p: Phase) => p !== 'done' && p !== 'failed';
export const isSending = () => list.some((u) => unfinished(u.phase));
/** The recordings among them. */
export const sendingNow = (): ReadonlySet<string | undefined> => new Set(list.filter((u) => unfinished(u.phase)).map((u) => u.recordingId ?? undefined));
const warn = (e: BeforeUnloadEvent) => e.preventDefault();
function publish() {
  list = [...tasks.values()].map((t) => t.up);
  // On every page, not only where the file was chosen: closing the tab would cut it short.
  if (isSending()) window.addEventListener('beforeunload', warn); else window.removeEventListener('beforeunload', warn);
  subs.forEach((f) => f());
}
function set(t: Task, change: Partial<Upload>) { t.up = { ...t.up, ...change }; if (tasks.has(t.up.id)) publish(); }

/** Parts still to send, in order. The last part is usually shorter. */
export function partsLeft(size: number, partSize: number, received: readonly number[]): { n: number; from: number; to: number }[] {
  const have = new Set(received);
  const out: { n: number; from: number; to: number }[] = [];
  for (let n = 0; n * partSize < size; n++) if (!have.has(n)) out.push({ n, from: n * partSize, to: Math.min(size, (n + 1) * partSize) });
  return out;
}

/** Sends one file at a time. A lost connection leaves the task waiting; it carries on from the last part that arrived. */
async function pump() {
  if (working) return;
  working = true;
  clearTimeout(retry);
  try {
    for (;;) {
      const t = [...tasks.values()].find((x) => x.up.phase === 'reading') ?? [...tasks.values()].find((x) => x.up.phase === 'waiting');
      if (!t) break;
      const again = await send(t);
      if (again === 'later') retry = window.setTimeout(() => void pump(), 6000);
      if (again !== 'no') break;
    }
  } finally { working = false; }
}

/**
 * What is sent goes out under the session of whoever is signed in, and that can have changed in another tab since this was begun. So the server is
 * asked whose session it is, while this recording is held, and nothing of one person is ever sent as another's.
 */
async function sameAccount(t: Task, signal: AbortSignal) {
  const who = isHere(t.owner) ? await get<Me | { handover: Handover }>('/me', signal, true) : null;
  if (who && !('user' in who)) throw new ApiError(403, 'handed_over', '');
  if (who?.user.id !== t.owner || !isHere(t.owner)) throw new ApiError(403, 'other_account', '');
}
/** Says when to try again: later by itself, once someone is signed in again, or not at all. */
async function send(t: Task): Promise<'no' | 'later' | 'signed-in'> {
  const signal = t.stop.signal;
  let held: Hold | null = null;
  try {
    const rec = t.up.recordingId;
    if (rec) {
      held = await hold(rec);
      if (!held) throw new ApiError(400, 'held_elsewhere', '');
    }
    await sameAccount(t, signal);
    if (rec) {
      const now = await getRecording(t.owner, rec);
      if (!now) throw new ApiError(400, 'recording_gone', '');
      if (now.state !== 'ready') throw new ApiError(400, 'still_recording', '');
      // Another tab may have begun, finished or given up sending it since this try was made.
      t.hash = now.sha256; t.uploadId = now.upload_id; t.itemId = now.item_id; t.capture = captureOf(now);
    }
    if (!t.itemId) {
      const src = await t.load();
      if (!src.size) throw new ApiError(400, 'empty_file', '');
      if (!t.hash) {
        set(t, { phase: 'reading', progress: 0 });
        t.hash = await hashFile(src, (p) => set(t, { progress: p }), signal);
        if (t.mustMatch && t.mustMatch !== t.hash) throw new ApiError(409, 'different_file', '');
        await note(t, { sha256: t.hash });
      }
      // What counts from here on is what was sent, not how much of the file was read.
      if (!t.uploadId) set(t, { progress: 0 });
      const state = await openUpload(t, src.size);
      if ('item_id' in state) t.itemId = state.item_id; else {
        let sent = src.size - partsLeft(src.size, state.part_size, state.received).reduce((n, p) => n + p.to - p.from, 0);
        set(t, { phase: 'sending', progress: sent / src.size, error: null });
        for (const p of partsLeft(src.size, state.part_size, state.received)) {
          const part = await src.read(p.from, p.to);
          const sum = await hashFile(part, undefined, signal);
          await sendPart('/uploads/' + state.id + '/parts/' + p.n, part, sum, (b) => set(t, { phase: 'sending', progress: Math.min(1, (sent + Math.min(b, p.to - p.from)) / src.size) }), signal);
          sent += p.to - p.from;
          set(t, { progress: sent / src.size });
        }
        const made = await post<{ item: Item } | UploadDone>('/uploads/' + state.id + '/complete');
        t.itemId = 'item' in made ? made.item.id : made.item_id;
      }
      if (rec) await note(t, { item_id: t.itemId }); else await unlist(t);
      byItself(() => invalidate('/items', '/workspaces'));
    }
    if (!t.hash) t.hash = await hashFile(await t.load(), undefined, signal);
    set(t, { phase: 'checking', progress: 0, error: null });
    // The server may take its time to check a long file. The next one does not wait for that.
    const lent = held;
    held = null;
    void settle(t, t.itemId, t.hash, lent);
    return 'no';
  } catch (e) { return await failed(t, e); } finally { held?.release(); }
}
/** Waits until the server has checked the file, and only then lets go of the copy on this device. */
async function settle(t: Task, itemId: string, hash: string, held: Hold | null) {
  const rec = t.up.recordingId, signal = t.stop.signal;
  try {
    const item = await confirmed(itemId, hash, signal);
    if (rec) {
      // The only copy goes only when all of it, as it is on this device now, is what the server has.
      if (await hashFile(await openRecording(t.owner, rec), undefined, signal) !== item.sha256) {
        await setSending(t.owner, rec, { sha256: null, upload_id: null, item_id: null });
        t.hash = t.uploadId = t.itemId = null; t.key = newId();
        throw new ApiError(400, 'copy_kept', '');
      }
      await removeRecording(t.owner, rec);
    }
    set(t, { phase: 'done', progress: 1, item });
    byItself(() => invalidate('/items', '/workspaces'));
  } catch (e) {
    if (await failed(t, e) === 'later') { clearTimeout(retry); retry = window.setTimeout(() => void pump(), 6000); }
  } finally { held?.release(); }
}
async function failed(t: Task, e: unknown): Promise<'no' | 'later' | 'signed-in'> {
  if (t.stop.signal.aborted) return 'no';
  // It belongs to somebody else than whoever is here now. Their recording waits on the device for them; the list here forgets it, name and all.
  if (isAnother(t.owner) || (e instanceof ApiError && e.code === 'other_account')) { t.stop.abort(); tasks.delete(t.up.id); publish(); return 'no'; }
  if (isSignedOut(e) || isHandedOver(e)) { set(t, { phase: 'waiting', error: e }); return 'signed-in'; }
  // Another try has finished it: asking again tells which item it became.
  if (isPassing(e) || (e instanceof ApiError && e.code === 'upload_complete')) { set(t, { phase: 'waiting', error: e }); return 'later'; }
  // The wrong file was picked: what the server already holds of the right one stays, and this try has no claim on it.
  if (e instanceof ApiError && e.code === 'different_file') { t.uploadId = null; t.hash = null; } else if (e instanceof ApiError && (e.status === 409 || e.code === 'item_gone')) await forget(t);
  set(t, { phase: 'failed', error: e });
  return 'no';
}
/** Continues an upload the server still holds; otherwise begins a new one. */
async function openUpload(t: Task, size: number): Promise<UploadState | UploadDone> {
  if (t.uploadId) {
    try { return await get<UploadState | UploadDone>('/uploads/' + t.uploadId); } catch (e) { if (!(e instanceof ApiError) || (e.status !== 404 && e.status !== 410)) throw e; await forget(t); }
  }
  const d = t.dest;
  const s = await post<UploadState | UploadDone>('/uploads', {
    workspace_id: d.workspace_id, filename: t.up.name, size, ...(d.title ? { title: d.title } : {}), classification: d.classification, language_hints: d.language_hints, source: t.source, client_sha256: t.hash,
    options: { diarize: true, second_opinion: d.second_opinion, translate_to: d.translate_to }, ...(t.capture ? { capture: t.capture } : {}),
  }, { 'Idempotency-Key': t.key }).catch((e: unknown) => {
    // Never sent without it: then nobody would hear that something is missing. The recording stays here, and the officer is told.
    throw t.capture && e instanceof ApiError && e.status === 400 && e.code === 'invalid_request' ? new ApiError(400, 'capture_refused', e.message, e.requestId) : e;
  });
  if ('item_id' in s) return s;
  t.uploadId = s.id;
  if (t.up.recordingId) await note(t, { upload_id: s.id });
  // Without this note it cannot carry on after a reload. That is no reason not to send it now.
  else if (canKeep()) await savePending({ id: s.id, owner: t.owner, started_at: new Date().toISOString(), name: t.up.name, size, sha256: t.hash!, destination: d }).catch(() => {});
  return s;
}
/**
 * Remembers how far it got. A device that is full refuses even that, and sending is what makes room again: so it goes on without, and would
 * begin anew only after a reload.
 */
async function note(t: Task, s: Parameters<typeof setSending>[2]) { if (t.up.recordingId) await setSending(t.owner, t.up.recordingId, s).catch(() => {}); }
/** The list takes it off later as well, once the server says that it has all of it. */
async function unlist(t: Task) { if (t.uploadId && canKeep()) await removePending(t.owner, t.uploadId).catch(() => {}); }
async function forget(t: Task) {
  if (!t.up.recordingId) await unlist(t);
  await note(t, { upload_id: null, item_id: null });
  t.uploadId = null; t.itemId = null; t.key = newId();
}
/** After this long the person decides. What the server holds stays, and "Send again" asks about it again. */
const PATIENCE_MS = 15 * 60_000;
/** The server joins and hashes the parts after they arrive. Only its own hash proves that it holds the same bytes. */
async function confirmed(id: string, hash: string, signal: AbortSignal): Promise<Item> {
  const until = Date.now() + PATIENCE_MS;
  for (let wait = 700; ; wait = Math.min(5000, wait * 1.4)) {
    const item = await get<Item>('/items/' + id, signal, true).catch((e: unknown) => { throw e instanceof ApiError && e.status === 404 ? new ApiError(404, 'item_gone', '') : e; });
    const checking = item.status === 'uploaded' && (item.stage === 'checking' || !item.sha256);
    if (item.status === 'failed' && item.error?.code === 'hash_mismatch') throw new ApiError(409, 'hash_mismatch', '');
    if (!checking && item.sha256 === hash) return item;
    if (!checking && item.sha256) throw new ApiError(409, 'hash_mismatch', '');
    if (Date.now() > until) throw new ApiError(400, 'check_slow', '');
    await new Promise<void>((r, no) => { const stop = () => { clearTimeout(w); no(new DOMException('Stopped', 'AbortError')); }, w = setTimeout(() => { signal.removeEventListener('abort', stop); r(); }, wait); signal.addEventListener('abort', stop, { once: true }); });
  }
}
window.addEventListener('online', () => void pump());
/** Carries on after the person has signed in again. */
export const resumeUploads = () => void pump();

function add(t: Pick<Task, 'owner' | 'load' | 'dest' | 'source'> & Partial<Pick<Task, 'hash' | 'uploadId' | 'itemId' | 'mustMatch'>>, name: string, recordingId: string | null): string {
  const id = newId();
  tasks.set(id, { hash: null, uploadId: null, itemId: null, mustMatch: null, capture: null, key: newId(), ...t, up: { id, name, phase: 'reading', progress: 0, item: null, error: null, recordingId }, stop: new AbortController() });
  publish();
  void pump();
  return id;
}
export const uploadFile = (owner: string, file: File, dest: Destination) => add({ owner, load: () => Promise.resolve(fromFile(file)), dest, source: 'upload' }, file.name, null);
/** Carries on with a file whose sending was cut short. A different file is refused before anything is sent. */
export function resumeFile(owner: string, p: Pending, file: File): string | null {
  if (p.owner !== owner) return null;
  return add({ owner: p.owner, load: () => Promise.resolve(fromFile(file)), dest: p.destination, source: 'upload', uploadId: p.id, mustMatch: p.sha256 }, p.name, null);
}
/** Takes files off the list that did arrive although the answer was lost. */
export async function tidyPending(owner: string, list: readonly Pending[]): Promise<Pending[]> {
  const left: Pending[] = [];
  for (const p of list) {
    const busy = [...tasks.values()].some((t) => t.uploadId === p.id);
    const state = busy ? null : await get<UploadState | UploadDone>('/uploads/' + p.id, undefined, true).catch(() => null);
    if (state && 'item_id' in state) await removePending(owner, p.id); else left.push(p);
  }
  return left;
}
export async function dropPending(owner: string, p: Pending) { try { await del('/uploads/' + p.id); } catch { /* it expires by itself after two days */ } await removePending(owner, p.id); }

export function recordingName(r: Pick<Recording, 'mime' | 'created_at'>): string {
  const ext = r.mime.includes('mp4') ? 'm4a' : r.mime.includes('ogg') ? 'ogg' : 'webm';
  return 'recording-' + r.created_at.slice(0, 19).replace(/[-:]/g, '').replace('T', '-') + '.' + ext;
}
const active = (recordingId: string) => [...tasks.values()].find((t) => t.up.recordingId === recordingId && t.up.phase !== 'failed');
/** Null when it is not a recording of this person. */
export function uploadRecording(owner: string, r: Recording, dest: Destination): string | null {
  if (r.owner !== owner) return null;
  const busy = active(r.id);
  if (busy) return busy.up.id;
  for (const t of [...tasks.values()]) if (t.up.recordingId === r.id) tasks.delete(t.up.id);
  return add({ owner, load: () => openRecording(owner, r.id), dest, source: 'recording', hash: r.sha256, uploadId: r.upload_id, itemId: r.item_id }, recordingName(r), r.id);
}
/** After a reload: recordings that were already being sent carry on by themselves. */
export function resumeRecordings(owner: string, list: readonly Recording[]) {
  for (const r of list) if (r.state === 'ready' && r.destination && (r.upload_id || r.item_id) && !active(r.id)) uploadRecording(owner, r, r.destination);
}
export function retryUpload(id: string) { const t = tasks.get(id); if (t) { set(t, { phase: 'reading', error: null }); void pump(); } }
export function dropUpload(id: string) {
  const t = tasks.get(id);
  if (!t) return;
  t.stop.abort();
  tasks.delete(id);
  if (t.uploadId && !t.itemId) { void del('/uploads/' + t.uploadId).catch(() => {}); void forget(t).catch(() => {}); }
  publish();
}
/** For the next person on this device: nothing of what the last one was sending is left to see. */
export function clearUploads() { clearTimeout(retry); for (const t of tasks.values()) t.stop.abort(); tasks.clear(); publish(); }
onLeave(clearUploads);
export const useUploads = () => useSyncExternalStore((f) => { subs.add(f); return () => { subs.delete(f); }; }, () => list);
