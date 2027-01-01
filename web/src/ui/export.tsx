import { useEffect, useState } from 'react';
import { atLeast } from '../lib/access';
import { BASE, post } from '../lib/api';
import { bytes, dateTime, jobStage, problemText } from '../lib/format';
import { useT } from '../lib/i18n';
import { differText, manyRecords } from '../lib/differs';
import { chainProblem, resultOf } from '../lib/pack';
import { invalidate, useAction, useGet } from '../lib/query';
import type { ExportFormat, Item, Job } from '../lib/types';
import { Older } from './older';
import { Button, Confirm, ErrorNote, Hash, LinkButton, Notice, Progress, toast } from './kit';

/** Stops the one piece of work that `is` picks. With several of them running there is no telling which is meant, so then it offers nothing. */
export function StopJob({ item, is }: { item: Item; is: (kind: string) => boolean }) {
  const t = useT();
  const [asking, setAsking] = useState(false);
  const live = item.jobs.filter((j) => is(j.kind) && (j.status === 'queued' || j.status === 'running')), job = live[0];
  if (!job || live.length > 1 || !atLeast(item.my_role, 'operator')) return null;
  return (
    <div><Button small onClick={() => setAsking(true)}>{t('Stop', 'Hentikan')}</Button>
      {asking && <Confirm title={t('Stop this work?', 'Hentikan kerja ini?')} action={t('Stop', 'Hentikan')} to={job.id} onClose={() => setAsking(false)}
        onDone={async () => { try { await post('/jobs/' + job.id + '/cancel'); } finally { invalidate('/items'); } toast(t('Stopped', 'Dihentikan')); }}><p>{t('The original file is kept, and you can start again later.', 'Fail asal disimpan, dan anda boleh mula semula kemudian.')}</p></Confirm>}</div>
  );
}

export interface Asked { format: ExportFormat; rendition_id?: string; statement_id?: string; allow_stale?: boolean }
/** Asks for a file, waits for it, then offers it. The same button serves every format. */
export function useExport(itemId: string, ids: { redacted?: boolean; mask_version?:string | undefined; kinds?:string[]; rendition_id?: string; statement_id?: string; /** The person asked for it although the text has changed since. */ allow_stale?: boolean } = {}, /** Whether what was asked for may be asked for again now, and how. An agreement that has gone is not repeated. */ still: (asked: Asked) => Asked | null = (x) => x) {
  const [jobId, setJobId] = useState<string | null>(null);
  const [asked, setAsked] = useState<Asked | null>(null), once = asked && still(asked);
  const run = useAction(async (what: Asked) => {
    setAsked(what);
    try { const j = await post<Job>('/items/' + itemId + '/exports', what); setJobId(j.id); } finally { invalidate('/items/' + itemId); }
  });
  const make = { ...run, run: (format: ExportFormat) => run.run({ format, ...ids }) };
  /** The same file once more, whatever is chosen on the page by now. */
  return { jobId, make, again: once ? () => void run.run(once) : undefined };
}
/** Beside every finished evidence pack that is not a plain pass: what its checker will say, and why. The pack can be downloaded all the same. */
export function PackWarning({ job, live }: { job: Job; live?: boolean }) {
  const t = useT();
  const found = resultOf(job);
  if (!found || found.is === 'passed') return null;
  const { is, logs, records } = found, failures = logs.is === 'failed' ? logs.failures : [];
  const [title, what] = {
    unreadable: [t('It is not known whether this pack passed its checks', 'Tidak diketahui sama ada pakej ini lulus semakannya'), t('The pack was made, but what it says about its checks cannot be read. Its checker will say: "Changed or damaged".', 'Pakej telah dibuat, tetapi kenyataannya tentang semakan itu tidak dapat dibaca. Penyemaknya akan menyatakan: "Changed or damaged" (berubah atau rosak).')],
    failed: [failures.every((x) => x.problem === 'not_checked') ? t('The audit log could not be checked', 'Log audit tidak dapat disemak') : t('The audit log failed its check', 'Log audit gagal dalam semakan'), t('The pack was made, but its checker will not confirm it.', 'Pakej telah dibuat, tetapi penyemaknya tidak akan mengesahkannya.')],
    contradicted: [t('The records contradict the audit log', 'Rekod bercanggah dengan log audit'), t('Somebody may have changed the database. The pack was made, but its checker will say: "Unchanged since it was signed, but NOT confirmed: its records contradict the audit log".', 'Seseorang mungkin telah mengubah pangkalan data. Pakej telah dibuat, tetapi penyemaknya akan menyatakan: "Tidak berubah sejak ditandatangani, tetapi TIDAK disahkan: rekodnya bercanggah dengan log audit".')],
    incomplete: [t('Not everything in this pack could be checked', 'Bukan semua dalam pakej ini dapat disemak'), t('Its checker will say: "Genuine, but not fully checked". Nothing speaks against what is named here, but the pack cannot show that nobody changed it before the pack was signed. That is not a pass.', 'Penyemaknya akan menyatakan: "Tulen, tetapi tidak disemak sepenuhnya". Tiada apa-apa yang menyangkal perkara yang dinamakan di sini, tetapi pakej ini tidak dapat menunjukkan bahawa tiada sesiapa mengubahnya sebelum ditandatangani. Ini tidak bermakna pakej itu lulus.')],
  }[is];
  const facts = [
    ...failures.map((x) => (x.log === 'department' ? t('Log of the department: ', 'Log jabatan: ') : t('Log of the whole system: ', 'Log seluruh sistem: ')) + chainProblem(x.problem, x.broken_at)),
    ...(records.is === 'contradict' ? records.problems.map(differText) : []),
    ...(logs.is === 'unsaid' ? [t('This pack does not say whether the audit logs passed their check when it was made.', 'Pakej ini tidak menyatakan sama ada log audit lulus semakan semasa ia dibuat.')] : []),
    ...(records.is === 'unsaid' ? [t('This pack does not say whether its records agree with the audit log.', 'Pakej ini tidak menyatakan sama ada rekodnya sepadan dengan log audit.')] : []),
    ...('not_checked' in records && records.not_checked.length ? [t('Not checked, because the audit log does not say enough about them: ', 'Tidak disemak, kerana log audit tidak menyatakan cukup tentangnya: ') + manyRecords(records.not_checked) + '.'] : []),
  ];
  return (
    <div data-testid="pack-result" data-state={is}><Notice tone={is === 'incomplete' ? 'warn' : 'danger'} {...(live ? { live } : {})} title={title}>
      <p>{what}{is !== 'incomplete' && ' ' + t('Tell your administrator.', 'Maklumkan pentadbir anda.')}</p>
      {facts.length > 0 && <ul className="pack-check">{facts.map((x, i) => <li key={i}>{x}</li>)}</ul>}
      {logs.is === 'failed' && <p className="small-text">{t('Checked on ', 'Disemak pada ')}{dateTime(logs.checked_at)}</p>}
    </Notice></div>
  );
}
/** Where whoever receives a pack finds the checkers, without having to trust the copies inside it. */
export function CheckersHint() {
  const t = useT();
  return (
    <div className="stack" data-testid="checkers"><p>{t('Whoever receives the pack can check it without an account, with the checkers on this page: ', 'Penerima pakej boleh menyemaknya tanpa akaun, dengan alat semakan pada halaman ini: ')}<a href="/verify/" target="_blank" rel="noopener">{location.origin}/verify/</a></p>
      <p className="muted">{t('That page also shows the fingerprint of the signing key. Give the recipient the fingerprint in another way too, for example by phone or on paper.', 'Halaman itu turut memaparkan cap jari digital kunci tandatangan. Beritahu juga cap jari digital itu kepada penerima melalui cara lain, contohnya telefon atau kertas.')}</p></div>
  );
}
export function ExportJob({ id, again, busy }: { id: string; /** Makes the same file anew. */ again: (() => void) | undefined; busy: boolean }) {
  const t = useT();
  const q = useGet<Job>('/jobs/' + id);
  // The item is loaded again whenever something in it changes, and says of each file whether it is older by now.
  const item = useGet<Item>(q.data?.status === 'done' && q.data.item_id ? '/items/' + q.data.item_id : null);
  const j = q.data, over = j && j.status !== 'queued' && j.status !== 'running' ? j.item_id : null;
  // The item lists what was made and what was refused.
  useEffect(() => { if (over) invalidate('/items/' + over); }, [over]);
  if (q.error) return <ErrorNote error={q.error} retry={q.reload} />;
  if (!j) return null;
  if (j.status === 'failed') return <Notice tone="danger">{problemText(j.error) ?? t('The file could not be made.', 'Fail tidak dapat disediakan.')}</Notice>;
  if (j.status === 'cancelled') return <Notice>{t('Stopped.', 'Dihentikan.')}</Notice>;
  if (j.status !== 'done') return <Progress value={j.progress} label={jobStage(j)} />;
  return (
    <><PackWarning job={j} live /><Older mark={item.data?.jobs.find((x) => x.id === id) ?? j} again={again} busy={busy} />
    <div className="ready" role="status">
      <div className="ready-text"><p><strong>{j.result?.name ?? t('Your file is ready', 'Fail anda sedia')}</strong>{j.result ? ', ' + bytes(j.result.size) : ''}</p>{j.result && <p className="muted small-text">SHA-256 <Hash value={j.result.sha256} /></p>}</div>
      <LinkButton kind="primary" icon="download" download href={BASE + '/exports/' + j.id + '/file'}>{t('Download', 'Muat turun')}</LinkButton>
    </div></>
  );
}
