import { useEffect, useRef, type ReactNode } from 'react';
import { dropAside, forgetAsideOf, useAsides } from '../lib/aside';
import { say, useT } from '../lib/i18n';
import { useLocation, useUnsaved } from '../lib/router';
import { Button, Copy, Notice, toast } from './kit';

export interface KeptWords { key: string; label: string; text: string; drop: () => void }
/** Words that were typed and have lost their place. They can be copied until somebody drops them or leaves the page. */
export function Kept({ title, children, list }: { title: string; children?: ReactNode; list: readonly KeptWords[] }) {
  const t = useT();
  const before = useRef(0);
  // Whoever was typing further down does not see the top of the page.
  useEffect(() => { if (list.length > before.current) toast(say('What you typed is kept at the top of this page', 'Apa yang anda taip disimpan di bahagian atas halaman ini')); before.current = list.length; }, [list.length]);
  if (!list.length) return null;
  return (
    <div className="kept-box" data-testid="kept"><Notice tone="warn" live title={title}>
      {children && <p>{children}</p>}
      <ul className="kept">{list.map((x) => (
        <li key={x.key}><p className="muted small-text">{x.label}</p><p className="kept-text">{x.text}</p>
          <div className="row"><Copy text={x.text} label={t('Copy my words', 'Salin teks saya')} /><Button small kind="quiet" onClick={x.drop}>{t('Drop them', 'Buang')}</Button></div></li>
      ))}</ul>
    </Notice></div>
  );
}
/** What was typed in a dialog or an answer that went away under the person's hands. */
export function Asides() {
  const t = useT();
  const { path } = useLocation();
  const list = useAsides().filter((x) => x.path === path);
  useUnsaved(list.length > 0);
  useEffect(() => forgetAsideOf(path), [path]);
  return <Kept title={t('This page changed while you were typing', 'Halaman ini berubah semasa anda menaip')} list={list.map((x) => ({ key: String(x.id), label: x.from + ': ' + x.label, text: x.text, drop: () => dropAside(x.id) }))}>{t('What you typed was not saved and not sent. It is kept here until you drop it or leave this page.', 'Apa yang anda taip tidak disimpan dan tidak dihantar. Ia disimpan di sini sehingga anda membuangnya atau meninggalkan halaman ini.')}</Kept>;
}
