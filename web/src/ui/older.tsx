import { useEffect, type ReactNode } from 'react';
import { useT } from '../lib/i18n';
import { refresh } from '../lib/query';
import { exact, languageName } from '../lib/format';
import type { Outdated, RenditionSummary } from '../lib/types';
import { Button, Notice, SelectField } from './kit';

/** What a person changed in this page is on it already, but not that the files made before are older now. So it is asked where they are listed. */
export function useAgeNow(itemId: string) { useEffect(() => { refresh('/items/' + itemId); }, [itemId]); }
/** What is not the same any more as when the file was made. A name that this version does not know is "something else". */
export function useDiffers() {
  const t = useT();
  const names: Record<string, string> = {
    transcript: t('the text', 'teks'), speakers: t('who is speaking', 'siapa yang bercakap'), particulars: t('the title, the classification or another particular of the item', 'tajuk, pengelasan atau butiran lain bagi item'),
    notices: t('the warnings about the source', 'amaran tentang sumber'), certification: t('the certification', 'pengesahan'), translation: t('the translation', 'terjemahan'), corrections: t('corrected lines of the translation', 'baris terjemahan yang dibetulkan'),
    pictures: t('pictures and their reviews', 'gambar dan semakannya'),
    statement: t('the statement', 'pernyataan'), evidence: t('the record of AI calls and changes', 'rekod panggilan AI dan perubahan'), disposal: t('which files are removed', 'fail yang telah dibuang'), missing: t('a part of the text has no line in the translation', 'sebahagian teks tiada baris dalam terjemahan'),
  };
  return (list: readonly string[]) => [...new Set(list.map((x) => names[x] ?? t('something else', 'perkara lain')))].join(', ');
}
/** Beside every download that is made once and kept: whether it still says what Echoes holds. Nothing is made again by itself, so a new one is offered. */
export function Older({ mark, again, busy, small, children }: { mark: Partial<Outdated>; again?: (() => void) | undefined; busy?: boolean; /** In a list. */ small?: boolean; children?: ReactNode }) {
  const t = useT(), differs = useDiffers();
  if (mark.outdated === undefined || mark.outdated === false) return null;
  if (mark.outdated === null) return <p className="muted small-text" data-testid="age-unknown">{t('It was not recorded what this file was made from, so it is not known whether something has changed since.', 'Tidak direkodkan daripada apa fail ini dibuat, jadi tidak diketahui sama ada sesuatu telah berubah sejak itu.')}</p>;
  const what = mark.differs?.length ? t('Changed since: ', 'Berubah sejak itu: ') + differs(mark.differs) + '.' : '';
  if (small) return <p className="small-text older" data-testid="older"><span className="tag warn">{t('Older', 'Lebih lama')}</span> {what}</p>;
  return <div data-testid="older"><Notice tone="warn" live title={t('This file is older than what it was made from', 'Fail ini lebih lama daripada kandungan asalnya')} actions={again && <Button small busy={busy ?? false} onClick={again}>{t('Make a new one', 'Buat yang baharu')}</Button>}>{what} {children ?? t('The file itself has not changed. Use it only if you need it as it was then.', 'Fail itu sendiri tidak berubah. Gunakannya hanya jika anda memerlukan keadaannya pada masa itu.')}</Notice></div>;
}
/** What was made from an earlier pass of the transcript, or from one that is not known. It is shown, and no file is made of it. */
export function Earlier({ actions, children }: { actions?: ReactNode; children?: ReactNode }) {
  const t = useT();
  return <div data-testid="earlier"><Notice tone="warn" title={t('This belongs to an earlier transcript', 'Ini milik transkrip terdahulu')} actions={actions}>{t('It was made from an earlier reading of the file, or it is not known from which one. The text, the warnings and the certificate on this page are not about it. You can read it here, but no file is made of it.', 'Ia dibuat daripada bacaan fail yang terdahulu, atau tidak diketahui daripada bacaan yang mana. Teks, amaran dan pengesahan pada halaman ini bukan tentangnya. Anda boleh membacanya di sini, tetapi tiada fail dibuat daripadanya.')} {children}</Notice></div>;
}
/** Which of the results is shown. There is a choice only where an older one can be read. An empty value is the newest, whatever became of it. */
export function Versions({ list, newest, value, onChange, languages }: { list: readonly RenditionSummary[]; newest: RenditionSummary | undefined; value: string; onChange: (id: string) => void; /** They are in several languages. */ languages?: boolean }) {
  const t = useT(), older = list.filter((r) => r.id !== newest?.id), name = (r: RenditionSummary) => exact(r.created_at) + (languages ? ', ' + languageName(r.language) : '');
  if (!older.length || !newest) return null;
  return <div data-testid="versions"><SelectField className="inline" label={t('Made on', 'Dibuat pada')} value={older.some((r) => r.id === value) ? value : ''} onChange={(e) => onChange(e.target.value)}>
    <option value="">{t('Newest: ', 'Terbaharu: ') + (newest.status === 'done' ? name(newest) : newest.status === 'failed' ? t('it could not be made', 'tidak dapat dibuat') : t('being made', 'sedang dibuat'))}</option>
    {older.map((r) => <option key={r.id} value={r.id}>{name(r) + (r.earlier ? t(' (earlier transcript)', ' (transkrip terdahulu)') : '')}</option>)}
  </SelectField></div>;
}
/** Above a result that is not the newest one. */
export function NotNewest({ r, toNewest }: { r: RenditionSummary; toNewest: () => void }) {
  const t = useT(), go = <Button small onClick={toNewest}>{t('Show the newest', 'Tunjukkan yang terbaharu')}</Button>;
  if (r.earlier) return <Earlier actions={go}>{t('It is not the newest one.', 'Ia bukan yang terbaharu.')}</Earlier>;
  return <div data-testid="not-newest"><Notice tone="warn" title={t('This is not the newest one', 'Ini bukan yang terbaharu')} actions={go}>{t('You can read it here as it was. It cannot be corrected, and no file is offered for it here.', 'Anda boleh membacanya di sini seperti keadaannya dahulu. Ia tidak boleh dibetulkan, dan tiada fail ditawarkan untuknya di sini.')}</Notice></div>;
}
