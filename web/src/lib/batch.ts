import { useEffect, useState, useSyncExternalStore } from 'react';
import { ApiError, get, isHandedOver, isPassing, isSignedOut, post, sendPart } from './api';
import { fromFile, hashFile } from './hash';
import { isAnother, isHere } from './owner';
import { MOST, wants, type Matched } from './picked';
import { invalidate } from './query';
import { onLeave } from './session';
import type { Batch, BatchFile, Page, UploadDone, UploadState } from './types';
import { partsLeft } from './uploads';

/** What this page is sending of one batch. The server knows what has arrived; here is only what this device still has to do. */
export interface BatchSend { id: string; name: string; phase: 'sending' | 'waiting' | 'elsewhere' | 'done' | 'failed'; total: number; done: number; /** From 0 to 1, by size. */ progress: number; error: unknown; /** They did not get through and are not tried again by themselves. */ bad: { name: string; error: unknown }[] }
type One = Matched['send'][number];
interface Task { up: BatchSend; owner: string; queue: One[]; bad: One[]; lanes: number; stop: AbortController; bytes: number; sent: number; going: Map<string, number>; retry: number; /** Lets another tab send it. */ free: (() => void) | null;
  /** Refused for space since the last round began, whether anything has arrived since then, and how many seconds to wait when nothing has. */ full: Set<string>; moved: boolean; pause: number;
  /** Worked out once for each file: one that is refused for space is offered again. */ sums: Map<string, string> }

/** So many files at the same time: small ones would otherwise wait for each other's answers. The server allows five for each person. */
const LANES = 3;
/** One tab sends a batch, and the others watch. The browser gives the hold away when a tab is closed or crashes. */
const lock = (id: string) => 'echoes-batch-' + id;
const tasks = new Map<string, Task>(), subs = new Set<() => void>();
let list: BatchSend[] = [];
export const isSendingBatch = () => list.some((b) => b.phase === 'sending' || b.phase === 'waiting');
const warn = (e: BeforeUnloadEvent) => e.preventDefault();
function publish() {
  list = [...tasks.values()].map((t) => t.up);
  if (isSendingBatch()) window.addEventListener('beforeunload', warn); else window.removeEventListener('beforeunload', warn);
  subs.forEach((f) => f());
}
function set(t: Task, change: Partial<BatchSend> = {}) {
  const now = t.sent + [...t.going.values()].reduce((a, b) => a + b, 0);
  t.up = { ...t.up, progress: t.bytes ? Math.min(1, now / t.bytes) : 0, ...change };
  if (tasks.get(t.up.id) === t) publish();
}
const fresh = (id: string) => invalidate('/batches/' + id, '/batches?', '/items?', '/workspaces');

async function sendOne(t: Task, { file, row }: One) {
  if (!isHere(t.owner)) throw new ApiError(403, 'other_account', '');
  const signal = t.stop.signal, src = fromFile(file), at = (n: number) => { t.going.set(row.id, n); set(t); };
  /** It was moved, changed or taken away since it was chosen: then the browser gives nothing of it. */
  const read = <T,>(p: Promise<T>) => p.catch((e: unknown) => { throw signal.aborted ? e : new ApiError(400, 'file_gone', ''); });
  const sha256 = t.sums.get(row.id) ?? await read(hashFile(src, undefined, signal));
  signal.throwIfAborted(); t.sums.set(row.id, sha256);
  const up = await post<UploadState | UploadDone>('/batches/' + t.up.id + '/files/' + row.id + '/upload', { sha256 });
  if ('item_id' in up) return;
  const parts = partsLeft(src.size, up.part_size, up.received);
  let sent = src.size - parts.reduce((n, p) => n + p.to - p.from, 0);
  at(sent);
  for (const p of parts) {
    const part = await read(src.read(p.from, p.to)), sum = await hashFile(part, undefined, signal);
    try {
      // Another device was quicker with the last part, or the file came some other way: it is there, and that is all that counts.
      if ((await sendPart('/uploads/' + up.id + '/parts/' + p.n, part, sum, (b) => at(sent + Math.min(b, p.to - p.from)), signal)).item_id) return;
    } catch (e) {
      if (e instanceof ApiError && e.code === 'upload_complete') return;
      // Another device sends this file with other words in it. Beginning again would throw that one out, and so on without end.
      throw e instanceof ApiError && e.status === 404 ? new ApiError(400, 'sent_elsewhere', '') : e;
    }
    sent += p.to - p.from; at(sent);
  }
  // All parts were there already, and only the answer to the last one was lost.
  if (!parts.length) await post('/uploads/' + up.id + '/complete');
}
/** The unfinished uploads of the department take up all their space. It ends when somebody finishes some, so it is tried again, but the reason stays on the page. */
export const isFull = (e: unknown) => e instanceof ApiError && e.code === 'too_many_uploads';
/** The whole batch cannot go on, so the next file need not be tried. */
const ends = (e: unknown) => e instanceof ApiError && (e.code === 'batch_stopped' || e.code === 'workspace_closed' || e.status === 403 || e.status === 404 || e.status === 507);
/** The next file. One that was refused for space comes again after all others had their turn, and only when something has arrived since: a file
    that was begun before has its space already, and with its end there is room for others. */
function next(t: Task) {
  if (t.moved && t.queue.length && t.queue.every((x) => t.full.has(x.row.id))) { t.full.clear(); t.moved = false; }
  const i = t.queue.findIndex((x) => !t.full.has(x.row.id));
  return i < 0 ? undefined : t.queue.splice(i, 1)[0];
}
async function lane(t: Task) {
  t.lanes++;
  try {
    for (;;) {
      const one = t.stop.signal.aborted || t.up.phase !== 'sending' ? undefined : next(t);
      if (!one) break;
      try {
        await sendOne(t, one);
        t.going.delete(one.row.id); t.sent += one.file.size;
        t.moved = true; t.pause = 0;
        set(t, { done: t.up.done + 1, error: null });
        fill(t);
      } catch (e) {
        t.going.delete(one.row.id);
        if (t.stop.signal.aborted) return;
        if (isAnother(t.owner)) { dropBatch(t.up.id); return; }
        if (isFull(e)) { t.queue.push(one); t.full.add(one.row.id); set(t, { error: e }); continue; }
        if (isSignedOut(e) || isHandedOver(e) || isPassing(e)) {
          t.queue.unshift(one);
          set(t, { phase: 'waiting', error: e });
          clearTimeout(t.retry);
          if (!isSignedOut(e) && !isHandedOver(e)) t.retry = window.setTimeout(() => go(t), Math.max(6, e instanceof ApiError ? e.retryAfter ?? 0 : 0) * 1000);
          return;
        }
        if (ends(e)) { t.queue.unshift(one); set(t, { phase: 'failed', error: e }); return; }
        t.bad.push(one); t.bytes -= one.file.size;
        set(t, { bad: [...t.up.bad, { name: one.file.name, error: e }] });
      }
    }
  } finally {
    t.lanes--;
    if (!t.lanes && !t.stop.signal.aborted) {
      if (t.up.phase === 'sending' && !t.queue.length) set(t, { phase: 'done', error: null });
      // Every file that is left was refused for space, and none has arrived: only now it waits, and longer each time.
      else if (t.up.phase === 'sending') { t.pause = Math.min(60, t.pause * 2 || 6); clearTimeout(t.retry); t.retry = window.setTimeout(() => go(t), t.pause * 1000); set(t, { phase: 'waiting' }); }
      if (t.up.phase === 'done' || t.up.phase === 'failed') { t.free?.(); t.free = null; }
      fresh(t.up.id);
    }
  }
}
function fill(t: Task) { while (t.lanes < Math.min(LANES, t.queue.length + t.lanes)) { const was = t.lanes; void lane(t); if (t.lanes === was) break; } }
function go(t: Task) {
  if (t.stop.signal.aborted || t.up.phase === 'done') return;
  clearTimeout(t.retry); t.full.clear(); t.moved = false;
  set(t, { phase: 'sending', error: isFull(t.up.error) ? t.up.error : null });
  fill(t);
}
/** Begins when no other tab sends this batch. After waiting for one, only what it has left is sent. */
function take(t: Task) {
  if (t.free || !navigator.locks) { go(t); return; }
  const signal = t.stop.signal, watch = window.setTimeout(() => set(t, { phase: 'elsewhere', error: null }), 400);
  navigator.locks.request(lock(t.up.id), { signal }, () => new Promise<void>((free) => {
    clearTimeout(watch); t.free = free; signal.addEventListener('abort', () => free(), { once: true });
    if (t.up.phase !== 'elsewhere') { go(t); return; }
    // Without an answer everything is offered again, and the server says what it has.
    void filesOf(t.up.id).catch(() => null).then((rows) => {
      if (signal.aborted) return;
      const left = rows && new Set(rows.filter(wants).map((r) => r.id));
      if (left) t.queue = t.queue.filter((x) => left.has(x.row.id));
      if (!t.queue.length) { dropBatch(t.up.id); fresh(t.up.id); return; }
      t.bytes = t.queue.reduce((n, x) => n + x.file.size, 0); t.sent = 0;
      set(t, { total: t.queue.length, done: 0 }); go(t);
    });
  })).catch(() => { clearTimeout(watch); /* no longer waiting */ });
}
/** Of these batches, those that another tab on this device is sending now. */
export function useSentElsewhere(ids: readonly string[]): ReadonlySet<string> {
  const [found, setFound] = useState<ReadonlySet<string>>(new Set()), key = ids.join();
  useEffect(() => {
    if (!key || !navigator.locks) return;
    let live = true;
    const look = () => void navigator.locks.query().then((l) => { const held = new Set(l.held?.map((x) => x.name)), now = key.split(',').filter((id) => !tasks.has(id) && held.has(lock(id))); if (live) setFound((old) => (old.size === now.length && now.every((id) => old.has(id)) ? old : new Set(now))); });
    look(); const i = setInterval(look, 2000);
    return () => { live = false; clearInterval(i); };
  }, [key]);
  return found;
}
export function sendBatch(owner: string, b: Pick<Batch, 'id' | 'name'>, send: Matched['send']) {
  dropBatch(b.id);
  if (!send.length) return;
  const t: Task = { up: { id: b.id, name: b.name, phase: 'sending', total: send.length, done: 0, progress: 0, error: null, bad: [] }, owner, queue: [...send], bad: [], lanes: 0, stop: new AbortController(), bytes: send.reduce((n, x) => n + x.file.size, 0), sent: 0, going: new Map(), retry: 0, free: null, full: new Set(), moved: false, pause: 0, sums: new Map() };
  tasks.set(b.id, t); publish();
  take(t);
}
/** Tries again what did not get through. */
export function retryBatch(id: string) {
  const t = tasks.get(id);
  if (!t) return;
  t.queue.push(...t.bad); t.bytes += t.bad.reduce((n, x) => n + x.file.size, 0); t.bad = [];
  set(t, { phase: 'waiting', bad: [] }); take(t);
}
/** This device sends no more of it. What has arrived stays, and the rest can be chosen again. */
export function dropBatch(id: string) { const t = tasks.get(id); if (!t) return; clearTimeout(t.retry); t.stop.abort(); tasks.delete(id); publish(); }
export const resumeBatches = () => { for (const t of tasks.values()) if (t.up.phase === 'waiting' && (t.free || !navigator.locks)) go(t); };
window.addEventListener('online', resumeBatches);
onLeave(() => { for (const id of [...tasks.keys()]) dropBatch(id); });
export const useBatches = () => useSyncExternalStore((f) => { subs.add(f); return () => { subs.delete(f); }; }, () => list);
/** What only I can send still, of every batch that I made. Stopped ones are among them. */
export const UNSENT = '/batches?unsent=true&limit=100';
export const toSend = (b: Batch) => (b.can_send ? b.counts.missing + b.send_again : 0);
export async function unsentBatches() {
  const out: Batch[] = [];
  for (let next: string | null = ''; next !== null;) { const page: Page<Batch> = await get<Page<Batch>>(UNSENT + (next && '&cursor=' + encodeURIComponent(next))); out.push(...page.items); next = page.next; }
  return out.filter((b) => !b.stopped_at && toSend(b) > 0);
}
/** Every file of a batch; there are never more than fit into one answer. */
export const filesOf = async (id: string) => (await get<Page<BatchFile>>('/batches/' + id + '/files?limit=' + MOST)).items;
