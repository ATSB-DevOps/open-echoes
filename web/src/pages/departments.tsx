import { MaskRules } from "../ui/masks";
import { useState } from 'react';
import { atLeast, platformRole } from '../lib/access';
import { patch, post } from '../lib/api';
import { classificationName } from '../lib/format';
import { useT } from '../lib/i18n';
import { invalidate, useAction } from '../lib/query';
import { useParam } from '../lib/router';
import { useSession } from '../lib/session';
import { CLASSIFICATIONS, type Classification, type Department } from '../lib/types';
import { useDepartments } from '../ui/ai';
import { NoAdmin } from '../ui/noadmin';
import { AreaField, Button, Check, Dialog, Empty, ErrorNote, Form, Load, Notice, PageHead, SelectField, TextField, toast } from '../ui/kit';

export default function Departments() {
  const t = useT();
  const { me } = useSession();
  const plat = platformRole(me);
  const q = useDepartments();
  const [open, setOpen] = useParam('open');
  const [adding, setAdding] = useState(false);
  const add = atLeast(plat, 'admin') && <Button kind="primary" icon="plus" onClick={() => setAdding(true)}>{t('Add a department', 'Tambah jabatan')}</Button>;
  return (
    <div className="page">
      <PageHead title={t('Departments', 'Jabatan')} lead={t('Each department has its own encryption key, its own rules and its own audit log.', 'Setiap jabatan mempunyai kunci penyulitan, peraturan dan log auditnya sendiri.')} actions={add} />
      <Load q={q}>{(d) => {
        const list = d.items.filter((x) => plat || x.my_role);
        return list.length ? <div className="stack">{list.map((x) => (
          <details key={x.id} className="prompt" open={open === x.id || list.length === 1} onToggle={(e) => { if (e.currentTarget.open) setOpen(x.id); else if (open === x.id) setOpen(''); }}><summary><strong>{x.name}</strong> <span className="muted">{x.settings.ai_enabled ? t('Outside AI up to ', 'AI luar sehingga ') + classificationName(x.settings.max_ai_classification).toLocaleLowerCase() + t(', own network up to ', ', rangkaian sendiri sehingga ') + classificationName(x.settings.max_local_ai_classification ?? 'internal').toLocaleLowerCase() : t('AI off', 'AI dimatikan')}</span></summary>
            {plat && x.admin_state !== 'ok' && <div className="no-admin-row"><NoAdmin d={x} /></div>}
            <Rules d={x} canEdit={atLeast(x.my_role, 'admin') || atLeast(plat, 'admin')} /></details>
        ))}</div> : <Empty title={t('No departments yet', 'Belum ada jabatan')} action={add || undefined} />;
      }}</Load>
      {adding && <Add onClose={() => setAdding(false)} onAdded={setOpen} />}
    </div>
  );
}
function Add({ onClose, onAdded }: { onClose: () => void; onAdded: (id: string) => void }) {
  const t = useT();
  const [name, setName] = useState('');
  const save = useAction(async () => { const d = await post<Department>('/departments', { name: name.trim() }); invalidate('/departments'); onClose(); onAdded(d.id); });
  return (
    <Dialog title={t('Add a department', 'Tambah jabatan')} onClose={onClose}>
      <Form busy={save.busy} onSubmit={(e) => { e.preventDefault(); void save.run(); }}><TextField label={t('Name', 'Nama')} required value={name} onChange={(e) => setName(e.target.value)} /><ErrorNote error={save.error} />
        <div className="dialog-actions"><Button onClick={onClose}>{t('Cancel', 'Batal')}</Button><Button type="submit" kind="primary" busy={save.busy}>{t('Add', 'Tambah')}</Button></div></Form>
    </Dialog>
  );
}
function Rules({ d, canEdit }: { d: Department; canEdit: boolean }) {
  const t = useT();
  const [name, setName] = useState(d.name);
  const [s, setS] = useState(d.settings);
  const [hosts, setHosts] = useState(d.settings.url_import_hosts.join('\n'));
  const save = useAction(async () => { await patch('/departments/' + d.id, { name: name.trim(), settings: { ...s, url_import_hosts: hosts.split(/[\s,]+/).filter(Boolean) } }); invalidate('/departments'); toast(t('Rules saved', 'Peraturan disimpan')); });
  const whole = (v: string) => (v.trim() === '' ? null : Number(v));
  return (
    <Form className="form rules" onSubmit={(e) => { e.preventDefault(); void save.run(); }}>
      <fieldset disabled={!canEdit} className="plain-set form">
        <TextField label={t('Name', 'Nama')} required value={name} onChange={(e) => setName(e.target.value)} />
        <Check label={t('Use AI in this department', 'Guna AI dalam jabatan ini')} hint={t('When off, material can be stored but not transcribed or translated.', 'Apabila dimatikan, bahan boleh disimpan tetapi tidak ditranskripsi atau diterjemah.')} checked={s.ai_enabled} onChange={(e) => setS({ ...s, ai_enabled: e.target.checked })} />
        <SelectField label={t('Level already chosen for new material', 'Tahap yang dipilih awal untuk bahan baharu')} hint={t('With none, the person who adds something has to choose.', 'Jika tiada, orang yang menambah bahan perlu memilih.')} value={s.default_classification ?? ''} onChange={(e) => setS({ ...s, default_classification: (e.target.value || null) as Classification | null })}><option value="">{t('None', 'Tiada')}</option>{CLASSIFICATIONS.map((c) => <option key={c} value={c}>{classificationName(c)}</option>)}</SelectField>
        {s.ai_enabled && <SelectField label={t('Most sensitive material outside AI may process', 'Bahan paling sensitif yang boleh diproses AI luar')} value={s.max_ai_classification} onChange={(e) => setS({ ...s, max_ai_classification: e.target.value as Classification })}>{CLASSIFICATIONS.map((c) => <option key={c} value={c}>{classificationName(c)}</option>)}</SelectField>}
        {s.ai_enabled && <SelectField label={t('Most sensitive material AI on our own network may process', 'Bahan paling sensitif yang boleh diproses AI di rangkaian sendiri')} value={s.max_local_ai_classification ?? 'internal'} onChange={(e) => setS({ ...s, max_local_ai_classification: e.target.value as Classification })}>{CLASSIFICATIONS.map((c) => <option key={c} value={c}>{classificationName(c)}</option>)}</SelectField>}
        {s.ai_enabled && (s.max_ai_classification === 'confidential' || s.max_ai_classification === 'restricted') && <Notice tone="warn">{t('Material this sensitive may go to Google or another outside endpoint. Make sure your policy allows it.', 'Bahan sesensitif ini boleh dihantar kepada Google atau pelayan luar lain. Pastikan dasar anda membenarkannya.')}</Notice>}
        {d.my_role === "admin" && <MaskRules key={d.id} id={d.id} />}
        <Check label={t("Mask names and numbers before sending text to AI", "Samarkan nama dan nombor sebelum menghantar teks kepada AI")} hint={t("Sound, scans, pictures and the vocabulary sent with sound are sent unchanged. Some values may be missed.", "Audio, imbasan, gambar dan kosa kata bersama audio dihantar tanpa perubahan. Sesetengah nilai mungkin terlepas.")} disabled={d.my_role !== 'admin'} checked={s.mask_before_ai ?? true} onChange={(e) => setS({ ...s, mask_before_ai: e.target.checked })} />
        <Check label={t('Describe pictures automatically', 'Huraikan gambar secara automatik')} hint={t('Up to one more Google call per picture.', 'Sehingga satu panggilan Google tambahan bagi setiap gambar.')} checked={s.describe_pictures ?? true} onChange={(e) => setS({ ...s, describe_pictures: e.target.checked })} />
        <SelectField label={t('Picture description language', 'Bahasa huraian gambar')} value={s.picture_language ?? 'en'} onChange={(e) => setS({ ...s, picture_language: e.target.value === 'ms' ? 'ms' : 'en' })}><option value="en">English</option><option value="ms">Bahasa Melayu</option></SelectField>
        {s.ai_enabled && <Check label={t('Second model checks every recording', 'Model kedua menyemak setiap rakaman')} hint={t('Costs about twice as much. Marks words the two hear differently.', 'Kos kira-kira dua kali ganda. Menandakan perkataan yang didengar berbeza.')} checked={s.second_opinion} onChange={(e) => setS({ ...s, second_opinion: e.target.checked })} />}
        {s.ai_enabled && <TextField label={t('AI cost limit per day, in US dollars', 'Had kos AI sehari, dalam dolar AS')} hint={t('Google and all outside servers share one limit. Local calls are free. Empty means no limit.', 'Google dan semua pelayan luar berkongsi satu had. Panggilan tempatan percuma. Kosong bermakna tiada had.')} type="number" min={0} step="0.01" inputMode="decimal" value={s.daily_cost_cap_usd ?? ''} onChange={(e) => setS({ ...s, daily_cost_cap_usd: whole(e.target.value) })} />}
        <TextField label={t('Keep items for, in days', 'Simpan item selama, dalam hari')} hint={t('After this they are listed as due for disposal. Empty means no date.', 'Selepas ini ia disenaraikan untuk pelupusan. Kosong bermakna tiada tarikh.')} type="number" min={1} step={1} inputMode="numeric" value={s.retention_days ?? ''} onChange={(e) => setS({ ...s, retention_days: whole(e.target.value) })} />
        <Check label={t('Allow people to certify their own edits', 'Benarkan orang mengesahkan suntingan sendiri')} hint={t('Off is safer: a second person then checks every transcript.', 'Dimatikan lebih selamat: orang kedua menyemak setiap transkrip.')} checked={s.allow_self_certify} onChange={(e) => setS({ ...s, allow_self_certify: e.target.checked })} />
        <AreaField label={t('Websites pages may be fetched from', 'Laman web yang boleh diambil')} hint={t('One per line, for example www.sc.com.my. Empty means none.', 'Satu setiap baris, contohnya www.sc.com.my. Kosong bermakna tiada.')} rows={3} value={hosts} onChange={(e) => setHosts(e.target.value)} />
      </fieldset>
      <ErrorNote error={save.error} />
      {canEdit && <div className="form-actions"><Button type="submit" kind="primary" busy={save.busy}>{t('Save the rules', 'Simpan peraturan')}</Button></div>}
    </Form>
  );
}
