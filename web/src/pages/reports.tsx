import { useState } from 'react';
import { BASE, del, post } from '../lib/api';
import { atLeast, platformRole } from '../lib/access';
import { bytes, date, dateTime, period as periodText, reportName, workStatusName, problemText } from '../lib/format';
import { useT } from '../lib/i18n';
import { invalidate, useAction, useGet, usePaged } from '../lib/query';
import { useSession } from '../lib/session';
import type { Page, ReportFormat, ReportKind, ReportRun, ReportSchedule, ReportType, Role, Workspace } from '../lib/types';
import { useDepartments } from '../ui/ai';
import { Button, Choice, Confirm, Empty, ErrorNote, Form, Hash, LinkButton, Load, More, PageHead, Section, SelectField, Table, toast } from '../ui/kit';
import { usePeriod } from '../ui/period';

const FORMATS: Record<ReportFormat, string> = { pdf: 'PDF', xlsx: 'Excel', csv: 'CSV', json: 'JSON' };
function useAbout() {
  const t = useT();
  return (k: ReportKind) => ({
    usage_and_cost: t('What was processed, and what the AI cost.', 'Apa yang diproses, dan kos AI.'), turnaround_and_backlog: t('How long items take, and what is still waiting.', 'Berapa lama item mengambil masa, dan apa yang masih menunggu.'),
    transcription_quality: t('How much people had to correct, by language.', 'Berapa banyak yang perlu dibetulkan, mengikut bahasa.'), ai_register_and_use: t('Which models and instructions are used, for what, and how often.', 'Model dan arahan yang digunakan, untuk apa, dan berapa kerap.'),
    access_review: t('Every person, what they can open, and when they last used it.', 'Setiap orang, apa yang boleh dibuka, dan bila kali terakhir digunakan.'), audit_activity: t('What was done, by whom, by day.', 'Apa yang dilakukan, oleh siapa, mengikut hari.'),
    retention_and_disposal: t('What is due, on hold and destroyed.', 'Apa yang tiba masa, dipegang dan dimusnahkan.'), evidence_status: t('Certified items, locked statements and evidence packs.', 'Item disahkan, pernyataan dikunci dan pakej bukti.'), security_events: t('Failed sign-ins, emergency access and changes to access.', 'Log masuk gagal, akses kecemasan dan perubahan akses.'),
  })[k];
}
export default function Reports() {
  const t = useT();
  const types = useGet<Page<ReportType>>('/reports');
  const runs = usePaged<ReportRun>('/reports/runs');
  const { me } = useSession();
  /** A PDF or Excel file that was removed, or that holds what another person may open. Asking for it would only fail. */
  const noFile = (r: ReportRun) => (r.sha256 || r.format === 'csv' || r.format === 'json' ? null : r.run_by && r.run_by.id !== me?.user.id
    ? t('Made with the access of ' + r.run_by.name + '. Run the report yourself.', 'Dibuat dengan akses ' + r.run_by.name + '. Jalankan laporan ini sendiri.')
    : t('The file was removed, because it named an item that has been disposed of. Run the report again.', 'Fail telah dibuang, kerana ia menamakan item yang telah dilupuskan. Jalankan laporan sekali lagi.'));
  const schedules = useGet<Page<ReportSchedule>>('/reports/schedules');
  const [drop, setDrop] = useState<ReportSchedule | null>(null);
  return (
    <div className="page">
      <PageHead title={t('Reports', 'Laporan')} />
      <Load q={types}>{(d) => <Make types={d.items} />}</Load>
      <Section title={t('Finished reports', 'Laporan siap')}>
        {runs.error && <ErrorNote error={runs.error} retry={runs.reload} />}
        {runs.items && (runs.items.length ? <><Table caption={t('Finished reports', 'Laporan siap')} rows={runs.items} rowKey={(r) => r.id} columns={[
          { head: t('Report', 'Laporan'), main: true, cell: (r) => <>{reportName(r.kind)}<br /><span className="muted small-text">{r.scope_name}, {periodText(r.from, r.to)}</span></> },
          { head: t('Run', 'Dijalankan'), cell: (r) => <>{dateTime(r.created_at)}<br /><span className="muted small-text">{r.schedule_id ? t('by schedule', 'mengikut jadual') : r.run_by?.name}</span></> },
          { head: t('Fingerprint', 'Cap jari digital'), cell: (r) => (r.sha256 ? <Hash value={r.sha256.slice(0, 16)} /> : null) },
          { head: t('File', 'Fail'), cell: (r) => (r.status === 'done' && noFile(r) ? <span className="muted small-text">{noFile(r)}</span> : r.status === 'done' ? <LinkButton small icon="download" download href={BASE + '/reports/runs/' + r.id + '/file'}>{FORMATS[r.format]}{r.size ? ', ' + bytes(r.size) : ''}</LinkButton> : r.status === 'failed' ? <span className="field-error">{problemText(r.error) ?? workStatusName('failed')}</span> : <span role="status">{workStatusName(r.status)}</span>) },
        ]} /><More next={runs.next} busy={runs.busy} load={runs.loadMore} /></> : <p className="muted">{t('No report has been run yet.', 'Belum ada laporan dijalankan.')}</p>)}
      </Section>
      <Section title={t('Schedules', 'Jadual')} lead={t('Finished reports appear in the list above. Nothing is sent by email.', 'Laporan siap muncul dalam senarai di atas. Tiada apa-apa dihantar melalui e-mel.')}>
        <Load q={schedules}>{(d) => (d.items.length ? <Table caption={t('Schedules', 'Jadual')} rows={d.items} rowKey={(s) => s.id} columns={[
          { head: t('Report', 'Laporan'), main: true, cell: (s) => reportName(s.kind) }, { head: t('About', 'Mengenai'), cell: (s) => s.scope_name }, { head: t('How often', 'Kekerapan'), cell: (s) => (s.cadence === 'weekly' ? t('Every week', 'Setiap minggu') : t('Every month', 'Setiap bulan')) }, { head: t('Next', 'Seterusnya'), cell: (s) => date(s.next_run_at) }, { head: t('Last', 'Terakhir'), cell: (s) => <>{s.last_run_at ? dateTime(s.last_run_at) : t('Not yet', 'Belum')}{s.last_error && <><br /><span className="field-error">{s.last_error}</span></>}</> }, { head: t('Format', 'Format'), cell: (s) => FORMATS[s.format] },
          { head: t('Change', 'Ubah'), cell: (s) => <Button small onClick={() => setDrop(s)}>{t('Stop', 'Hentikan')}<span className="sr"> {reportName(s.kind)}</span></Button> }]} /> : <p className="muted">{t('No schedules.', 'Tiada jadual.')}</p>)}</Load>
      </Section>
      {drop && <Confirm title={t('Stop this schedule', 'Hentikan jadual ini')} action={t('Stop', 'Hentikan')} onClose={() => setDrop(null)} onDone={async () => { await del('/reports/schedules/' + drop.id); invalidate('/reports/schedules'); }}><p>{t('Reports already made are kept.', 'Laporan yang telah dibuat disimpan.')}</p></Confirm>}
    </div>
  );
}
function Make({ types }: { types: ReportType[] }) {
  const t = useT();
  const { me } = useSession();
  const about = useAbout();
  const depts = useDepartments(), spaces = useGet<Page<Workspace>>('/workspaces');
  const [kind, setKind] = useState<ReportKind | null>(null);
  const [scope, setScope] = useState(''), [format, setFormat] = useState<ReportFormat>('pdf');
  const [when, setWhen] = useState<'now' | 'weekly' | 'monthly'>('now');
  const period = usePeriod();
  const type = types.find((x) => x.kind === kind) ?? types[0];
  // What is drawn from the log is for the admins of a department, and who has access for those who work in it.
  const needs: Role = type?.kind === 'audit_activity' || type?.kind === 'security_events' ? 'admin' : type?.kind === 'access_review' ? 'operator' : 'viewer';
  const mine = (depts.data?.items ?? []).filter((d) => atLeast(d.my_role, needs));
  const places = !type ? [] : [
    ...(type.scopes.includes('platform') && platformRole(me) ? [{ v: 'platform', n: t('Whole system', 'Seluruh sistem') }] : []),
    ...(type.scopes.includes('department') ? mine.map((d) => ({ v: 'd:' + d.id, n: d.name })) : []),
    ...(type.scopes.includes('workspace') ? (spaces.data?.items ?? []).map((w) => ({ v: 'w:' + w.id, n: w.name })) : []),
  ];
  const place = places.find((p) => p.v === scope) ?? places[0];
  const form = type?.formats.includes(format) ? format : type?.formats[0];
  const run = useAction(async () => {
    const where = place!.v.startsWith('d:') ? { department_id: place!.v.slice(2) } : place!.v.startsWith('w:') ? { workspace_id: place!.v.slice(2) } : {};
    if (when === 'now') await post('/reports/' + type!.kind + '/run', { ...where, from: period.from, to: period.to, format: form });
    else await post('/reports/schedules', { kind: type!.kind, params: where, cadence: when, format: form });
    invalidate('/reports');
    toast(when === 'now' ? t('The report is being made. It appears below.', 'Laporan sedang dibuat. Ia muncul di bawah.') : t('Schedule saved', 'Jadual disimpan'));
  });
  if (!type) return <Empty title={t('No reports are open to your role', 'Tiada laporan terbuka untuk peranan anda')} />;
  return (
    <Form busy={run.busy} className="panel form" onSubmit={(e) => { e.preventDefault(); void run.run(); }}>
      <div className="form-row"><SelectField label={t('Report', 'Laporan')} hint={about(type.kind)} value={type.kind} onChange={(e) => setKind(e.target.value as ReportKind)}>{types.map((x) => <option key={x.kind} value={x.kind}>{reportName(x.kind)}</option>)}</SelectField>
        <SelectField label={t('About', 'Mengenai')} value={place?.v ?? ''} onChange={(e) => setScope(e.target.value)}>{places.map((p) => <option key={p.v} value={p.v}>{p.n}</option>)}</SelectField></div>
      <Choice label={t('When', 'Bila')} value={when} onChange={setWhen} options={[{ value: 'now', label: t('Once, now', 'Sekali, sekarang') }, { value: 'weekly', label: t('Every week', 'Setiap minggu') }, { value: 'monthly', label: t('Every month', 'Setiap bulan') }]} />
      <div className="form-row">{when === 'now' && period.fields}<SelectField label={t('File', 'Fail')} value={form} onChange={(e) => setFormat(e.target.value as ReportFormat)}>{type.formats.map((f) => <option key={f} value={f}>{FORMATS[f]}</option>)}</SelectField></div>
      <ErrorNote error={run.error} />
      <div className="form-actions"><Button type="submit" kind="primary" busy={run.busy} disabled={!place}>{when === 'now' ? t('Make the report', 'Buat laporan') : t('Save the schedule', 'Simpan jadual')}</Button></div>
    </Form>
  );
}
