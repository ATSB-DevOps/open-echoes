import { useState } from 'react';
import { post } from '../../lib/api';
import { atLeast } from '../../lib/access';
import { dateTime } from '../../lib/format';
import { useT } from '../../lib/i18n';
import { invalidate } from '../../lib/query';
import { Link } from '../../lib/router';
import { clock } from '../../lib/timing';
import type { Item, SourceWarning } from '../../lib/types';
import { isOpen, spots, tell, type Spot } from '../../lib/warnings';
import { canPlay } from './model';
import { Icon } from '../../ui/icons';
import { Button, Confirm, Notice, Section, toast } from '../../ui/kit';

const FEW = 6;
function Spots({ w, item, plays, open }: { w: SourceWarning; item: Item; plays: boolean; open: (s: Spot) => (() => void) | null }) {
  const t = useT();
  const [all, setAll] = useState(false);
  const list = spots(w, item.capture).map((s) => ({ s, go: open(s) })).filter((x) => x.go);
  if (!list.length) return null;
  return (
    <p className="spots">{(all ? list : list.slice(0, FEW)).map(({ s, go }, i) => ('ms' in s
      ? <button type="button" key={i} className="source" onClick={go!} aria-label={(plays ? t('Listen from ', 'Dengar dari ') : t('Go to ', 'Pergi ke ')) + clock(s.ms)}>{plays && <Icon name="play" size={14} />}{clock(s.ms)}</button>
      : <button type="button" key={i} className="source" onClick={go!}>{'page' in s ? t('Page ', 'Halaman ') + s.page : 'slide' in s ? t('Slide ', 'Slaid ') + s.slide : t('Passage ', 'Petikan ') + s.line}</button>))}
      {!all && list.length > FEW && <Button small kind="quiet" onClick={() => setAll(true)}>{t('Show all ' + list.length, 'Papar semua ' + list.length)}</Button>}
    </p>
  );
}
/** Open serious warnings, one notice each, before anything else on the page. They stay until someone says what they did about them. */
export function OpenWarnings({ item, list, open }: { item: Item; list: readonly SourceWarning[]; open: (s: Spot) => (() => void) | null }) {
  const t = useT();
  const [asking, setAsking] = useState<SourceWarning | null>(null);
  const may = atLeast(item.my_role, 'operator');
  const live = list.filter(isOpen);
  // Somebody else may acknowledge it while this person writes: what they wrote stays, and they see it.
  const asked = asking && (list.find((w) => w.id === asking.id) ?? asking);
  if (!live.length && !asked) return null;
  return (
    <div className="stack" role="group" aria-label={t('Warnings about this source', 'Amaran tentang sumber ini')} data-testid="warnings">
      {live.map((w) => { const x = tell(w); return (
        <Notice key={w.id} tone="danger" title={x.what} actions={may && <Button small onClick={() => setAsking(w)}>{t('Acknowledge', 'Ambil maklum')}</Button>}><p>{x.todo}</p><Spots w={w} item={item} plays={canPlay(item)} open={open} /></Notice>
      ); })}
      {asked && <Confirm title={t('Acknowledge this warning', 'Ambil maklum tentang amaran ini')} action={t('Acknowledge', 'Ambil maklum')} to={JSON.stringify([asked.code, asked.params, asked.acknowledged_at])} onClose={() => setAsking(null)}
        reason={{ label: t('What did you check or do?', 'Apa yang anda semak atau lakukan?'), hint: t('Kept with the item and in the evidence pack, with your name and the time.', 'Disimpan bersama item dan dalam pakej bukti, dengan nama anda dan masanya.'), min: 3 }}
        onDone={async (note) => { try { await post('/items/' + item.id + '/warnings/' + asked.id + '/acknowledge', { note }); } finally { invalidate('/items'); } toast(t('Warning acknowledged', 'Amaran telah diambil maklum')); }}><p>{tell(asked).what}</p>{asked.acknowledged_at && <p>{t('Acknowledged by ', 'Diambil maklum oleh ') + (asked.acknowledged_by?.name ?? '')}{asked.note && <>: <bdi className="note-text">{asked.note}</bdi></>}</p>}</Confirm>}
    </div>
  );
}
const TOP = 2, LONG = 200;
/** Serious warnings that somebody has answered for. They stay in sight, quietly, with what was noted. */
export function Noted({ item, list }: { item: Item; list: readonly SourceWarning[] }) {
  const t = useT();
  const done = list.filter((w) => w.serious && w.acknowledged_at);
  if (!done.length) return null;
  const all = '/items/' + item.id + '?tab=details';
  return (
    <div className="noted" role="note" data-testid="noted">
      {done.slice(0, TOP).map((w) => <p key={w.id}><Icon name="check" size={16} /><span>{tell(w).what} <span className="noted-by">{t('Noted by ', 'Dicatat oleh ')}{w.acknowledged_by?.name}{w.note && <>: <bdi className="note-text">{w.note.length > LONG ? w.note.slice(0, LONG).trimEnd() : w.note}</bdi>{w.note.length > LONG && '...'}</>}</span></span></p>)}
      <p><Link className="source" href={all}>{done.length > TOP ? t('And ' + (done.length - TOP) + ' more, in the details', 'Dan ' + (done.length - TOP) + ' lagi, dalam butiran') : t('See the details', 'Lihat butiran')}</Link></p>
    </div>
  );
}
/** What was noticed about the source and is settled, or never needed anyone to act. */
export function SettledWarnings({ list }: { list: readonly SourceWarning[] }) {
  const t = useT();
  const rest = list.filter((w) => !isOpen(w));
  if (!rest.length) return null;
  return (
    <Section title={t('Notes about the source', 'Catatan tentang sumber')}>
      <ul className="ledger">{rest.map((w) => (
        <li key={w.id}><div className="ledger-main"><p>{tell(w).what}</p>
          {w.acknowledged_at && <p className="muted small-text">{t('Acknowledged by ', 'Diambil maklum oleh ') + (w.acknowledged_by?.name ?? '') + ', ' + dateTime(w.acknowledged_at)}{w.note && <>: <bdi className="note-text">{w.note}</bdi></>}</p>}</div></li>
      ))}</ul>
    </Section>
  );
}
