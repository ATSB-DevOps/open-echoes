import { useState } from 'react';
import type { Change } from '../lib/compare';
import { diffWords } from '../lib/editing';
import { useT } from '../lib/i18n';
import { Button, Dialog, Notice } from './kit';
import { Signs } from './signs';

export function Diff({ before, after }: { before: string; after: string }) {
  const t = useT();
  return <p className="diff">{diffWords(before, after).map((p, i) => (p.op === 'same' ? <span key={i}><Signs text={p.text} /></span> : p.op === 'del' ? <del key={i}><span className="sr">{t('removed: ', 'dibuang: ')}</span><Signs text={p.text} /></del> : <ins key={i}><span className="sr">{t('added: ', 'ditambah: ')}</span><Signs text={p.text} /></ins>))}</p>;
}
/** Stands above the text until the change has been read. */
export function ChangedNotice({ by, onOpen }: { by: readonly string[]; onOpen: () => void }) {
  const t = useT();
  const who = by.length ? by.slice(0, 3).join(', ') : null;
  return (
    <div data-testid="changed"><Notice tone="warn" live title={who ? t(who + ' changed this while you had it open', who + ' mengubah ini semasa anda membukanya') : t('This was changed while you had it open', 'Ini diubah semasa anda membukanya')}
      actions={<Button small kind="primary" onClick={onOpen}>{t('See what changed', 'Lihat apa yang berubah')}</Button>}>{t('Read the change before you go on.', 'Baca perubahan ini sebelum meneruskan.')}</Notice></div>
  );
}
const FEW = 20;
/** What is different from what was read. With "go", each passage opens in the text. */
export function ChangeList({ list, go }: { list: readonly Change[]; go?: (segment: number) => void }) {
  const t = useT();
  const [all, setAll] = useState(false);
  if (!list.length) return <p>{t('It was saved again, but the words are the same.', 'Ia disimpan semula, tetapi perkataannya sama.')}</p>;
  const title = (c: Change) => c.kind === 'name' ? t('Speaker: ', 'Penutur: ') + (c.label ?? '')
    : (c.label ?? (c.segment !== undefined ? t('Passage ', 'Petikan ') + (c.segment + 1) : c.block !== undefined ? t('Part ', 'Bahagian ') + (c.block + 1) : t('A passage', 'Satu petikan')))
      + (c.kind === 'speaker' ? t(', who is speaking', ', siapa yang bercakap') : c.before === null ? t(', added', ', ditambah') : c.after === null ? t(', removed', ', dibuang') : '');
  return (
    <>
      <ul className="changes" aria-label={t('What changed', 'Apa yang berubah')}>{(all ? list : list.slice(0, FEW)).map((c) => (
        <li key={c.key}><div className="row"><strong>{title(c)}</strong>{go && c.segment !== undefined && <Button small onClick={() => go(c.segment!)}>{t('Go to it', 'Pergi ke situ')}</Button>}</div><Diff before={c.before ?? ''} after={c.after ?? ''} /></li>
      ))}</ul>
      {!all && list.length > FEW && <div><Button small onClick={() => setAll(true)}>{t('Show all ' + list.length, 'Papar semua ' + list.length)}</Button></div>}
    </>
  );
}
/** What someone else changed. Only saying "I have read the change" lets the reader go on; closing it does not. */
export function ChangedDialog({ title, lead, list, go, onRead, onClose }: { title: string; lead: string; list: readonly Change[]; go?: (segment: number) => void; onRead: () => void; onClose: () => void }) {
  const t = useT();
  return (
    <Dialog title={title} onClose={onClose} wide>
      <div className="stack"><p>{lead}</p><ChangeList list={list} {...(go ? { go: (i: number) => { onClose(); go(i); } } : {})} /></div>
      <div className="dialog-actions"><Button onClick={onClose}>{t('Later', 'Kemudian')}</Button><Button kind="primary" onClick={() => { onRead(); onClose(); }}>{t('I have read the change', 'Saya telah membaca perubahan ini')}</Button></div>
    </Dialog>
  );
}
