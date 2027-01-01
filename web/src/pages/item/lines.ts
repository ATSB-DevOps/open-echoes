// Corrections of a translation while they are typed, and what becomes of them when the translation is made again.
import type { Item, RenditionKind, RenditionSummary, Segment } from '../../lib/types';

export const newest = (item: Item, kind: RenditionKind, language?: string): RenditionSummary | undefined =>
  item.renditions.filter((r) => r.kind === kind && r.status !== 'cancelled' && (!language || r.language === language)).sort((a, b) => b.created_at.localeCompare(a.created_at))[0];

/** All that were made and can be read, the newest first. */
export const results = (item: Item, kind: RenditionKind, language?: string): RenditionSummary[] =>
  item.renditions.filter((r) => r.kind === kind && r.status === 'done' && (!language || r.language === language)).sort((a, b) => b.created_at.localeCompare(a.created_at));

/** A correction being typed. It belongs to the page, because a line leaves the screen when it is scrolled away. */
export interface LineDraft { /** The text it began with. */ from: string; text: string; revision: number; theirs: string | null; /** The language of the translation it belongs to. */ lang: string; /** The passage beside it, as the person last looked at it. */ source: Segment }
export type LineDrafts = Readonly<Record<string, LineDraft>>;
export const lineKey = (rid: string, segment: string) => rid + ' ' + segment;
export const isTyped = (d: LineDraft) => d.text.trim() !== d.from.trim();
/** The box of a correction is open where the newest translation is ready and still has the passage. */
export const hasPlace = (item: Item, key: string, d: LineDraft, segments: ReadonlyMap<string, unknown>) => { const [rid, segment] = key.split(' '), n = newest(item, 'translation', d.lang); return n?.status === 'done' && n.id === rid && segments.has(segment!); };
/**
 * A newer translation takes the place of the one a correction was typed in. The words go to the same passage there, where the new line is
 * shown beside them, as after a change by somebody else. Null when there is nothing to move.
 */
export function moveOn(item: Item, lines: LineDrafts, segments: ReadonlyMap<string, unknown>): LineDrafts | null {
  let moved = false;
  const next: Record<string, LineDraft> = {};
  for (const [key, d] of Object.entries(lines)) {
    const n = newest(item, 'translation', d.lang), to = n?.status === 'done' ? lineKey(n.id, key.split(' ')[1]!) : key;
    if (to === key || !segments.has(key.split(' ')[1]!)) { next[key] ??= d; continue; }
    if (isTyped(d) && lines[to]) { next[key] = d; continue; }
    moved = true;
    // Older than any line there is, so that the line answers with what it says now.
    if (isTyped(d)) next[to] = { ...d, revision: -1, theirs: null };
  }
  return moved ? next : null;
}
