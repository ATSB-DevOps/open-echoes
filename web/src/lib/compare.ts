import { blockText } from './editing';
import { say } from './i18n';
import type { Segment, Speaker, Statement, StatementStatus } from './types';

/** One difference between what a person read and what is there now. before is null for something added, after for something removed. */
export interface Change { key: string; kind: 'words' | 'speaker' | 'name'; segment?: number; block?: number; label?: string; before: string | null; after: string | null }

const called = (speakers: readonly Speaker[], label: string | null) => (label === null ? '-' : speakers.find((s) => s.label === label)?.name ?? label);
export interface TextSeen { segments: readonly Segment[]; speakers: readonly Speaker[] }

/** The list with these passages replaced by what they became: one after a correction, two after a split, one for two after a join. */
export function putBack(list: readonly Segment[], ids: readonly string[], by: readonly Segment[]): readonly Segment[] {
  const at = list.findIndex((s) => s.id === ids[0]);
  return at < 0 ? list : [...list.slice(0, at), ...by, ...list.slice(at + 1).filter((s) => !ids.includes(s.id))];
}

/** What changed in a transcript, in the order of the newer text; removed passages come last. */
export function compareText(old: TextSeen, now: TextSeen): Change[] {
  const out: Change[] = [];
  const was = new Map(old.segments.map((s) => [s.id, s]));
  for (const s of now.speakers) {
    const p = old.speakers.find((x) => x.label === s.label);
    if (p && ((p.name ?? '') !== (s.name ?? ''))) out.push({ key: 'n' + s.label, kind: 'name', label: s.label, before: p.name ?? s.label, after: s.name ?? s.label });
    if (p && (p.role ?? '') !== (s.role ?? '')) out.push({ key: 'r' + s.label, kind: 'name', label: s.label, before: p.role ?? '-', after: s.role ?? '-' });
  }
  now.segments.forEach((s, i) => {
    const p = was.get(s.id);
    was.delete(s.id);
    if (!p) { out.push({ key: s.id, kind: 'words', segment: i, before: null, after: s.text }); return; }
    if (p.text !== s.text) out.push({ key: s.id, kind: 'words', segment: i, before: p.text, after: s.text });
    if (p.speaker !== s.speaker) out.push({ key: s.id + 's', kind: 'speaker', segment: i, before: called(old.speakers, p.speaker), after: called(now.speakers, s.speaker) });
  });
  for (const p of was.values()) out.push({ key: p.id, kind: 'words', before: p.text, after: null });
  return out;
}

type Writing = Pick<Statement, 'header' | 'blocks'>;
/** True when both hold the same particulars, words and links, in the same order. */
export function sameWriting(a: Writing, b: Writing): boolean {
  const keys = new Set([...Object.keys(a.header), ...Object.keys(b.header)]);
  const flat = (x: Writing) => JSON.stringify(x.blocks.map((k) => [k.id, k.question ?? '', blockText(k), k.segment_ids]));
  return [...keys].every((k) => (a.header[k] ?? '') === (b.header[k] ?? '')) && flat(a) === flat(b);
}

/** What a newer version changed although every word is the same: which answers point to other passages, whose words were settled, and how far it is. */
export interface Quiet { links: number[]; /** Whose words these are was settled. */ settled: number[]; status: StatementStatus | null }
export function quietChange(old: Pick<Statement, 'blocks' | 'status'>, now: Pick<Statement, 'blocks' | 'status'>): Quiet | null {
  const links = now.blocks.flatMap((b, i) => { const p = old.blocks.find((x) => x.id === b.id); return p && p.segment_ids.join() !== b.segment_ids.join() ? [i + 1] : []; });
  const settled = now.blocks.flatMap((b, i) => (b.speaker_confirmed && old.blocks.some((x) => x.id === b.id && x.speaker_unknown) ? [i + 1] : []));
  return links.length || settled.length || old.status !== now.status ? { links, settled, status: old.status === now.status ? null : now.status } : null;
}

/** What changed in a statement: the particulars, then each question and answer. */
export function compareStatement(old: Pick<Statement, 'header' | 'blocks' | 'template'>, now: Pick<Statement, 'header' | 'blocks' | 'template'>): Change[] {
  const out: Change[] = [];
  for (const f of now.template.header_fields) {
    const a = old.header[f.key] ?? '', b = now.header[f.key] ?? '';
    if (a !== b) out.push({ key: 'h' + f.key, kind: 'words', label: f.label, before: a, after: b });
  }
  const was = new Map(old.blocks.map((b, i) => [b.id, { b, i }]));
  const place = (id: string) => old.blocks.findIndex((b) => b.id === id) + 1;
  const kept = old.blocks.filter((b) => now.blocks.some((x) => x.id === b.id)).map((b) => b.id), order = now.blocks.filter((b) => was.has(b.id)).map((b) => b.id);
  now.blocks.forEach((b, i) => {
    const p = was.get(b.id)?.b;
    was.delete(b.id);
    if (!p) { out.push({ key: b.id, kind: 'words', block: i, before: null, after: [b.question, blockText(b)].filter(Boolean).join(' ') }); return; }
    if ((p.question ?? '') !== (b.question ?? '')) out.push({ key: b.id + 'q', kind: 'words', block: i, before: p.question ?? '', after: b.question ?? '' });
    if (blockText(p) !== blockText(b)) out.push({ key: b.id, kind: 'words', block: i, before: blockText(p), after: blockText(b) });
  });
  for (const { b, i } of was.values()) out.push({ key: b.id, kind: 'words', block: i, before: [b.question, blockText(b)].filter(Boolean).join(' '), after: null });
  if (kept.join() !== order.join()) out.push({ key: 'order', kind: 'words', label: say('The order of the answers', 'Susunan jawapan'), before: kept.map(place).join(', '), after: order.map(place).join(', ') });
  return out;
}
