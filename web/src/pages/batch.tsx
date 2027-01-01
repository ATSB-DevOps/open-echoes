import { useEffect, useState } from 'react';
import { atLeast } from '../lib/access';
import { BASE, patch, post, qs } from '../lib/api';
import { dropBatch, filesOf, sendBatch, toSend, useBatches, useSentElsewhere } from '../lib/batch';
import { bytes, dateTime, kindName, num, problemText, stageName, usd } from '../lib/format';
import { useT } from '../lib/i18n';
import { levelsOf, match, MOST, wants, type Picked } from '../lib/picked';
import { byItself, invalidate, refresh, setCached, useAction, useGet } from '../lib/query';
import { Link, useParam } from '../lib/router';
import { useSession } from '../lib/session';
import type { Batch, BatchDone, BatchFile, FileState, Page } from '../lib/types';
import { BatchBar, Destined, useFileStates } from '../ui/batches';
import { Button, ClassBadge, Empty, ErrorNote, Facts, LinkButton, Load, Notice, PageHead, Progress, Section } from '../ui/kit';
import { PickButtons } from '../ui/pick';

const ORDER: FileState[] = ['failed', 'missing', 'received', 'working', 'ready', 'stopped', 'disposed'];
const FIRST = 100;

export default function BatchPage({ params }: { params: Record<string, string> }) {
  const q = useGet<Batch>('/batches/' + params.id);
  return <Load page q={q}>{(b) => <View key={b.id} b={b} />}</Load>;
}
function View({ b }: { b: Batch }) {
  const t = useT(), { me } = useSession(), names = useFileStates();
  const [state, setState] = useParam('state'), [all, setAll] = useState(false);
  const path = '/batches/' + b.id, n = b.counts, open = n.missing + n.received + n.working > 0;
  const rows = useGet<Page<BatchFile>>(path + '/files' + qs({ state, limit: all ? MOST : FIRST }));
  const failed = useGet<Page<BatchFile>>(n.failed ? path + '/files' + qs({ state: 'failed', limit: FIRST }) : null);
  const mine = useBatches().find((x) => x.id === b.id), elsewhere = useSentElsewhere([b.id]).has(b.id) && !mine, sending = elsewhere || mine?.phase === 'sending' || mine?.phase === 'waiting' || mine?.phase === 'elsewhere';
  const operator = atLeast(b.my_role, 'operator'), admin = atLeast(b.my_role, 'admin');
  const [told, setTold] = useState<string[]>([]);
  // A batch that waits, and the end of one, are not announced by the server.
  useEffect(() => { if (!open && b.finished_at) return; const i = setInterval(() => byItself(() => refresh(path)), 15_000); return () => clearInterval(i); }, [open, b.finished_at, path]);
  const after = (x: Batch) => { setCached<Batch>(path, () => x); invalidate(path + '/', '/batches?', '/items'); };
  const done = (d: BatchDone, carried = false) => {
    after(d.batch);
    setTold([
      !d.changed && carried ? t('The batch carries on.', 'Kelompok ini diteruskan.') : d.changed === 1 ? t('1 file was changed.', '1 fail diubah.') : t(num(d.changed) + ' files were changed.', num(d.changed) + ' fail diubah.'),
      ...(d.send_again ? [b.can_send ? t(num(d.send_again) + ' did not arrive whole and have to be chosen again below.', num(d.send_again) + ' tidak sampai dengan lengkap dan perlu dipilih semula di bawah.') : t(num(d.send_again) + ' did not arrive whole. ' + b.created_by.name + ' has to send them again.', num(d.send_again) + ' tidak sampai dengan lengkap. ' + b.created_by.name + ' perlu menghantarnya semula.')] : []),
      ...(d.not_allowed ? [t(num(d.not_allowed) + ' were left as they are, because you may not change them.', num(d.not_allowed) + ' dibiarkan, kerana anda tidak boleh mengubahnya.')] : []),
    ]);
  };
  const again = useAction(async (what: 'failed' | 'stopped') => done(await post<BatchDone>(path + '/retry', { state: what }), what === 'stopped'));
  const stop = useAction(async () => { dropBatch(b.id); done(await post<BatchDone>(path + '/stop')); });
  const urgent = useAction(async () => after(await patch<Batch>(path, { urgent: !b.urgent })));
  const pick = useAction(async (picked: Picked[]) => {
    const m = match(await filesOf(b.id), picked);
    sendBatch(me.user.id, b, m.send);
    setTold([
      m.send.length ? t(num(m.send.length) + (m.send.length === 1 ? ' file is sent.' : ' files are sent.'), num(m.send.length) + ' fail dihantar.') : t('None of these files is missing here.', 'Tiada antara fail ini yang belum sampai di sini.'),
      ...(m.there ? [t(num(m.there) + ' have arrived already.', num(m.there) + ' telah pun sampai.')] : []),
      ...(m.others ? [t(num(m.others) + ' do not belong to this batch.', num(m.others) + ' bukan milik kelompok ini.')] : []),
      ...(m.unsure.length ? [t('Several files have the same name and size, so it is not clear which one is which. Choose the whole folder instead: ', 'Beberapa fail mempunyai nama dan saiz yang sama, jadi tidak jelas yang mana satu. Pilih seluruh folder: ') + m.unsure.slice(0, 5).join(', ')] : []),
    ]);
  });
  // A stopped batch takes no file, so it has to carry on before one can be sent again, also when nothing in it was stopped.
  const need = n.missing + b.send_again, held = !!b.stopped_at && need > 0, choose = !sending && !b.stopped_at && toSend(b) > 0;
  // Choosing files sends them, so the page first says where they go.
  const asked = useGet<Page<BatchFile>>(choose ? path + '/files' + qs({ limit: MOST }) : null), levels = asked.data && levelsOf(asked.data.items.filter(wants));
  const why = (f: BatchFile) => f.hidden ? t('Only for named people', 'Hanya untuk orang yang dinamakan') : problemText(f.error);
  const title = (f: BatchFile) => f.hidden ? t('File ', 'Fail ') + f.n : f.item_id ? <Link href={'/items/' + f.item_id}>{f.title ?? f.filename}</Link> : f.title ?? f.filename;
  const shown = ORDER.filter((s) => n[s] > 0);
  return (
    <div className="page">
      <PageHead title={b.name} tab={t('Batch', 'Kelompok')} back={{ href: '/workspaces/' + b.workspace_id, label: t('To the case or project', 'Ke kes atau projek') }} actions={<>
        <LinkButton href={'/workspaces/' + b.workspace_id + '?batch=' + b.id}>{t('Show its items', 'Papar itemnya')}</LinkButton>
        {operator && n.missing + n.received > 0 && !b.stopped_at && <Button busy={stop.busy} onClick={() => void stop.run()}>{t('Stop what has not begun', 'Hentikan yang belum bermula')}</Button>}
        {operator && (n.stopped > 0 || held) && <Button busy={again.busy} onClick={() => void again.run('stopped')}>{n.stopped ? t('Carry on with the stopped files', 'Teruskan fail yang dihentikan') : t('Carry on with this batch', 'Teruskan kelompok ini')}</Button>}
        {admin && open && <Button busy={urgent.busy} onClick={() => void urgent.run()}>{b.urgent ? t('No longer urgent', 'Tidak lagi segera') : t('Urgent: before other batches', 'Segera: sebelum kelompok lain')}</Button>}
        <LinkButton icon="download" download href={BASE + path + '/files.csv'}>{t('List as CSV', 'Senarai CSV')}</LinkButton></>}>
        <div className="item-facts"><span className="muted">{[num(b.files) + t(b.files === 1 ? ' file' : ' files', ' fail'), bytes(b.size), dateTime(b.created_at) + t(' by ', ' oleh ') + b.created_by.name].join(', ')}</span>{b.urgent && <span className="tag warn">{t('Urgent', 'Segera')}</span>}</div>
      </PageHead>
      <BatchBar b={b} />
      {[again, stop, urgent, pick].map((a, i) => a.error ? <ErrorNote key={i} error={a.error} /> : null)}
      {told.length > 0 && <div data-testid="told"><Notice live>{told.join(' ')}</Notice></div>}
      {b.waits && <div data-testid="waits"><Notice tone="warn" title={b.waits.reason === 'cost_cap' ? t('This batch waits: the cost limit of the department for today is reached', 'Kelompok ini menunggu: had kos jabatan bagi hari ini telah dicapai') : t('This batch waits: the AI provider does not accept work at the moment', 'Kelompok ini menunggu: penyedia AI tidak menerima kerja buat masa ini')}>{t('It carries on by itself ', 'Ia bersambung sendiri ') + dateTime(b.waits.until)}{b.waits.reason === 'cost_cap' && t(', or as soon as a department admin raises the limit', ', atau sebaik sahaja pentadbir jabatan menaikkan had')}.</Notice></div>}
      {n.failed > 0 && <Section title={n.failed === 1 ? t('1 file failed', '1 fail gagal') : t(num(n.failed) + ' files failed', num(n.failed) + ' fail gagal')} actions={operator && <Button small kind="primary" busy={again.busy} onClick={() => void again.run('failed')}>{n.failed === 1 ? t('Try it again', 'Cuba semula') : t('Try all of them again', 'Cuba semula semuanya')}</Button>}>
        <div data-testid="failed">{failed.error && <ErrorNote error={failed.error} retry={failed.reload} />}<ul className="ledger">{(failed.data?.items ?? []).slice(0, 10).map((f) => <li key={f.id}><div className="ledger-main"><p>{title(f)}</p><p className="small-text">{why(f)}{f.send_again && ' ' + t('The file has to be sent again.', 'Fail ini perlu dihantar semula.')}</p></div></li>)}</ul>
          {n.failed > 10 && <Button small onClick={() => { setState('failed'); document.getElementById('files')?.scrollIntoView(); }}>{t('Show all ' + num(n.failed), 'Papar semua ' + num(n.failed))}</Button>}</div>
      </Section>}
      {choose && <div data-testid="choose"><Notice tone="warn" title={n.missing ? (n.missing === 1 ? t('1 file has not arrived', '1 fail belum sampai') : t(num(n.missing) + ' files have not arrived', num(n.missing) + ' fail belum sampai')) : b.send_again === 1 ? t('1 file has to be sent again', '1 fail perlu dihantar semula') : t(num(b.send_again) + ' files have to be sent again', num(b.send_again) + ' fail perlu dihantar semula')} actions={levels && <PickButtons small onPick={(p) => void pick.run(p)} />}>{t('Choose the same files or the same folder again. Only what is missing is sent.', 'Pilih fail atau folder yang sama sekali lagi. Hanya yang belum sampai dihantar.')}{levels && <Destined workspace={b.workspace_id} levels={levels} />}{asked.error && <ErrorNote error={asked.error} retry={asked.reload} />}</Notice></div>}
      {elsewhere && <div data-testid="elsewhere"><Notice>{t('Another tab on this device is sending the files of this batch.', 'Tab lain pada peranti ini sedang menghantar fail kelompok ini.')}</Notice></div>}
      {held && <div data-testid="held"><Notice tone="warn" title={need === 1 ? t('1 file still has to be sent, but this batch was stopped', '1 fail masih perlu dihantar, tetapi kelompok ini telah dihentikan') : t(num(need) + ' files still have to be sent, but this batch was stopped', num(need) + ' fail masih perlu dihantar, tetapi kelompok ini telah dihentikan')}>{t('It has to carry on first. Then the files can be sent.', 'Kelompok ini perlu diteruskan dahulu. Kemudian fail boleh dihantar.')}</Notice></div>}
      {!b.can_send && need > 0 && !held && <p className="muted">{t(b.created_by.name + ' has to send the files that have not arrived.', b.created_by.name + ' perlu menghantar fail yang belum sampai.')}</p>}
      <Section id="files" title={t('Files', 'Fail')}>
        <div className="actions" role="group" aria-label={t('Which files', 'Fail yang mana')}>
          {['' as const, ...shown].map((s) => <Button key={s} small aria-pressed={state === s} onClick={() => { setState(s); setAll(false); }}>{s ? names[s] + ' ' + num(n[s]) : t('All ', 'Semua ') + num(b.files)}</Button>)}
        </div>
        <Load q={rows}>{(d) => d.items.length ? <>
          <ul className="ledger items" data-testid="files">{d.items.map((f) => (
            <li key={f.id}>
              <div className="ledger-main"><p>{title(f)}</p><p className="muted small-text">{[num(f.n), kindName(f.kind), bytes(f.size), f.reference].filter(Boolean).join(', ')}</p>{f.state === 'failed' && <p className="small-text">{why(f)}</p>}</div>
              {f.state === 'working' ? <div className="item-progress"><Progress value={f.progress} label={stageName(f.stage)} /></div> : <span className={'state ' + (f.state === 'failed' ? 'failed' : '')}>{names[f.state]}</span>}
              <span className="badges"><ClassBadge c={f.classification} /></span>
            </li>))}</ul>
          {d.next && !all && <div className="actions"><Button onClick={() => setAll(true)}>{t('Show all', 'Papar semua')}</Button></div>}
        </> : <Empty title={t('No file is in this state now', 'Tiada fail dalam keadaan ini sekarang')} action={<Button onClick={() => setState('')}>{t('Show all', 'Papar semua')}</Button>} />}</Load>
      </Section>
      {operator && <Section title={t('Costs', 'Kos')}><div className="panel"><Facts rows={[[t('So far', 'Setakat ini'), usd(b.cost_usd)], [t('In all, a rough guess', 'Keseluruhan, anggaran kasar'), b.estimate_usd === null ? t('Not known until the first files have been read', 'Belum diketahui sehingga fail pertama dibaca') : usd(b.estimate_usd)]]} /></div></Section>}
    </div>
  );
}
