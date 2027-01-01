import { useState } from 'react';
import { post } from '../lib/api';
import { dateTime } from '../lib/format';
import { useT } from '../lib/i18n';
import { invalidate, useGet } from '../lib/query';
import { useSession } from '../lib/session';
import type { BreakGlass, Page } from '../lib/types';
import { useDepartments } from '../ui/ai';
import { StepUp } from '../ui/code';
import { AreaField, Button, Cut, ErrorNote, Form, Load, Loading, Notice, PageHead, Section, SelectField, Table } from '../ui/kit';

export default function Emergency() {
  const t = useT();
  const { me, refresh } = useSession();
  const depts = useDepartments();
  const q = useGet<Page<BreakGlass>>('/break-glass');
  const [dept, setDept] = useState(''), [reason, setReason] = useState(''), [minutes, setMinutes] = useState('30');
  const [ask, setAsk] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const [now] = useState(() => Date.now());
  const again = async () => { invalidate('/break-glass', '/departments', '/workspaces', '/items'); await refresh(); };
  if (!depts.data) return <Loading />;
  const live = (b: BreakGlass) => !b.ended_at && Date.parse(b.expires_at) > now;
  return (
    <div className="page">
      <PageHead title={t('Emergency access', 'Akses kecemasan')} lead={t('System administrators cannot open what departments store. In an emergency you can, for a short time, and everyone concerned will know.', 'Pentadbir sistem tidak boleh membuka apa yang disimpan jabatan. Dalam kecemasan anda boleh, untuk masa yang singkat, dan semua yang berkenaan akan mengetahuinya.')} />
      <Form held={!!(reason.trim() || dept)} className="panel form" onSubmit={(e) => { e.preventDefault(); setAsk(true); }}>
        <SelectField label={t('Department', 'Jabatan')} required value={dept} onChange={(e) => setDept(e.target.value)}><option value="">{t('Choose', 'Pilih')}</option>{depts.data.items.map((d) => <option key={d.id} value={d.id}>{d.name}</option>)}</SelectField>
        <AreaField label={t('What is the emergency?', 'Apakah kecemasannya?')} hint={t('At least 20 characters. The department admins and the audit log see this.', 'Sekurang-kurangnya 20 aksara. Pentadbir jabatan dan log audit akan melihatnya.')} required minLength={20} value={reason} onChange={(e) => setReason(e.target.value)} />
        <SelectField label={t('For how long', 'Untuk berapa lama')} value={minutes} onChange={(e) => setMinutes(e.target.value)}>{[15, 30, 60].map((m) => <option key={m} value={m}>{m} {t('minutes', 'minit')}</option>)}</SelectField>
        <div className="form-actions"><Button type="submit" kind="danger" icon="key" disabled={!dept || reason.trim().length < 20}>{t('Open emergency access', 'Buka akses kecemasan')}</Button></div>
      </Form>
      <ErrorNote error={error} />
      <Section title={t('Every time it was used', 'Setiap kali ia digunakan')}>
        <Load q={q}>{(d) => (d.items.length ? <><Table caption={t('Emergency access', 'Akses kecemasan')} rows={d.items} rowKey={(b) => b.id} columns={[
          { head: t('Department', 'Jabatan'), main: true, cell: (b) => b.department_name }, { head: t('Who', 'Siapa'), cell: (b) => b.user.name }, { head: t('Reason', 'Sebab'), cell: (b) => b.reason }, { head: t('Opened', 'Dibuka'), cell: (b) => dateTime(b.started_at) },
          { head: t('Ended', 'Ditamatkan'), cell: (b) => (live(b) ? (b.user.id === me.user.id ? <Button small onClick={() => void post('/break-glass/' + b.id + '/end').then(again).catch(setError)}>{t('End it now', 'Tamatkan sekarang')}</Button> : <span className="tag bad">{t('Open until ', 'Terbuka hingga ')}{dateTime(b.expires_at)}</span>) : dateTime(b.ended_at ?? b.expires_at)) }]} /><Cut shown={d.items.length} total={d.total} newest /></> : <p className="muted">{t('It has never been used.', 'Ia belum pernah digunakan.')}</p>)}</Load>
      </Section>
      {ask && <StepUp title={t('Open emergency access', 'Buka akses kecemasan')} action={t('Open it', 'Buka')} danger onClose={() => setAsk(false)} onProof={async (step_up) => { await post('/break-glass', { department_id: dept, reason: reason.trim(), minutes: Number(minutes), step_up }); setReason(''); setDept(''); await again(); }}>
        <Notice tone="danger">{t('A red strip stays on your screen while it is open. Every item you open is recorded.', 'Jalur merah kekal pada skrin anda selagi ia terbuka. Setiap item yang anda buka direkodkan.')}</Notice></StepUp>}
    </div>
  );
}
