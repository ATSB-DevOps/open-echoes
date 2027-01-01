import { useId } from 'react';
import { atLeast, doubtful } from '../lib/access';
import { dateTime, languageName, speakerRoleName, statementStatusName } from '../lib/format';
import { useT } from '../lib/i18n';
import { useGet } from '../lib/query';
import { Link } from '../lib/router';
import { clock } from '../lib/timing';
import type { Item, OtherStatement, Segment, Statement } from '../lib/types';
import { speakerName } from '../pages/item/model';
import { Agree, Confirm, Notice, Section, useAgreed } from './kit';
import { useParts } from './speaker';

/** Roles that signed this version more than once, from before the server refused that. */
const twice = (s: Statement) => [...new Set(s.signatures.map((x) => x.signer_role))].filter((r) => s.signatures.filter((x) => x.signer_role === r).length > 1);
/** Signatures without a handover, in every version. What the list of the server leaves out is still told when a signature itself says so, or says nothing. */
function unhanded(s: Statement) {
  const listed = s.signed_without_handover ?? [], known = new Set(listed.map((x) => x.signature_id));
  const all = [...(s.sent_back ?? []).flatMap((b) => b.signatures.map((x) => ({ x, version: b.version }))), ...s.signatures.map((x) => ({ x, version: s.version }))];
  return [...listed, ...all.filter(({ x }) => doubtful(x) && !known.has(x.id)).map(({ x, version }) => ({ version, signature_id: x.id, signer_role: x.signer_role, signer_name: x.signer_name, handed_over: x.handed_over === false ? false as const : null }))]
    .map((w) => ({ ...w, by: all.find(({ x }) => x.id === w.signature_id)?.x.recorded_by?.name }));
}
function Others({ list, links }: { list: readonly OtherStatement[]; links: boolean }) {
  return <span className="others">{list.map((x, i) => { const name = x.template_name + ' (' + languageName(x.language) + ', ' + statementStatusName(x.status).toLocaleLowerCase() + ')'; return <span key={x.id}>{i > 0 && ', '}{links ? <Link href={'/statements/' + x.id}>{name}</Link> : name}</span>; })}</span>;
}
/** What nobody should overlook before signing or locking. None of it stops either. */
export const hasNews = (s: Statement) => !!s.interpreter_dropped?.length || !!s.sent_back?.length || !!s.other_unlocked?.length || !!unhanded(s).length || !!twice(s).length;
export function Before({ s, links = true }: { s: Statement; links?: boolean }) {
  const t = useT();
  const { interpreter_dropped: dropped = [], sent_back: back = [], other_unlocked: others = [] } = s;
  return (
    <ul className="before" data-testid="before">
      {unhanded(s).map((x) => <li key={x.signature_id}>{x.version !== s.version && t('Version ' + x.version + ', sent back. ', 'Versi ' + x.version + ', dikembalikan. ')}{speakerRoleName(x.signer_role)}, <bdi>{x.signer_name}</bdi>: {x.handed_over === false ? t('signed without the device being handed over, while ' + (x.by ?? 'an officer') + ' was signed in.', 'menandatangani tanpa peranti diserahkan, semasa ' + (x.by ?? 'seorang pegawai') + ' sedang log masuk.') : t('it is not known whether the device was handed over for the signature.', 'tidak diketahui sama ada peranti diserahkan untuk tandatangan itu.')}</li>)}
      {twice(s).map((r) => <li key={r}>{t('There is more than one signature for the same role: ', 'Terdapat lebih daripada satu tandatangan bagi peranan yang sama: ')}{speakerRoleName(r).toLocaleLowerCase()}.</li>)}
      {dropped.length > 0 && <li>{t((dropped.length === 1 ? 'Version ' : 'Versions ') + dropped.join(', ') + (dropped.length === 1 ? ' was' : ' were') + ' read back through an interpreter. This version was read back without one.', 'Versi ' + dropped.join(', ') + ' dibacakan melalui jurubahasa. Versi ini dibacakan tanpa jurubahasa.')}</li>}
      {back.length > 0 && <li>{t((back.length === 1 ? 'Version ' : 'Versions ') + back.map((x) => x.version).join(', ') + (back.length === 1 ? ' was' : ' were') + ' sent back. The reasons are below the statement.', 'Versi ' + back.map((x) => x.version).join(', ') + ' telah dikembalikan. Sebabnya ada di bawah pernyataan.')}</li>}
      {others.length > 0 && <li>{others.length === 1 ? t('Another statement from this item is not locked: ', 'Satu lagi pernyataan daripada item ini belum dikunci: ') : t(others.length + ' other statements from this item are not locked: ', others.length + ' lagi pernyataan daripada item ini belum dikunci: ')}<Others list={others} links={links} /></li>}
    </ul>
  );
}
/** What stood open when it was locked. It stays as it was, whatever became of the others. */
export function AtLock({ s }: { s: Statement }) {
  const t = useT(), others = s.other_unlocked_at_lock;
  if (others?.length) return <p data-testid="at-lock">{others.length === 1 ? t('When it was locked, another statement from this item was not: ', 'Semasa ia dikunci, satu lagi pernyataan daripada item ini belum dikunci: ') : t('When it was locked, ' + others.length + ' other statements from this item were not: ', 'Semasa ia dikunci, ' + others.length + ' lagi pernyataan daripada item ini belum dikunci: ')}<Others list={others} links />.</p>;
  return others === null ? <p className="muted small-text" data-testid="at-lock">{t('It was not recorded then whether other statements from this item were still open.', 'Pada masa itu tidak direkodkan sama ada pernyataan lain daripada item ini masih terbuka.')}</p> : null;
}
/** Whoever locks has seen them. When there is something to see, it takes a tick. */
export function LockDialog({ s, onDone, onClose }: { s: Statement; onDone: () => Promise<unknown>; onClose: () => void }) {
  const t = useT();
  const id = useId();
  const news = hasNews(s), what = JSON.stringify([s.version, s.status, s.signatures.map((x) => x.id), s.interpreter_dropped, s.sent_back?.length, s.other_unlocked, unhanded(s), twice(s)]);
  const seen = useAgreed(what);
  return (
    <Confirm title={t('Lock the statement', 'Kunci pernyataan')} action={t('Lock for good', 'Kunci selamanya')} ready={!news || seen.yes} {...(news ? {} : { to: what })} about={id} onClose={onClose} onDone={onDone}>
      <div className="stack" id={id}><p>{t('This cannot be undone. A later correction is made as a further statement.', 'Ini tidak boleh dibatalkan. Pembetulan kemudian dibuat sebagai pernyataan lanjut.')}</p>
        {news && <><Notice tone="warn" title={t('Know this before you lock it', 'Ketahui perkara ini sebelum mengunci')}><Before s={s} links={false} /></Notice><Agree name="lock" label={t('I have seen this', 'Saya telah melihat perkara ini')} agreed={seen} /></>}</div>
    </Confirm>
  );
}
/** What became of words whose speaker was not known: marks that went, and speakers that were named under the statement. */
export function MarkTrail({ s, item, byId }: { s: Statement; item: Item; byId: ReadonlyMap<string, Segment> }) {
  const t = useT(), parts = useParts();
  const { marks_removed: gone = [], speaker_named: named = [] } = s;
  if (!gone.length && !named.length) return null;
  const numbers = (ids: readonly string[]) => ids.map((id) => s.blocks.findIndex((b) => b.id === id) + 1).filter((n) => n > 0).sort((a, b) => a - b);
  const place = (id: string) => { const g = byId.get(id); return g ? <Link className="source" href={'/items/' + item.id + '?at=' + id}>{g.start_ms === null ? t('this passage', 'petikan ini') : clock(g.start_ms, (item.duration_ms ?? 0) >= 3_600_000)}</Link> : t('a passage that is no longer there', 'petikan yang tiada lagi'); };
  const list = [
    ...gone.map((x, i) => ({ key: 'm' + i, at: x.at, what: <>
      <p><strong>{x.how === 'block_removed' ? t('A part whose speaker was not known was taken out.', 'Bahagian yang penuturnya tidak diketahui telah dibuang.') : t('A part no longer points to words whose speaker was not known.', 'Satu bahagian tidak lagi merujuk kepada kata-kata yang penuturnya tidak diketahui.')}</strong>{x.confirmed && ' ' + t('Somebody had confirmed who said it.', 'Seseorang telah mengesahkan siapa yang menuturkannya.')}</p>
      <p>{x.segment_ids.length > 0 && <>{t('In the recording: ', 'Dalam rakaman: ')}{x.segment_ids.map((id, n) => <span key={id}>{n > 0 && ', '}{place(id)}</span>)}. </>}{!x.moved_to.length ? t('No other part has these words.', 'Tiada bahagian lain mengandungi kata-kata ini.') : numbers(x.moved_to).length ? t('The words are now in: ', 'Kata-kata ini kini berada dalam: ') + parts(numbers(x.moved_to)) + '.' : t('The part that had the words after that is gone too.', 'Bahagian yang mengandungi kata-kata itu selepasnya juga telah tiada.')}</p>
      <p className="muted small-text">{x.by.name}, {dateTime(x.at)}, {t('version ', 'versi ')}{x.version}</p></> })),
    ...named.map((x, i) => ({ key: 'n' + i, at: x.at, what: <>
      <p><strong>{t('The speaker was named: ', 'Penutur telah dinamakan: ')}{speakerName(item, x.speaker)}</strong></p>
      <p>{t('In the recording: ', 'Dalam rakaman: ')}{place(x.segment_id)}.{numbers(x.block_ids).length > 0 && ' ' + t('Used in: ', 'Digunakan dalam: ') + parts(numbers(x.block_ids)) + '.'}</p>
      <p className="muted small-text">{x.by.name}, {dateTime(x.at)}, {t('version ', 'versi ')}{x.version}</p></> })),
  ].sort((a, b) => a.at.localeCompare(b.at));
  return <Section title={t('Words whose speaker was not known', 'Kata-kata yang penuturnya tidak diketahui')} lead={t('What was done about them in this statement.', 'Apa yang dibuat mengenainya dalam pernyataan ini.')}><ol className="sent-back" data-testid="mark-trail">{list.map((x) => <li key={x.key}>{x.what}</li>)}</ol></Section>;
}

/** Beside the choice of a speaker: what it costs when a statement rests on the passage. */
export function NamingCosts({ item, seg }: { item: Item; seg: Segment }) {
  const open = item.statements.filter((s) => s.status !== 'locked');
  return item.allow_self_certify || !atLeast(item.my_role, 'operator') ? null : <>{open.map((s) => <OneCost key={s.id} id={s.id} name={s.template_name} seg={seg} />)}</>;
}
function OneCost({ id, name, seg }: { id: string; name: string; seg: Segment }) {
  const t = useT();
  const s = useGet<Statement>('/statements/' + id).data;
  if (!s || s.status === 'locked' || !s.blocks.some((b) => b.segment_ids.includes(seg.id)) || (seg.speaker && !s.speaker_named?.some((x) => x.segment_id === seg.id))) return null;
  return <p className="naming-costs small-text" data-testid="naming-costs">{t('The statement "' + name + '" rests on this passage. ', 'Pernyataan "' + name + '" bergantung pada petikan ini. ')}{s.worked_on_by_me ? t('You have worked on that statement, so somebody else has to lock it.', 'Anda telah mengerjakan pernyataan itu, jadi orang lain perlu menguncinya.') : t('If you name the speaker, you count as having worked on it and cannot lock it. Somebody else has to.', 'Jika anda menamakan penutur, anda dikira telah mengerjakannya dan tidak boleh menguncinya. Orang lain perlu melakukannya.')}</p>;
}
