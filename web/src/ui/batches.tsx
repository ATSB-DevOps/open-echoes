import { useState } from 'react';
import { dropBatch, isFull, retryBatch, toSend, UNSENT, useBatches, useSentElsewhere } from '../lib/batch';
import { classificationName, dateTime, errorText, num } from '../lib/format';
import { useT } from '../lib/i18n';
import { useGet, usePaged } from '../lib/query';
import { Link, useLocation } from '../lib/router';
import type { Batch, Classification, FileState, Page, Workspace } from '../lib/types';
import { Button, LinkButton, More, Notice, Progress, Section } from './kit';

export function useFileStates(): Record<FileState, string> {
  const t = useT();
  return { missing: t('Not arrived', 'Belum sampai'), received: t('Waiting', 'Menunggu'), working: t('Being read', 'Sedang dibaca'), ready: t('Read', 'Telah dibaca'), failed: t('Failed', 'Gagal'), stopped: t('Stopped', 'Dihentikan'), disposed: t('Disposed of', 'Dilupuskan') };
}
/** Where the files of a batch go. It is said before any are sent: the same names and sizes can lie in every case. */
export function Destined({ workspace, levels = [] }: { workspace: string; levels?: readonly Classification[] }) {
  const t = useT(), spaces = useGet<Page<Workspace>>('/workspaces'), name = spaces.data?.items.find((w) => w.id === workspace)?.name;
  return <p data-testid="goes-to">{name && t('They go to: ', 'Dihantar ke: ') + name + '. '}{levels.length > 0 && t('Classification: ', 'Pengelasan: ') + levels.map(classificationName).join(', ') + '.'}</p>;
}
/** How far a batch is, in one line. */
export function BatchBar({ b }: { b: Batch }) {
  const t = useT(), n = b.counts, names = useFileStates(), over = n.ready + n.failed + n.stopped + n.disposed;
  const rest = (['failed', 'missing', 'stopped'] as const).filter((s) => n[s]).map((s) => names[s].toLowerCase() + ' ' + num(n[s]));
  return <Progress value={over / b.files} label={[t(num(n.ready) + ' of ' + num(b.files) + ' read', num(n.ready) + ' daripada ' + num(b.files) + ' telah dibaca'), ...rest].join(', ')} counted />;
}
/** The batches of a case, the newest first. Nothing is shown where there are none. */
export function BatchList({ workspace }: { workspace: string }) {
  const t = useT(), list = usePaged<Batch>('/batches?workspace_id=' + workspace + '&limit=3');
  if (!list.items?.length) return null;
  return <div data-testid="batches"><Section title={t('Batches', 'Kelompok')}>
    <ul className="ledger items">{list.items.map((b) => <li key={b.id}><div className="ledger-main"><Link href={'/batches/' + b.id}>{b.name}</Link><p className="muted small-text">{dateTime(b.created_at) + t(' by ', ' oleh ') + b.created_by.name}</p></div><div className="item-progress"><BatchBar b={b} /></div></li>)}</ul>
    <More next={list.next} busy={list.busy} load={list.loadMore} />
  </Section></div>;
}
/** The browser was closed before everything was sent. Only whoever has the files can go on. */
export function UnsentBatches() {
  const t = useT(), q = usePaged<Batch>(UNSENT), here = useBatches(), [all, setAll] = useState(false);
  const left = (q.items ?? []).filter((b) => !b.stopped_at && toSend(b) > 0 && !here.some((x) => x.id === b.id && x.phase !== 'failed')), other = useSentElsewhere(left.map((b) => b.id)), open = left.filter((b) => !other.has(b.id));
  return <>{open.slice(0, all ? undefined : 3).map((b) => <Notice key={b.id} tone="warn" title={toSend(b) === 1 ? t('1 file of a batch has not arrived', '1 fail dalam satu kelompok belum sampai') : t(num(toSend(b)) + ' files of a batch have not arrived', num(toSend(b)) + ' fail dalam satu kelompok belum sampai')} actions={<LinkButton small href={'/batches/' + b.id}>{t('Open the batch', 'Buka kelompok')}</LinkButton>}><p>{b.name}</p><Destined workspace={b.workspace_id} /></Notice>)}
    {all ? <More next={q.next} busy={q.busy} load={q.loadMore} /> : (open.length > 3 || q.next) && <div className="actions"><Button small onClick={() => setAll(true)}>{t('Show all batches that were interrupted', 'Papar semua kelompok yang terganggu')}</Button></div>}</>;
}
/** What this device is sending, on every page. */
export function BatchUploads() {
  const t = useT(), list = useBatches(), at = useLocation();
  return <>{list.map((u) => (
    <div key={u.id} className={'upload ' + (u.phase === 'done' && u.bad.length ? 'failed' : u.phase)}>
      <div className="upload-main">
        <p className="upload-name">{u.name}</p>
        {(u.phase === 'sending' || u.phase === 'waiting') && isFull(u.error) ? <><p>{errorText(u.error)}</p><Progress value={u.progress} label={t('Not finished. Arrived: ', 'Belum selesai. Telah sampai: ') + num(u.done) + ' / ' + num(u.total)} counted /></> : <>
        {u.phase === 'sending' && <Progress value={u.progress} label={t('Sending. Leave this page open. Arrived: ', 'Menghantar. Biarkan halaman ini terbuka. Telah sampai: ') + num(u.done) + ' / ' + num(u.total)} counted />}
        {u.phase === 'waiting' && <Progress value={u.progress} label={t('Interrupted. It carries on by itself. Arrived: ', 'Terganggu. Ia bersambung sendiri. Telah sampai: ') + num(u.done) + ' / ' + num(u.total)} counted />}</>}
        {u.phase === 'elsewhere' && <p>{t('Another tab on this device is sending this batch. This one only watches, and carries on if the other is closed.', 'Tab lain pada peranti ini sedang menghantar kelompok ini. Tab ini hanya memantau, dan menyambungnya jika tab itu ditutup.')}</p>}
        {u.phase === 'done' && u.done > 0 && <p>{u.done === 1 ? t('1 file has arrived.', '1 fail telah sampai.') : t(num(u.done) + ' files have arrived.', num(u.done) + ' fail telah sampai.')}</p>}
        {u.phase === 'failed' && <p>{errorText(u.error)}</p>}
        {u.bad.length > 0 && <ul>{u.bad.slice(0, 5).map((x, i) => <li key={i}><strong>{x.name}</strong>: {errorText(x.error)}</li>)}{u.bad.length > 5 && <li>{t('and ' + num(u.bad.length - 5) + ' more', 'dan ' + num(u.bad.length - 5) + ' lagi')}</li>}</ul>}
      </div>
      <div className="actions">
        {at.path !== '/batches/' + u.id && <LinkButton small href={'/batches/' + u.id}>{t('Open the batch', 'Buka kelompok')}</LinkButton>}
        {(u.phase === 'failed' || (u.phase === 'done' && u.bad.length > 0)) && <Button small onClick={() => retryBatch(u.id)}>{t('Send again', 'Hantar semula')}</Button>}
        <Button small kind="quiet" onClick={() => dropBatch(u.id)}>{u.phase === 'done' || u.phase === 'failed' ? t('Hide', 'Sembunyi') : u.phase === 'elsewhere' ? t('Do not wait', 'Jangan tunggu') : t('Stop sending', 'Henti menghantar')}</Button>
      </div>
    </div>))}</>;
}
