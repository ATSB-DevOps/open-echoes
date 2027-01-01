import type { ReactNode } from 'react';
import { bytes, num } from '../lib/format';
import { useT } from '../lib/i18n';
import { ACCEPT, fromInput, type LeftOut, type Picked } from '../lib/picked';
import { Icon } from './icons';

const FOLDERS = typeof HTMLInputElement !== 'undefined' && 'webkitdirectory' in HTMLInputElement.prototype;
/** Two buttons to choose files or a whole folder. A browser that cannot open folders shows only the first. */
export function PickButtons({ label, onPick, small }: { label?: string; onPick: (p: Picked[]) => void; small?: boolean }) {
  const t = useT(), cls = 'btn file-btn' + (small ? ' small' : '');
  const input = (folder: boolean) => <input type="file" className="sr" multiple {...(folder ? {} : { accept: ACCEPT })} ref={folder ? (e) => { e?.setAttribute('webkitdirectory', ''); } : undefined}
    onChange={(e) => { const p = fromInput(e.target.files); e.target.value = ''; if (p.length) onPick(p); }} />;
  return (
    <div className="actions">
      <label className={cls}><Icon name="upload" /><span>{label ?? t('Choose files', 'Pilih fail')}</span>{input(false)}</label>
      {FOLDERS && <label className={cls}><Icon name="folder" /><span>{t('Choose a folder', 'Pilih folder')}</span>{input(true)}</label>}
    </div>
  );
}
const FIRST = 5;
export function PickedList({ picked, left }: { picked: readonly Picked[]; left: readonly LeftOut[] }) {
  const t = useT(), rest = picked.length - FIRST, more = rest > 1;
  const row = (p: Picked, i: number): ReactNode => <li key={i}><strong>{p.path}</strong> <span className="muted">{bytes(p.file.size)}</span></li>;
  return (
    <div className="picked" aria-live="polite">
      {picked.length > 1 && <p><strong>{t(num(picked.length) + ' files', num(picked.length) + ' fail')}</strong>, {bytes(picked.reduce((n, p) => n + p.file.size, 0))}</p>}
      <ul>{(more ? picked.slice(0, FIRST) : picked).map(row)}</ul>
      {more && <p className="muted">{t('and ' + num(rest) + ' more', 'dan ' + num(rest) + ' lagi')}</p>}
      {left.length > 0 && <details className="again" data-testid="left-out"><summary>{left.length === 1 ? t('1 file is left out', '1 fail ditinggalkan') : t(num(left.length) + ' files are left out', num(left.length) + ' fail ditinggalkan')}</summary>
        <ul>{left.slice(0, 100).map((x, i) => <li key={i}>{x.path}: {x.why === 'empty' ? t('it is empty', 'ia kosong') : t('Echoes cannot read this type of file', 'Echoes tidak dapat membaca fail jenis ini')}</li>)}{left.length > 100 && <li>{t('and ' + num(left.length - 100) + ' more', 'dan ' + num(left.length - 100) + ' lagi')}</li>}</ul></details>}
    </div>
  );
}
