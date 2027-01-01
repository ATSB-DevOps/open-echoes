import { platformRole } from '../lib/access';
import { qs } from '../lib/api';
import { bytes, itemStatusName, jobName, kindName, languageName, num, percent, span, statementStatusName, usd } from '../lib/format';
import { useT } from '../lib/i18n';
import { useGet } from '../lib/query';
import { Link, useParam } from '../lib/router';
import { useSession } from '../lib/session';
import type { Page, PlatformDashboard, SourceWarningCount, WorkDashboard, Workspace } from '../lib/types';
import { warningName } from '../lib/warnings';
import { useDepartments } from '../ui/ai';
import { Bars, DayColumns, Figure, Meter, Readings, type Series, type Slot } from '../ui/charts';
import { Cut, Empty, Load, Loading, PageHead, Section, SelectField, Table } from '../ui/kit';
import { daysBetween, usePeriod } from '../ui/period';

type Defs = Record<string, string>;
/** What each figure means, in both languages; the API's own wording is used for any figure not listed here. */
function useMeaning(defs: Defs) {
  const t = useT();
  const own: Record<string, string> = {
    active_users: t('People who signed in during the period.', 'Orang yang log masuk dalam tempoh ini.'),
    queue: t('Jobs waiting now, and the longest time for which a person or a batch with waiting work was not served.', 'Kerja yang menunggu sekarang, dan masa paling lama seseorang atau satu kelompok yang ada kerja menunggu tidak dilayan.'),
    storage_bytes: t('Space used by all stored files, encrypted.', 'Ruang yang digunakan oleh semua fail yang disimpan, dalam bentuk disulitkan.'),
    chains: t('Audit logs whose last check found every entry in place.', 'Log audit yang semakan terakhirnya mendapati setiap catatan lengkap.'),
    source_warnings: t('Warnings raised in the period about recordings and files that were damaged, incomplete or only partly read.', 'Amaran dalam tempoh ini tentang rakaman dan fail yang rosak, tidak lengkap atau hanya dibaca sebahagian.'),
    open_break_glass: t('Emergency access that is open now.', 'Akses kecemasan yang terbuka sekarang.'),
    failed_sign_ins: t('Wrong passwords and codes during the period.', 'Kata laluan dan kod yang salah dalam tempoh ini.'),
    turnaround: t('Half of the items took less than the typical time. 9 of 10 took less than the longer time.', 'Separuh daripada item mengambil masa kurang daripada masa lazim. 9 daripada 10 mengambil masa kurang daripada masa yang lebih lama.'),
    backlog: t('Items not certified yet, by how long ago their text was ready.', 'Item yang belum disahkan, mengikut berapa lama teksnya telah sedia.'),
    corrections_per_100_words: t('Words people changed for every 100 the machine wrote. Lower means the machine text was better.', 'Perkataan yang diubah bagi setiap 100 yang ditulis mesin. Lebih rendah bermakna teks mesin lebih baik.'),
    disagree_rate: t('Words the two models heard differently, where a second model was used.', 'Perkataan yang didengar berbeza oleh kedua-dua model, jika model kedua digunakan.'),
    cost: t('Estimated from Google\'s price list. The invoice from Google may differ.', 'Dianggarkan daripada senarai harga Google. Invois Google mungkin berbeza.'),
    retention_due_30_days: t('Items whose keeping time ends within 30 days.', 'Item yang tempoh simpanannya tamat dalam 30 hari.'),
    ai: t('Estimated from Google\'s price list. The invoice from Google may differ.', 'Dianggarkan daripada senarai harga Google. Invois Google mungkin berbeza.'),
  };
  return (k: string): string | undefined => own[k] ?? defs[k];
}

export default function Dashboard() {
  const t = useT();
  const { me } = useSession();
  const [asked, setAsked] = useParam('view'), [ws, setWs] = useParam('workspace');
  const depts = useDepartments(), spaces = useGet<Page<Workspace>>('/workspaces');
  const period = usePeriod();
  if (!depts.data || !spaces.data) return <Loading />;
  const platform = !!platformRole(me);
  const mine = depts.data.items.filter((d) => d.my_role);
  const loose = spaces.data.items.filter((w) => !mine.some((d) => d.id === w.department_id));
  const first = mine[0] ? 'd:' + mine[0].id : platform ? 'platform' : loose[0] ? 'w:' + loose[0].id : '';
  const view = ws ? 'w:' + ws : asked || first;
  const pick = (v: string) => { if (v.startsWith('w:')) { setAsked(''); setWs(v.slice(2)); } else { setWs(''); setAsked(v); } };
  const range = { from: period.from, to: period.to };
  const url = view === 'platform' ? '/dashboards/platform' + qs(range) : view.startsWith('d:') ? '/dashboards/department' + qs({ department_id: view.slice(2), ...range }) : view.startsWith('w:') ? '/dashboards/workspace' + qs({ workspace_id: view.slice(2), ...range }) : null;
  return (
    <div className="page">
      <PageHead title={t('Dashboard', 'Papan pemuka')} />
      {!url ? <Empty title={t('Nothing to show yet', 'Belum ada apa-apa untuk dipaparkan')}>{t('Figures appear once you have access to a department or a case.', 'Angka dipaparkan apabila anda ada akses kepada jabatan atau kes.')}</Empty> : (
        <>
          <div className="filters">
            <SelectField label={t('Show', 'Papar')} value={view} onChange={(e) => pick(e.target.value)}>
              {platform && <option value="platform">{t('Whole system', 'Seluruh sistem')}</option>}
              {mine.length > 0 && <optgroup label={t('Departments', 'Jabatan')}>{mine.map((d) => <option key={d.id} value={'d:' + d.id}>{d.name}</option>)}</optgroup>}
              {spaces.data.items.length > 0 && <optgroup label={t('Cases and projects', 'Kes dan projek')}>{spaces.data.items.map((w) => <option key={w.id} value={'w:' + w.id}>{w.name}</option>)}</optgroup>}
            </SelectField>
            {period.fields}
          </div>
          {view === 'platform' ? <Platform key={url} url={url} /> : <Work key={url} url={url} />}
        </>
      )}
    </div>
  );
}
/** Sound by day in hours, or in minutes while no day has a full hour: a chart that says 0.0 everywhere tells nothing. */
function Sound({ title, days, series }: { title: [string, string]; days: string[]; series: Series[] }) {
  const t = useT();
  const short = days.every((_, i) => series.reduce((n, s) => n + s.values[i]!, 0) < 1);
  return <DayColumns title={title[short ? 1 : 0]} days={days} series={short ? series.map((s) => ({ ...s, values: s.values.map((v) => v * 60) })) : series} format={(n) => num(n, 1) + (short ? ' min' : t(' h', ' jam'))} />;
}
const slotOf = (l: string): Slot => ({ ms: 1, en: 2, zh: 3, ta: 4 } as Record<string, Slot>)[l] ?? 5;

function Work({ url }: { url: string }) {
  const q = useGet<WorkDashboard>(url);
  return <Load q={q}>{(d) => <WorkView d={d} />}</Load>;
}
function WorkView({ d }: { d: WorkDashboard }) {
  const t = useT();
  const means = useMeaning(d.definitions);
  const days = daysBetween(d.from, d.to);
  const at = new Map(days.map((x, i) => [x, i]));
  const byLang = new Map<string, Series>();
  for (const h of d.audio_hours) {
    const slot = slotOf(h.language), key = slot === 5 ? 'other' : h.language;
    let s = byLang.get(key);
    if (!s) { s = { key, label: slot === 5 ? t('Other languages', 'Bahasa lain') : languageName(key), slot, values: days.map(() => 0) }; byLang.set(key, s); }
    const i = at.get(h.day.slice(0, 10));
    if (i !== undefined) s.values[i]! += h.hours;
  }
  const series = [...byLang.values()].sort((a, b) => a.slot - b.slot);
  const ages = { '0-1d': t('Less than a day', 'Kurang sehari'), '1-3d': t('1 to 3 days', '1 hingga 3 hari'), '3-7d': t('3 to 7 days', '3 hingga 7 hari'), '7d+': t('More than a week', 'Lebih seminggu') };
  const waiting = d.backlog.reduce((n, b) => n + b.count, 0);
  const cap = d.cost.daily_cap_usd;
  return (
    <div className="stack-xl">
      <Section title={t('Waiting to be checked', 'Menunggu untuk disemak')}>
        <div className="chart-grid">
          <Bars title={waiting === 0 ? t('Nothing is waiting', 'Tiada yang menunggu') : t(num(waiting) + (waiting === 1 ? ' item' : ' items') + ', by age', num(waiting) + ' item, mengikut umur')} note={means('backlog')} rows={d.backlog.map((b) => ({ key: b.bucket, label: ages[b.bucket], value: b.count }))} />
          <Figure title={t('How long the work takes', 'Berapa lama kerja mengambil masa')} note={means('turnaround')}>
            <Table caption={t('Turnaround', 'Tempoh siap')} rows={[{ k: 'a', n: t('From adding to first text', 'Dari ditambah hingga teks pertama'), s: d.turnaround.upload_to_draft }, { k: 'b', n: t('From first text to certified', 'Dari teks pertama hingga disahkan'), s: d.turnaround.draft_to_certified }]} rowKey={(r) => r.k} columns={[{ head: t('Step', 'Langkah'), main: true, cell: (r) => r.n }, { head: t('Typical', 'Lazim'), num: true, cell: (r) => span(r.s.median_s) }, { head: t('9 of 10 within', '9 daripada 10 dalam'), num: true, cell: (r) => span(r.s.p90_s) }]} />
          </Figure>
        </div>
        {d.reviewers.length > 0 && <Table caption={t('Work by reviewer', 'Kerja mengikut penyemak')} rows={d.reviewers} rowKey={(r) => r.user.id} columns={[{ head: t('Reviewer', 'Penyemak'), main: true, cell: (r) => r.user.name }, { head: t('Waiting', 'Menunggu'), num: true, cell: (r) => num(r.waiting) }, { head: t('Certified in the period', 'Disahkan dalam tempoh'), num: true, cell: (r) => num(r.certified) }]} />}
        <Cut shown={d.reviewers.length} total={d.reviewers_total} />
      </Section>
      <Section title={t('What came in', 'Yang diterima')}>
        <Sound title={[t('Hours of sound by day and language', 'Jam bunyi mengikut hari dan bahasa'), t('Minutes of sound by day and language', 'Minit bunyi mengikut hari dan bahasa')]} days={days} series={series} />
        <div className="chart-grid">
          <Bars title={t('Items by state', 'Item mengikut status')} rows={d.items_by_status.map((x) => ({ key: x.status, label: itemStatusName(x.status), value: x.count }))} />
          <Bars title={t('Items by kind', 'Item mengikut jenis')} rows={d.items_by_kind.map((x) => ({ key: x.kind, label: kindName(x.kind), value: x.count }))} />
          <Bars title={t('Statements by state', 'Pernyataan mengikut status')} rows={d.statements_by_status.map((x) => ({ key: x.status, label: statementStatusName(x.status), value: x.count }))} />
        </div>
      </Section>
      <Section title={t('How good the machine text is', 'Mutu teks mesin')}>
        <div className="chart-grid">
          <Bars title={t('Corrections for every 100 words', 'Pembetulan bagi setiap 100 perkataan')} note={means('corrections_per_100_words')} rows={d.corrections_per_100_words.map((x) => ({ key: x.language, label: languageName(x.language), value: x.value, extra: t('of ' + num(x.words) + ' words', 'daripada ' + num(x.words) + ' perkataan') }))} format={(n) => num(n, 1)} />
          <Readings rows={[{ label: t('Words the models disagree on', 'Perkataan yang tidak disepakati model'), value: d.disagree_rate === null ? t('No data', 'Tiada data') : percent(d.disagree_rate), means: means('disagree_rate') }]} />
        </div>
      </Section>
      <SourceWarnings rows={d.source_warnings} means={means('source_warnings')} />
      <Section title={t('Cost and keeping', 'Kos dan penyimpanan')}>
        <Readings rows={[
          { label: t('AI cost today', 'Kos AI hari ini'), value: <>{usd(d.cost.today_usd)}{cap !== null && <span className="muted"> {t('of a limit of ', 'daripada had ')}{usd(cap)}</span>}{cap !== null && <Meter value={d.cost.today_usd} of={cap} label={t('Used of today\'s limit', 'Digunakan daripada had hari ini')} />}</>, means: cap === null ? t('No daily limit is set for this department.', 'Tiada had harian ditetapkan bagi jabatan ini.') : t('AI stops for the day when the limit is reached.', 'AI berhenti untuk hari itu apabila had dicapai.') },
          { label: t('AI cost in the period', 'Kos AI dalam tempoh'), value: usd(d.cost.period_usd), means: means('cost') },
          { label: t('Due for disposal soon', 'Akan tiba masa pelupusan'), value: num(d.retention_due_30_days), means: means('retention_due_30_days') },
        ]} />
      </Section>
    </div>
  );
}

/** How often sources arrive damaged or incomplete. Left out when nothing was found, so that it means something when it shows. */
function SourceWarnings({ rows, means }: { rows: SourceWarningCount[]; means: string | undefined }) {
  const t = useT();
  if (!rows.length) return null;
  const bars = (serious: boolean) => rows.filter((r) => r.serious === serious).map((r) => ({ key: r.code, label: warningName(r.code), value: r.count })).sort((a, b) => b.value - a.value);
  const grave = bars(true), small = bars(false);
  return (
    <Section title={t('Problems with sources', 'Masalah pada sumber')} {...(means ? { lead: means } : {})}>
      <div className="chart-grid">{grave.length > 0 && <Bars title={t('Serious, need a person', 'Serius, perlu tindakan manusia')} rows={grave} />}{small.length > 0 && <Bars title={t('For information', 'Untuk makluman')} rows={small} slot={2} />}</div>
    </Section>
  );
}

function Platform({ url }: { url: string }) {
  const t = useT();
  const q = useGet<PlatformDashboard>(url);
  return <Load q={q}>{(d) => <PlatformView d={d} t={t} />}</Load>;
}
function PlatformView({ d, t }: { d: PlatformDashboard; t: (en: string, ms: string) => string }) {
  const means = useMeaning(d.definitions);
  const days = daysBetween(d.from, d.to);
  const one = (list: { day: string; v: number }[]) => { const m = new Map(list.map((x) => [x.day.slice(0, 10), x.v])); return days.map((x) => m.get(x) ?? 0); };
  const sum = (key: (r: PlatformDashboard['ai'][number]) => string) => { const m = new Map<string, { cost: number; calls: number }>(); for (const r of d.ai) { const o = m.get(key(r)) ?? { cost: 0, calls: 0 }; o.cost += r.cost_usd; o.calls += r.calls; m.set(key(r), o); } return [...m].map(([k, v]) => ({ key: k, label: k, value: v.cost, extra: t(num(v.calls) + ' calls', num(v.calls) + ' panggilan') })).sort((a, b) => b.value - a.value); };
  const all = d.chains.valid + d.chains.broken + d.chains.unchecked;
  return (
    <div className="stack-xl">
      <Section title={t('Now', 'Sekarang')}>
        <Readings rows={[
          { label: t('Jobs waiting', 'Kerja menunggu'), value: <>{num(d.queue.depth)}{d.queue.oldest_wait_s !== null && d.queue.depth > 0 && <span className="muted"> {t('not served for ', 'tidak dilayan selama ')}{span(d.queue.oldest_wait_s)}</span>}</>, means: means('queue') },
          { label: t('Audit logs intact', 'Log audit utuh'), value: num(d.chains.valid) + ' / ' + num(all), means: [d.chains.broken > 0 && t(num(d.chains.broken) + ' failed the check. Open Governance to see which.', num(d.chains.broken) + ' gagal semakan. Buka Tadbir urus untuk melihat yang mana.'), d.chains.unchecked > 0 && t(num(d.chains.unchecked) + ' not checked yet.', num(d.chains.unchecked) + ' belum disemak.')].filter(Boolean).join(' ') || means('chains'), bad: d.chains.broken > 0 },
          { label: t('Emergency access open', 'Akses kecemasan terbuka'), value: num(d.open_break_glass), means: means('open_break_glass'), bad: d.open_break_glass > 0 },
          { label: t('Storage used', 'Storan digunakan'), value: bytes(d.storage_bytes), means: means('storage_bytes') },
          { label: t('Departments', 'Jabatan'), value: num(d.departments) },
          { label: t('People active', 'Orang aktif'), value: num(d.active_users), means: means('active_users') },
          { label: t('Failed sign-ins', 'Log masuk gagal'), value: num(d.failed_sign_ins), means: means('failed_sign_ins') },
        ]} />
        <p><Link className="alone" href="/monitoring">{t('See the health of each part', 'Lihat kesihatan setiap bahagian')}</Link></p>
      </Section>
      <Section title={t('Work done', 'Kerja yang dibuat')}>
        <div className="chart-grid">
          <DayColumns title={t('Items added by day', 'Item ditambah mengikut hari')} whole days={days} series={[{ key: 'items', label: t('Items', 'Item'), slot: 2, values: one(d.items_by_day.map((x) => ({ day: x.day, v: x.count }))) }]} />
          <Sound title={[t('Hours of sound by day', 'Jam bunyi mengikut hari'), t('Minutes of sound by day', 'Minit bunyi mengikut hari')]} days={days} series={[{ key: 'hours', label: t('Sound', 'Bunyi'), slot: 1, values: one(d.audio_hours_by_day.map((x) => ({ day: x.day, v: x.hours }))) }]} />
        </div>
        {d.jobs.length > 0 && <Table caption={t('Jobs', 'Kerja')} rows={d.jobs} rowKey={(j) => j.kind} columns={[{ head: t('Kind of work', 'Jenis kerja'), main: true, cell: (j) => jobName(j.kind) }, { head: t('Done', 'Siap'), num: true, cell: (j) => num(j.ok) }, { head: t('Failed', 'Gagal'), num: true, cell: (j) => num(j.failed) }, { head: t('Typical time', 'Masa lazim'), num: true, cell: (j) => span(j.median_s) }, { head: t('9 of 10 within', '9 daripada 10 dalam'), num: true, cell: (j) => span(j.p90_s) }]} />}
      </Section>
      <SourceWarnings rows={d.source_warnings} means={means('source_warnings')} />
      <Section title={t('AI cost', 'Kos AI')} lead={means('ai')}>
        <div className="chart-grid"><Bars title={t('By department', 'Mengikut jabatan')} rows={sum((r) => r.department)} format={usd} /><Bars title={t('By model', 'Mengikut model')} rows={sum((r) => r.model)} format={usd} slot={2} /></div>
      </Section>
    </div>
  );
}
