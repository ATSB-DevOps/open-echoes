import { useEffect } from 'react';
import { BASE, justWrote } from './api';
import { byItself, eachCached, invalidate, refresh } from './query';
import { listen } from './stream';
import type { Item, ItemSummary, Job, LiveEvent, Page, Statement } from './types';

const FINISHED = new Set(['done', 'failed', 'cancelled']);

let due = 0;
const batches = new Set<string>();
/** A batch changes with each of its files, so what is on the screen of it is read again every few seconds and not for each. */
function batchMoved(id: string) {
  batches.add(id);
  if (!due) due = window.setTimeout(() => { due = 0; const paths = [...batches].map((x) => '/batches/' + x); batches.clear(); byItself(() => invalidate(...paths, '/batches?')); }, 3000);
}
export function applyEvent(e: LiveEvent, me?: string) {
  if (e.type === 'job') {
    const j = e.job;
    eachCached<Job>('/jobs/' + j.id, () => j);
    if (j.item_id) {
      const path = '/items/' + j.item_id;
      eachCached<Item>(path, (it, p) => (p !== path ? it : it.jobs.some((x) => x.id === j.id) ? { ...it, jobs: it.jobs.map((x) => (x.id === j.id ? j : x)) } : { ...it, jobs: [j, ...it.jobs], ...(it.jobs_total === undefined ? {} : { jobs_total: it.jobs_total + 1 }) }));
      if (FINISHED.has(j.status)) invalidate(path, '/renditions/');
    }
    if (FINISHED.has(j.status) && j.kind === 'report') invalidate('/reports/runs');
  } else if (e.type === 'item') {
    if (e.batch_id) batchMoved(e.batch_id);
    const change = <I extends ItemSummary>(it: I): I => (it.id === e.item_id ? { ...it, status: e.status, stage: e.stage, progress: e.progress } : it);
    let moved = false;
    const open: string[] = [];
    eachCached<Page<ItemSummary>>('/items?', (page) => {
      if (page.items.some((i) => i.id === e.item_id && i.status !== e.status)) moved = true;
      return { ...page, items: page.items.map(change) };
    });
    const path = '/items/' + e.item_id;
    eachCached<Item>(path, (it, p) => { if (p !== path) return it; if (it.status !== e.status) moved = true; return change(it); });
    if (moved || e.status === 'uploaded') invalidate('/items?', path);
    // Nothing is being processed, so the event means that someone changed the text, the names or the settings.
    // What was changed in this page is on it already. The same person may have changed it in another tab.
    else if ((e.status === 'needs_review' || e.status === 'certified') && (!e.by || e.by !== me || !justWrote())) {
      refresh(path, path + '/segments', path + '/pictures');
      // Who is speaking decides which parts of a statement are still open.
      eachCached<Statement>('/statements/', (s, p) => { if (s.item_id === e.item_id && p === '/statements/' + s.id) open.push(p); return s; });
      refresh(...open);
    }
  } else if (e.type === 'statement') invalidate('/statements/' + e.statement_id, '/items/' + e.item_id);
  else if (e.type === 'alert') invalidate('/alerts');
}

/** Keeps the page current. The API does not repeat what was missed in a gap, so after one everything that events keep current is loaded again. */
export function useLiveEvents(on: boolean, me: string | undefined, refused: () => void) {
  useEffect(() => {
    if (!on) return;
    const again = () => byItself(() => invalidate('/items', '/batches', '/jobs', '/statements', '/renditions', '/reports/runs', '/alerts'));
    return listen(BASE + '/events', {
      back: again, refused,
      message: (m) => {
        if (m.event === 'reset') { again(); return; }
        try { const e = JSON.parse(m.data) as LiveEvent; byItself(() => applyEvent(e, me)); } catch { /* one unreadable event must not stop the rest */ }
      },
    });
  }, [on, me, refused]);
}
