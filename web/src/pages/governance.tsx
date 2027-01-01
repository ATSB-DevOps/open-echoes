import { useEffect, useState } from 'react';
import { get, qs } from '../lib/api';
import { atLeast, hasContentAccess, platformRole } from '../lib/access';
import { classificationName, date, dateTime, isRecent, keepFor, num, percent, purposeName, usd } from '../lib/format';
import { useT } from '../lib/i18n';
import { useGet } from '../lib/query';
import { Link, useParam } from '../lib/router';
import { useSession } from '../lib/session';
import type { Governance as Gov, ItemSummary, Page, PromptEntry } from '../lib/types';
import { useDepartments } from '../ui/ai';
import { Meter, Readings } from '../ui/charts';
import { Icon } from '../ui/icons';
import { CheckersHint } from '../ui/export';
import { SigningKey } from '../ui/signingkey';
import { Cut, Hash, LinkButton, Load, Loading, Notice, PageHead, Section, SelectField, Table } from '../ui/kit';

export default function Governance() {
  const t = useT();
  const { me } = useSession();
  const [dept, setDept] = useParam('department');
  const depts = useDepartments();
  const plat = !!platformRole(me);
  const mine = (depts.data?.items ?? []).filter((d) => plat || d.my_role);
  const at = dept || (plat ? '' : mine[0]?.id ?? '');
  const q = useGet<Gov>(depts.data ? '/governance/overview' + qs({ department_id: at }) : null);
  const prompts = useGet<Page<PromptEntry>>('/governance/prompts');
  if (!depts.data) return <Loading />;
  return (
    <div className="page">
      <PageHead title={t('Governance', 'Tadbir urus')} lead={t('What AI is used here, what it may be given, and whether people check its work.', 'AI yang digunakan di sini, apa yang boleh diberikan kepadanya, dan sama ada manusia menyemak hasilnya.')} />
      {(mine.length > 1 || plat) && mine.length > 0 && <div className="filters"><SelectField label={t('Department', 'Jabatan')} value={at} onChange={(e) => setDept(e.target.value)}>{plat && <option value="">{t('All departments', 'Semua jabatan')}</option>}{mine.map((d) => <option key={d.id} value={d.id}>{d.name}</option>)}</SelectField></div>}
      <Load q={q}>{(g) => (
        <>
          {g.chains.some((c) => c.valid === false) && <Notice tone="danger" title={t('An audit log failed its check', 'Satu log audit gagal semakan')}>{t('Entries may have been changed outside Echoes. Keep the system as it is and tell your security team.', 'Catatan mungkin telah diubah di luar Echoes. Biarkan sistem seperti sedia ada dan maklumkan pasukan keselamatan anda.')}</Notice>}
          {g.break_glass.filter((b) => !b.ended_at).map((b) => <Notice key={b.id} tone="danger" title={t('Emergency access is open: ', 'Akses kecemasan terbuka: ') + b.department_name}>{b.user.name}, {t('until ', 'hingga ')}{dateTime(b.expires_at)}. {b.reason}</Notice>)}
          <Section title={t('What each department allows', 'Apa yang dibenarkan setiap jabatan')}>
            <Table caption={t('Policy by department', 'Dasar mengikut jabatan')} rows={g.departments} rowKey={(d) => d.id} columns={[
              { head: t('Department', 'Jabatan'), main: true, cell: (d) => d.name },
              { head: t('Admins', 'Pentadbir'), cell: (d) => (d.admins.length ? d.admins.map((a, i) => <span key={a.id}>{i ? ', ' : ''}{a.name}{a.platform_admin && <span className="muted"> ({t('also platform admin', 'juga pentadbir sistem')})</span>}</span>) : <span className="tag warn">{t('None', 'Tiada')}</span>) },
              { head: t('Outside AI', 'AI luar'), cell: (d) => (d.settings.ai_enabled ? t('Up to ', 'Sehingga ') + classificationName(d.settings.max_ai_classification).toLocaleLowerCase() : t('Nothing, AI is off', 'Tiada, AI dimatikan')) },
              { head: t('Own network', 'Rangkaian sendiri'), cell: (d) => (d.settings.ai_enabled ? t('Up to ', 'Sehingga ') + classificationName(d.settings.max_local_ai_classification ?? 'internal').toLocaleLowerCase() : t('Nothing, AI is off', 'Tiada, AI dimatikan')) },
              { head: t('Own edits may be self-certified', 'Boleh sahkan suntingan sendiri'), cell: (d) => (d.settings.allow_self_certify ? t('Yes', 'Ya') : t('No', 'Tidak')) },
              { head: t('Keeps items for', 'Menyimpan item selama'), cell: (d) => (d.settings.retention_days ? keepFor(d.settings.retention_days) : t('No limit', 'Tiada had')) },
              { head: t('AI calls (refused)', 'Panggilan AI (ditolak)'), num: true, cell: (d) => num(d.calls) + ' (' + num(d.refused) + ')' },
              { head: t('Cost today', 'Kos hari ini'), num: true, cell: (d) => <>{usd(d.cost_today_usd)}{d.settings.daily_cost_cap_usd !== null && <><span className="muted"> / {usd(d.settings.daily_cost_cap_usd)}</span><Meter value={d.cost_today_usd} of={d.settings.daily_cost_cap_usd} label={t('Used of the daily limit', 'Digunakan daripada had harian')} /></>}</> }]} />
          </Section>
          <Section title={t('Do people check the machine?', 'Adakah manusia menyemak mesin?')}>
            <Readings rows={[
              { label: t('Waiting for a person', 'Menunggu semakan'), value: num(g.review.needs_review), means: t('Machine text that nobody has certified yet.', 'Teks mesin yang belum disahkan sesiapa.') },
              { label: t('Certified by a person', 'Disahkan oleh manusia'), value: num(g.review.certified) },
              { label: t('Passages changed by people', 'Petikan yang diubah'), value: g.review.segments ? percent(g.review.segments_edited / g.review.segments) : t('No data', 'Tiada data'), means: t(num(g.review.segments_edited) + ' of ' + num(g.review.segments) + ' passages.', num(g.review.segments_edited) + ' daripada ' + num(g.review.segments) + ' petikan.') },
              { label: t('Words the two models heard differently', 'Perkataan yang didengar berbeza'), value: g.review.words ? percent(g.review.words_disagreed / g.review.words) : t('No data', 'Tiada data'), means: t('Marked in the transcript until a person settles them.', 'Ditandakan dalam transkrip sehingga diputuskan oleh manusia.') },
            ]} />
          </Section>
          <Section title={t('AI register', 'Daftar AI')} actions={(plat || atLeast(mine.find((d) => d.id === at)?.my_role, 'admin')) && <LinkButton small href={'/ai-use' + qs({ department: at })}>{t('See every call', 'Lihat setiap panggilan')}</LinkButton>}>
            {g.models.length ? <Table caption={t('Models', 'Model')} rows={g.models} rowKey={(m) => m.model + m.host} columns={[
              { head: t('Model', 'Model'), main: true, cell: (m) => m.model }, { head: t('Sent to', 'Dihantar ke'), cell: (m) => m.host }, { head: t('Used for', 'Digunakan untuk'), cell: (m) => m.purposes.map(purposeName).join(', ') }, { head: t('Calls', 'Panggilan'), num: true, cell: (m) => num(m.calls) }, { head: t('Cost', 'Kos'), num: true, cell: (m) => usd(m.cost_usd) }, { head: t('Last used', 'Terakhir digunakan'), cell: (m) => (m.last_used_at ? dateTime(m.last_used_at) : '-') }]} /> : <p className="muted">{t('No AI has been used yet.', 'AI belum digunakan.')}</p>}
          </Section>
          {g.chains.length > 0 && <Section title={t('Audit logs', 'Log audit')} lead={t('Each entry seals the one before it, so a change anywhere breaks the chain.', 'Setiap catatan memeterai catatan sebelumnya, jadi sebarang perubahan memutuskan rantaian.')}>
            <Table caption={t('Audit logs', 'Log audit')} rows={g.chains} rowKey={(c) => c.department_id ?? 'platform'} columns={[
              { head: t('Log', 'Log'), main: true, cell: (c) => <Link href={'/audit?department=' + (c.department_id ?? 'platform')}>{c.department_id ? c.name : t('Whole system', 'Seluruh sistem')}</Link> }, { head: t('Entries', 'Catatan'), num: true, cell: (c) => num(c.entries) },
              { head: t('State', 'Status'), cell: (c) => (c.valid === null || !c.checked_at ? t('Not checked yet', 'Belum disemak') : c.valid && !isRecent(c.checked_at) ? <span className="tag warn"><Icon name="warning" size={15} />{t('Not checked for over 2 hours', 'Tidak disemak lebih daripada 2 jam')}</span> : c.valid ? <span className="tag good"><Icon name="check" size={15} />{t('Intact', 'Utuh')}</span> : <span className="tag bad"><Icon name="warning" size={15} />{t('Broken', 'Terputus')}</span>) }, { head: t('Checked', 'Disemak'), cell: (c) => (c.checked_at ? dateTime(c.checked_at) : '-') }]} />
          </Section>}
          <Section title={t('Keeping and disposal', 'Penyimpanan dan pelupusan')}>
            <Readings rows={[{ label: t('Past their date', 'Melepasi tarikh'), value: num(g.retention.overdue), means: t('Kept longer than the department allows. An admin decides about each one.', 'Disimpan lebih lama daripada yang dibenarkan jabatan. Pentadbir memutuskan setiap satu.') }, { label: t('Due within 30 days', 'Tiba masa dalam 30 hari'), value: num(g.retention.due_30_days) }, { label: t('On legal hold', 'Dalam pegangan undang-undang'), value: num(g.retention.on_hold), means: t('Cannot be destroyed until the hold is lifted.', 'Tidak boleh dimusnahkan sehingga pegangan ditamatkan.') }]} />
            {g.retention.items.length > 0 && <><Due list={g.retention.items} department={at} /><Cut shown={g.retention.items.length} total={g.retention.overdue + g.retention.due_30_days} /></>}
          </Section>
        </>
      )}</Load>
      <Section title={t('Fingerprint of the signing key', 'Cap jari digital kunci tandatangan')} lead={t('Give this to whoever receives an evidence pack, separately from the pack: with it they can tell that the pack was signed by this Echoes and not by someone else.', 'Berikan ini kepada penerima pakej bukti, berasingan daripada pakej itu: dengannya mereka dapat memastikan pakej itu ditandatangani oleh Echoes ini dan bukan oleh orang lain.')}><SigningKey /><CheckersHint /></Section>
      <Section title={t('Instructions given to the AI', 'Arahan yang diberikan kepada AI')} lead={t('Fixed in this version of Echoes. An AI call that uses one records which.', 'Tetap dalam versi Echoes ini. Panggilan AI yang menggunakannya merekodkan yang mana satu.')}>
        <Load q={prompts}>{(d) => <div className="stack">{d.items.map((p) => <details key={p.id + p.version} className="prompt"><summary><strong>{purposeName(p.purpose)}</strong> <span className="muted">{p.id}, {t('version ', 'versi ')}{p.version}, {p.model}</span></summary><pre lang="en" tabIndex={0}>{p.text}</pre><p className="muted small-text">SHA-256 <Hash value={p.sha256} /></p></details>)}</div>}</Load>
      </Section>
    </div>
  );
}
/** The server keeps titles out of its overview. People who may open the items get them from the list of items; opening each one would be written down as a view. */
function Due({ list, department }: { list: Gov['retention']['items']; department: string }) {
  const t = useT();
  const { me } = useSession();
  const may = hasContentAccess(me);
  const [titles, setTitles] = useState<ReadonlyMap<string, string>>(new Map());
  useEffect(() => {
    if (!may) return;
    const stop = new AbortController(), wanted = new Set(list.map((i) => i.id)), found = new Map<string, string>();
    const read = async () => {
      let cursor: string | null = null;
      for (let n = 0; n < 20 && found.size < wanted.size; n++) {
        const page: Page<ItemSummary> = await get<Page<ItemSummary>>('/items' + qs({ department_id: department, limit: 200, cursor }), stop.signal);
        for (const i of page.items) if (wanted.has(i.id)) found.set(i.id, i.title);
        setTitles(new Map(found));
        cursor = page.next;
        if (!cursor) return;
      }
    };
    read().catch(() => { /* the rows keep their numbers */ });
    return () => stop.abort();
  }, [list, department, may]);
  const name = (i: { id: string }) => titles.get(i.id) ?? t('Item ', 'Item ') + (list.findIndex((x) => x.id === i.id) + 1);
  return <Table caption={t('Items due', 'Item yang tiba masa')} rows={list} rowKey={(i) => i.id} columns={[{ head: t('Item', 'Item'), main: true, cell: (i) => (may ? <Link href={'/items/' + i.id + '?tab=details'}>{name(i)}</Link> : name(i)) }, { head: t('Keep until', 'Simpan hingga'), cell: (i) => date(i.retention_until) }, { head: t('Legal hold', 'Pegangan undang-undang'), cell: (i) => (i.legal_hold ? t('Yes', 'Ya') : t('No', 'Tidak')) }]} />;
}
