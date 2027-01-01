import { Masks } from "../../ui/masks";
import { useState, type ReactNode } from 'react';
import { ApiError, patch, post, put } from '../../lib/api';
import { atLeast, given } from '../../lib/access';
import { classificationName, date, dateTime, dayOf, endOfDay, languageName } from '../../lib/format';
import { useT } from '../../lib/i18n';
import { invalidate, useAction, useGet } from '../../lib/query';
import { Link } from '../../lib/router';
import { differText } from '../../lib/differs';
import { useSave } from '../../lib/typed';
import { CLASSIFICATIONS, type Classification, type Grant, type Item, type ItemOptions, type Offer, type Page } from '../../lib/types';
import { AiNotice, blocked, useVerdict } from '../../ui/ai';
import { StepUp } from '../../ui/code';
import { AreaField, Button, Check, ClassBadge, Confirm, Dialog, ErrorNote, Facts, Form, Load, MoreTyped, Notice, Section, SelectField, TextField, toast, useAgreed } from '../../ui/kit';
import { ExportJob, useExport } from '../../ui/export';
import { LanguagePick } from '../../ui/languages';
import { NotSaved } from '../../ui/leave';
import { DeviceReport } from './capture';
import { SettledWarnings } from './warnings';

type Open = 'edit' | 'access' | 'hold' | 'retention' | 'again' | 'reopen' | 'dispose' | null;

export function Details({ item, unsaved }: { item: Item; /** Something typed on this page is not saved. */ unsaved: boolean }) {
  const t = useT();
  const [open, setOpen] = useState<Open>(null);
  const [now] = useState(Date.now);
  const admin = atLeast(item.my_role, 'admin'), operator = atLeast(item.my_role, 'operator');
  const certificate = useExport(item.id), gonePaper = item.disposal;
  const kept = item.retention_until !== null && Date.parse(item.retention_until) > now;
  const gone = item.status === 'disposed', close = () => setOpen(null);
  const refresh = () => invalidate('/items');
  const act = (what: Open, label: string, danger = false) => <Button small kind={danger ? 'danger' : 'plain'} onClick={() => setOpen(what)}>{label}</Button>;
  const rows: [string, ReactNode, ReactNode][] = [
    [t('Title', 'Tajuk'), item.title, operator && !gone && act('edit', t('Change', 'Ubah'))],
    [t('Classification', 'Pengelasan'), <ClassBadge key="c" c={item.classification} />, operator && !gone && act('edit', t('Change', 'Ubah'))],
    [t('Who can open it', 'Siapa boleh membukanya'), item.restricted ? (item.acl.length ? item.acl.map((p) => p.display_name).join(', ') + t(', and case admins', ', dan pentadbir kes') : t('Case admins only', 'Pentadbir kes sahaja')) : t('Everyone with access to this case or project', 'Semua yang ada akses kepada kes atau projek ini'), admin && !gone && act('access', t('Change', 'Ubah'))],
    [t('Legal hold', 'Pegangan undang-undang'), item.legal_hold ? t('On: cannot be disposed of', 'Aktif: tidak boleh dilupuskan') : t('Off', 'Tidak aktif'), admin && !gone && act('hold', item.legal_hold ? t('Lift hold', 'Tamatkan pegangan') : t('Place hold', 'Kenakan pegangan'))],
    [t('Keep until', 'Simpan hingga'), item.retention_until ? date(item.retention_until) : t('No date set', 'Tiada tarikh'), admin && !gone && act('retention', t('Change', 'Ubah'))],
    [t('Languages', 'Bahasa'), item.languages_detected.map(languageName).join(', ') || '-', null],
  ];
  if (item.batch_id) rows.push([t('Came with', 'Datang bersama'), <Link key="b" href={'/batches/' + item.batch_id}>{t('a batch of files', 'satu kelompok fail')}</Link>, null]);
  if (item.certified_at && item.certified_by) rows.push([t('Certified', 'Disahkan'), item.certified_by.name + ', ' + dateTime(item.certified_at), admin && act('reopen', t('Reopen', 'Buka semula'))]);
  return (
    <div className="stack-l">
      <dl className="settings-list panel">{rows.map(([k, v, a]) => <div key={k}><dt>{k}</dt><dd>{v}</dd><dd className="act">{a}</dd></div>)}</dl>
      {gone && operator && <Section title={t('Certificate of disposal', 'Sijil pelupusan')} lead={t('A signed page that says what was destroyed, when, by whom and why.', 'Halaman bertandatangan yang menyatakan apa yang dimusnahkan, bila, oleh siapa dan sebabnya.')}>
        {gonePaper && !gonePaper.valid && <div data-testid="disposal-differs"><Notice tone="danger" title={t('The records of this disposal contradict each other', 'Rekod pelupusan ini bercanggah')}><p>{t('No certificate is made until this has been looked into. Tell your administrator.', 'Tiada sijil dibuat sehingga perkara ini disiasat. Maklumkan pentadbir anda.')}</p><ul className="pack-check">{gonePaper.problems.map((x, i) => <li key={i}>{differText(x)}</li>)}</ul></Notice></div>}
        {gonePaper && !gonePaper.files_removed && <div data-testid="files-waiting"><Notice tone="warn" title={t('The files are not all removed yet', 'Fail belum semuanya dibuang')}>{t('Their key is destroyed, so nobody can read them. The files themselves go at one of the next clean-ups; the certificate says how it stands when it is made.', 'Kuncinya telah dimusnahkan, jadi tiada sesiapa boleh membacanya. Fail itu sendiri akan dibuang semasa pembersihan berikutnya; sijil menyatakan keadaannya semasa dibuat.')}</Notice></div>}
        {gonePaper && !gonePaper.valid ? null : certificate.jobId ? <ExportJob id={certificate.jobId} again={certificate.again} busy={certificate.make.busy} /> : <div><Button kind="primary" icon="download" busy={certificate.make.busy} onClick={() => void certificate.make.run('disposal_certificate')}>{t('Make the certificate', 'Buat sijil')}</Button></div>}
        <ErrorNote error={certificate.make.error} />
      </Section>}
      {!gone && <Masks key={item.id + item.transcript_version} item={item} />}
      <DeviceReport item={item} />
      <SettledWarnings list={item.warnings} />
      {operator && !gone && item.status !== 'certified' && <Section title={t('Process again', 'Proses semula')} lead={t('Use this if the languages were wrong. Edits made to the current text are kept in its history, and the new text replaces it.', 'Guna ini jika bahasanya salah. Suntingan pada teks semasa disimpan dalam sejarahnya, dan teks baharu menggantikannya.')}><div>{act('again', t('Process again', 'Proses semula'))}</div></Section>}
      {admin && !gone && <Section title={t('Dispose of this item', 'Lupuskan item ini')} lead={item.legal_hold ? t('A legal hold is in place, so this cannot be disposed of.', 'Pegangan undang-undang dikenakan, jadi item ini tidak boleh dilupuskan.') : kept ? t('This must be kept until ' + date(item.retention_until!) + '. If that date is wrong, change it above first.', 'Item ini mesti disimpan hingga ' + date(item.retention_until!) + '. Jika tarikh itu salah, ubahnya di atas dahulu.') : t('Destroys the file, the text and everything made from them. The audit trail stays, and you get a certificate of disposal.', 'Memusnahkan fail, teks dan semua yang dibuat daripadanya. Jejak audit kekal, dan anda mendapat sijil pelupusan.')}>{!item.legal_hold && !kept && <div>{act('dispose', t('Dispose', 'Lupuskan'), true)}</div>}</Section>}

      {open === 'edit' && <EditDialog item={item} onClose={close} />}
      {open === 'access' && <AccessDialog item={item} onClose={close} />}
      {open === 'again' && <AgainDialog item={item} unsaved={unsaved} onClose={close} />}
      {open === 'retention' && <RetentionDialog item={item} onClose={close} />}
      {open === 'hold' && <Confirm title={item.legal_hold ? t('Lift the legal hold', 'Tamatkan pegangan undang-undang') : t('Place a legal hold', 'Kenakan pegangan undang-undang')} action={item.legal_hold ? t('Lift hold', 'Tamatkan pegangan') : t('Place hold', 'Kenakan pegangan')} onClose={close} to={JSON.stringify([item.legal_hold, item.retention_until, item.title])}
        reason={{ label: t('Reason', 'Sebab'), min: 5 }} onDone={async (reason) => { await patch('/items/' + item.id, { legal_hold: !item.legal_hold, reason }); refresh(); }}><p>{t('While a hold is on, nobody can dispose of the item, whatever its retention date.', 'Semasa pegangan aktif, tiada sesiapa boleh melupuskan item ini, walau apa pun tarikh simpanannya.')}</p></Confirm>}
      {open === 'reopen' && <Confirm title={t('Reopen for changes', 'Buka semula untuk perubahan')} action={t('Reopen', 'Buka semula')} to={JSON.stringify([item.status, item.certification?.id])} onClose={close} reason={{ label: t('Reason', 'Sebab'), min: 5 }} onDone={async (reason) => { try { await post('/items/' + item.id + '/reopen', { reason, expected_certification_id: item.certification?.id }); } finally { refresh(); } }}><p>{t('The certification is withdrawn. It must be certified again after the change.', 'Pengesahan ditarik balik. Ia perlu disahkan semula selepas perubahan.')}</p></Confirm>}
      {open === 'dispose' && <DisposeDialog item={item} unsaved={unsaved} onClose={close} />}
    </div>
  );
}

function EditDialog({ item, onClose }: { item: Item; onClose: () => void }) {
  const t = useT();
  // What nobody touched here follows the item, so that saving never puts back what somebody else has changed meanwhile.
  const [ownTitle, setTitle] = useState<string | null>(null), title = ownTitle ?? item.title;
  const [ownC, setC] = useState<Classification | null>(null), c = ownC ?? item.classification;
  const [reason, setReason] = useState('');
  // Only an admin may lower it.
  const allowed = CLASSIFICATIONS.filter((_, i) => atLeast(item.my_role, 'admin') || i >= CLASSIFICATIONS.indexOf(item.classification));
  const lower = CLASSIFICATIONS.indexOf(c) < CLASSIFICATIONS.indexOf(item.classification);
  const certified = item.status === 'certified';
  // Only what was changed is sent: a certified item takes a new level but refuses a title.
  const change = { ...(title.trim() !== item.title && !certified ? { title: title.trim() } : {}), ...(c !== item.classification ? { classification: c } : {}), ...(lower ? { reason: reason.trim() } : {}) };
  const save = useSave({ title, c, reason }, async () => { if (Object.keys(change).length) await patch('/items/' + item.id, change); invalidate('/items'); toast(t('Saved', 'Disimpan')); }, onClose);
  return (
    <Dialog title={t('Title and classification', 'Tajuk dan pengelasan')} onClose={onClose}>
      <Form onSubmit={(e) => { e.preventDefault(); void save.run(); }}>
        <TextField label={t('Title', 'Tajuk')} required disabled={certified} {...(certified ? { hint: t('The title is part of what was certified. Reopen the item to change it.', 'Tajuk ini sebahagian daripada apa yang disahkan. Buka semula item untuk mengubahnya.') } : {})} value={title} onChange={(e) => setTitle(e.target.value)} />
        <SelectField label={t('Classification', 'Pengelasan')} value={c} onChange={(e) => setC(e.target.value as Classification)}>{allowed.map((x) => <option key={x} value={x}>{classificationName(x)}</option>)}</SelectField>
        {lower && <AreaField label={t('Why is it being lowered?', 'Mengapa ia direndahkan?')} hint={t('Kept in the audit log.', 'Disimpan dalam log audit.')} required value={reason} onChange={(e) => setReason(e.target.value)} />}
        <ErrorNote error={save.error} /><MoreTyped on={save.more} />
        <div className="dialog-actions"><Button onClick={onClose}>{t('Cancel', 'Batal')}</Button><Button type="submit" kind="primary" busy={save.busy} disabled={lower && !reason.trim()}>{t('Save', 'Simpan')}</Button></div>
      </Form>
    </Dialog>
  );
}
function AccessDialog({ item, onClose }: { item: Item; onClose: () => void }) {
  const t = useT();
  const a = useGet<Page<Grant | Offer>>('/grants?scope=department&id=' + item.department_id), b = useGet<Page<Grant | Offer>>('/grants?scope=workspace&id=' + item.workspace_id);
  const [only, setOnly] = useState(item.restricted);
  const [ids, setIds] = useState(() => new Set(item.acl.map((p) => p.id)));
  const known = new Map<string, { id: string; display_name: string; email: string | null }>(item.acl.map((p) => [p.id, { ...p, email: null }]));
  for (const g of given([...(a.data?.items ?? []), ...(b.data?.items ?? [])])) known.set(g.user.id, g.user);
  const people = [...known.values()].sort((x, y) => x.display_name.localeCompare(y.display_name));
  const save = useAction(async () => {
    if (only) await put('/items/' + item.id + '/acl', { user_ids: [...ids] });
    if (only !== item.restricted) await patch('/items/' + item.id, { restricted: only });
    invalidate('/items'); toast(t('Access saved', 'Akses disimpan')); onClose();
  });
  return (
    <Dialog title={t('Who can open this item', 'Siapa boleh membuka item ini')} onClose={onClose}>
      <Form busy={save.busy} onSubmit={(e) => { e.preventDefault(); void save.run(); }}>
        <Check label={t('Only the people named here', 'Hanya orang yang dinamakan di sini')} hint={t('Admins of this case can open it too.', 'Pentadbir kes ini juga boleh membukanya.')} checked={only} onChange={(e) => setOnly(e.target.checked)} />
        {only && <Load q={b}>{() => <fieldset className="pick"><legend className="sr">{t('People', 'Orang')}</legend>{people.map((p) => <Check key={p.id} label={p.display_name} hint={p.email} checked={ids.has(p.id)} onChange={(e) => { const n = new Set(ids); if (e.target.checked) n.add(p.id); else n.delete(p.id); setIds(n); }} />)}</fieldset>}</Load>}
        <ErrorNote error={save.error} />
        <div className="dialog-actions"><Button onClick={onClose}>{t('Cancel', 'Batal')}</Button><Button type="submit" kind="primary" busy={save.busy}>{t('Save access', 'Simpan akses')}</Button></div>
      </Form>
    </Dialog>
  );
}
function RetentionDialog({ item, onClose }: { item: Item; onClose: () => void }) {
  const t = useT();
  const [day, setDay] = useState(item.retention_until ? dayOf(Date.parse(item.retention_until)) : '');
  const [reason, setReason] = useState('');
  const save = useAction(async () => { await patch('/items/' + item.id, { retention_until: day ? endOfDay(day) : null, reason }); invalidate('/items'); onClose(); });
  return (
    <Dialog title={t('Keep until', 'Simpan hingga')} onClose={onClose}>
      <Form busy={save.busy} onSubmit={(e) => { e.preventDefault(); void save.run(); }}>
        <TextField label={t('Date', 'Tarikh')} hint={t('After this date the item appears as due for disposal. Nothing is destroyed by itself.', 'Selepas tarikh ini item dipaparkan sebagai sedia untuk dilupuskan. Tiada apa-apa dimusnahkan dengan sendirinya.')} type="date" value={day} onChange={(e) => setDay(e.target.value)} />
        <TextField label={t('Reason', 'Sebab')} required value={reason} onChange={(e) => setReason(e.target.value)} />
        <ErrorNote error={save.error} />
        <div className="dialog-actions"><Button onClick={onClose}>{t('Cancel', 'Batal')}</Button><Button type="submit" kind="primary" busy={save.busy}>{t('Save', 'Simpan')}</Button></div>
      </Form>
    </Dialog>
  );
}
function AgainDialog({ item, unsaved, onClose }: { item: Item; unsaved: boolean; onClose: () => void }) {
  const t = useT();
  const verdict = useVerdict(item.department_id, item.classification);
  const [langs, setLangs] = useState(item.language_hints);
  const [o, setO] = useState<ItemOptions>(item.options);
  const run = useAction(async () => { await post('/items/' + item.id + '/reprocess', { options: { ...o, language_hints: langs } }); invalidate('/items'); onClose(); });
  return (
    <Dialog title={t('Process again', 'Proses semula')} onClose={onClose}>
      <Form busy={run.busy} onSubmit={(e) => { e.preventDefault(); void run.run(); }}>
        <NotSaved on={unsaved}>{t('The new text replaces the passages it belongs to. Close this and save it first, or go on: your words then stay at the top of this page until you drop them or leave it.', 'Teks baharu menggantikan petikannya. Tutup ini dan simpan dahulu, atau teruskan: teks anda kemudian kekal di bahagian atas halaman ini sehingga anda membuangnya atau meninggalkan halaman.')}</NotSaved>
        <LanguagePick value={langs} onChange={setLangs} />
        <Check label={t('Have a second model check the first', 'Minta model kedua menyemak yang pertama')} hint={t('Costs about twice as much. Words they hear differently are marked.', 'Kos kira-kira dua kali ganda. Perkataan yang didengar berbeza ditandakan.')} checked={o.second_opinion} onChange={(e) => setO({ ...o, second_opinion: e.target.checked })} />
        <AiNotice verdict={verdict} c={item.classification} what={t('This item', 'Item ini')} />
        <ErrorNote error={run.error} />
        <div className="dialog-actions"><Button onClick={onClose}>{t('Cancel', 'Batal')}</Button><Button type="submit" kind="primary" busy={run.busy} disabled={blocked(verdict)}>{t('Process again', 'Proses semula')}</Button></div>
      </Form>
    </Dialog>
  );
}
function DisposeDialog({ item, unsaved, onClose }: { item: Item; unsaved: boolean; onClose: () => void }) {
  const t = useT();
  const [reason, setReason] = useState('');
  // What the first step showed. When it is no longer so, the second step goes back to the first.
  const sure = useAgreed(JSON.stringify([item.title, item.statements.length, item.retention_until, item.legal_hold, item.transcript_version, item.status, item.state, unsaved]));
  if (sure.yes) {
    return <StepUp title={t('Dispose of this item', 'Lupuskan item ini')} action={t('Destroy it for good', 'Musnahkan selamanya')} danger held onClose={onClose} onProof={async (step_up) => { try { await post('/items/' + item.id + '/dispose', { reason: reason.trim(), step_up, expected_state: item.state }); } catch (e) { if (e instanceof ApiError && e.code === 'seen_changed') invalidate('/items/' + item.id); throw e; } invalidate('/items'); }}><Notice tone="danger">{t('This cannot be undone by anyone.', 'Ini tidak boleh dibatalkan oleh sesiapa.')}</Notice></StepUp>;
  }
  return (
    <Dialog title={t('Dispose of this item', 'Lupuskan item ini')} onClose={onClose} held={!!reason.trim()}>
      <form data-agree="dispose" onSubmit={(e) => { e.preventDefault(); sure.set(true); }}>
        {sure.gone && <div data-testid="agree-again"><Notice tone="warn" live title={t('This changed while it was open', 'Ini berubah semasa ia terbuka')}>{t('Nothing was destroyed. Read it again before you go on.', 'Tiada apa-apa dimusnahkan. Baca semula sebelum meneruskan.')}</Notice></div>}
        <NotSaved on={unsaved}>{t('It cannot be saved after this.', 'Ia tidak boleh disimpan selepas ini.')}</NotSaved>
        <Facts rows={[[t('Title', 'Tajuk'), item.title], [t('Statements', 'Pernyataan'), String(item.statements.length)], [t('Keep until', 'Simpan hingga'), item.retention_until ? date(item.retention_until) : t('No date set', 'Tiada tarikh')]]} />
        <AreaField label={t('Reason', 'Sebab')} hint={t('At least 10 characters. It is kept in the audit log and on the certificate.', 'Sekurang-kurangnya 10 aksara. Ia disimpan dalam log audit dan pada sijil.')} required value={reason} onChange={(e) => setReason(e.target.value)} />
        <div className="dialog-actions"><Button onClick={onClose}>{t('Cancel', 'Batal')}</Button><Button type="submit" kind="danger" disabled={reason.trim().length < 10}>{t('Continue', 'Teruskan')}</Button></div>
      </form>
    </Dialog>
  );
}
