import { useCallback, useEffect, useMemo, useRef, type KeyboardEvent, type RefObject } from 'react';
import { isOutdated, patch } from '../../lib/api';
import { useT, type T } from '../../lib/i18n';
import type { Player } from '../../lib/player';
import { invalidate, setCached, useAction } from '../../lib/query';
import { joined, sideBySide, withOther, type Part, type Reading } from '../../lib/readings';
import type { Place } from '../../lib/timing';
import type { Item, OtherReading, Segment } from '../../lib/types';
import { Button, ErrorNote } from '../../ui/kit';
import { readingsOf, tokensOf } from './model';
import type { Own } from './transcript';
import { Signs } from '../../ui/signs';

/** Where the other reading comes from, as the label in front of it. */
export function sourceLabel(t: T, source: string | null): string {
  switch (source) {
    case 'second_model': return t('The second model heard', 'Model kedua mendengar');
    case 'text_layer': return t('The text stored by the copier or scanner says', 'Teks yang disimpan oleh mesin salin atau pengimbas');
    case 'tracked_change': return t('Before it was changed or struck out it said', 'Sebelum diubah atau dipotong');
    case 'stored_value': return t('The value stored in the cell is', 'Nilai yang tersimpan dalam sel');
    default: return t('Another source says', 'Sumber lain');
  }
}
const nothingHere = (t: T, source: string | null) => (source === 'second_model' ? t('nothing at this place', 'tiada apa-apa di sini') : t('nothing here', 'tiada apa-apa di sini'));

/** The passage has words that one source alone knows of. */
export const onlyHere = (t: T, source: string | null) => (source === 'text_layer' ? t('Only the text stored by the copier or scanner has this', 'Hanya teks yang disimpan oleh mesin salin atau pengimbas ada ini') : t('Only the second model heard this', 'Hanya model kedua mendengar ini'));

export type Decision = 'keep' | 'use' | 'hear';
/** What the page needs to settle one place after another. */
export interface Checking {
  choose: (segment: number, r: Reading) => void; close: () => void; settle: (seg: Segment, r: Reading, use: boolean) => Promise<void>; hear: ((seg: Segment, r: Reading) => void) | null;
  /** The keys Y, U and R go to the place that is open. */
  decide: RefObject<((d: Decision) => void) | null>;
  /** The place that has had the focus already: scrolling back to it must not take the focus again. */
  shown: RefObject<Place | null>; keys: boolean;
}

export function useChecking(item: Item, segments: readonly Segment[], player: Player | null, own: Own, keys: boolean, setMark: (p: Place | null) => void, next: (list: readonly Segment[], from: Place) => void): Checking {
  const decide = useRef<((d: Decision) => void) | null>(null), shown = useRef<Place | null>(null), list = useRef(segments), on = useRef(next);
  useEffect(() => { list.current = segments; on.current = next; }, [segments, next]);
  const hear = useCallback((seg: Segment, r: Reading) => {
    const from = r.s ?? seg.start_ms, to = r.e ?? seg.end_ms;
    // Never before the passage itself, so that the lit passage and the one being checked are the same.
    if (player && from !== null) player.playRange(Math.max(seg.start_ms ?? 0, from - 1200), (to ?? from) + 900);
  }, [player]);
  const settle = useCallback(async (seg: Segment, r: Reading, use: boolean) => {
    const path = '/items/' + item.id + '/segments', alone = readingsOf(seg).filter((x) => x.disputed).length < 2;
    try {
      const saved = await patch<Segment>('/segments/' + seg.id, { ...(use ? { text: withOther(seg.text, tokensOf(seg), r) } : alone ? { accept_words: true } : { accept_at: r.at }), expected_revision: seg.revision });
      own([saved.id], [saved]);
      const now = list.current.map((s) => (s.id === saved.id ? saved : s));
      setCached<{ items: Segment[] }>(path, (d) => ({ ...d, items: d.items.map((s) => (s.id === saved.id ? saved : s)) }));
      invalidate('/items/' + item.id, '/segments/' + seg.id);
      on.current(now, { segment: now.findIndex((s) => s.id === saved.id), token: r.from - 1 });
    } catch (e) { if (isOutdated(e)) invalidate(path); throw e; }
  }, [item.id, own]);
  return useMemo(() => ({
    choose: (segment, r) => { setMark({ segment, token: r.from }); if (player) hear(list.current[segment]!, r); }, close: () => setMark(null), settle, hear: player ? hear : null, decide, shown, keys,
  }), [setMark, player, hear, settle, keys]);
}

const Parts = ({ parts }: { parts: readonly Part[] }) => parts.map((p, i) => (p.differs && p.text.trim() ? <b key={i}><Signs text={p.text} /></b> : <span key={i}><Signs text={p.text} /></span>));

/** One place in dispute: what the text says, what the other source says, and which of the two it shall be. */
export function ReadingPanel({ seg, r, place, canEdit, check }: { seg: Segment; r: Reading; place: Place; canEdit: boolean; check: Checking }) {
  const t = useT();
  const box = useRef<HTMLDivElement>(null);
  const keep = useAction(() => check.settle(seg, r, false)), use = useAction(() => check.settle(seg, r, true));
  const both = sideBySide(r.text, r.alt ?? ''), busy = keep.busy || use.busy, timed = check.hear && (r.s ?? seg.start_ms) !== null;
  const mayKeep = canEdit && r.disputed, mayUse = canEdit && r.alt !== null && !r.cut;
  useEffect(() => { if (check.shown.current !== place) { check.shown.current = place; box.current?.focus({ preventScroll: true }); } }, [place, check.shown]);
  useEffect(() => {
    const at = check.decide;
    at.current = (d) => { if (d === 'hear') { if (timed) check.hear!(seg, r); } else if (!busy && (d === 'keep' ? mayKeep : mayUse)) void (d === 'keep' ? keep : use).run(); };
    return () => { at.current = null; };
  });
  const key = (k: string) => check.keys && <kbd aria-hidden="true">{k}</kbd>;
  const escape = (e: KeyboardEvent) => { if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); check.close(); } };
  return (
    <div className="reading" role="group" tabIndex={-1} ref={box} data-testid="reading" onKeyDown={escape} aria-label={r.disputed ? t('Word to check', 'Perkataan untuk disemak') : t('Another reading', 'Bacaan lain')}>
      <div className="reading-head"><p className="reading-title">{!r.disputed ? t('Something else was found here as well', 'Ada bacaan lain di sini') : r.kind === 'only' ? t('Do these words belong here?', 'Adakah perkataan ini patut ada di sini?') : r.kind === 'deleted' ? t('Something was deleted here. Shall it stay out?', 'Ada teks yang dipadam di sini. Biarkan ia dipadam?') : t('Which is right?', 'Yang mana betul?')}</p><Button small kind="quiet" icon="close" aria-label={t('Close', 'Tutup')} onClick={check.close} /></div>
      <dl>
        {r.kind === 'words' && <div><dt>{t('The text says', 'Teks ini')}</dt><dd lang={seg.language ?? undefined}>{r.alt ? <Parts parts={both.text} /> : r.text}</dd></div>}
        {r.kind === 'only' ? <div><dt>{onlyHere(t, r.source)}</dt><dd lang={seg.language ?? undefined}>{r.text}</dd></div> : r.kind === 'deleted' ? <div className="other"><dt>{sourceLabel(t, r.source)}</dt><dd lang={seg.language ?? undefined}>{r.alt}</dd></div> : <div className="other"><dt>{r.alt === null ? t('Another reading was noted, but it is no longer kept with this word.', 'Ada bacaan lain, tetapi ia tidak lagi disimpan bersama perkataan ini.') : sourceLabel(t, r.source)}</dt>{r.alt !== null && <dd lang={r.alt ? seg.language ?? undefined : undefined}>{r.alt ? <Parts parts={both.other} /> : <em>{nothingHere(t, r.source)}</em>}</dd>}</div>}
      </dl>
      {r.cut && <p className="muted small-text">{t('This is only the beginning; it was too long to show here. All of it is in a passage of its own, close to this one.', 'Ini hanya permulaannya; ia terlalu panjang untuk dipaparkan di sini. Teks penuhnya ada dalam petikan tersendiri, berhampiran petikan ini.')}</p>}
      <div className="reading-actions">
        {timed && <Button icon="play" onClick={() => check.hear!(seg, r)} aria-keyshortcuts="Alt+R">{t('Hear it again', 'Dengar semula')}{key('R')}</Button>}
        {mayKeep && <Button icon="check" busy={keep.busy} disabled={busy} onClick={() => void keep.run()} aria-keyshortcuts="Alt+Y">{r.kind === 'deleted' ? t('Leave it out', 'Biarkan dipadam') : t('Keep', 'Kekalkan')}{key('Y')}</Button>}
        {mayUse && <Button icon="undo" busy={use.busy} disabled={busy} onClick={() => void use.run()} aria-keyshortcuts="Alt+U">{r.kind === 'deleted' ? t('Put it back', 'Masukkan semula') : r.alt ? t('Use this instead', 'Guna bacaan lain') : t('Take these words out', 'Keluarkan perkataan ini')}{key('U')}</Button>}
      </div>
      <ErrorNote error={keep.error ?? use.error} />
    </div>
  );
}

/** In the history of a passage: what else was read there when that version was made. */
export function OtherReadings({ list }: { list: readonly OtherReading[] }) {
  const t = useT();
  if (!list.length) return null;
  return (
    <div className="noted"><p className="muted small-text">{t('Other readings noted then', 'Bacaan lain yang dicatat ketika itu')}</p>
      <ul>{joined(list).map((r) => <li key={r.at}>{t('The text says', 'Teks ini')} <q>{r.text}</q>{r.alt === null ? t(', in dispute.', ', dipertikaikan.') : <>. {sourceLabel(t, r.alt_from)} {r.alt ? <q>{r.alt}</q> : nothingHere(t, r.alt_from)}.</>}</li>)}</ul></div>
  );
}
