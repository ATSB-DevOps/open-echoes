import { useMemo, useState, type ReactNode } from 'react';
import { atLeast, platformRole } from '../lib/access';
import { BASE, del, patch, post } from '../lib/api';
import { ago, date, dateTime, roleName, scopeName } from '../lib/format';
import { groupBy } from '../lib/group';
import { useT } from '../lib/i18n';
import { operations } from '../lib/openapi';
import { invalidate, useAction, useGet } from '../lib/query';
import { useParam } from '../lib/router';
import { useSession } from '../lib/session';
import { KEY_SCOPES, WEBHOOK_EVENTS, type AiSettings, type ApiKey, type Department, type KeyScope, type Page, type Role, type ServiceAccount, type Webhook, type WebhookDelivery, type WebhookEvent, type Workspace } from '../lib/types';
import { useDepartments } from '../ui/ai';
import { StepUp } from '../ui/code';
import { Button, Check, Confirm, Cut, Dialog, Empty, ErrorNote, Form, LinkButton, Load, Notice, PageHead, SelectField, Table, Tabs, TextField, toast } from '../ui/kit';
import { OnceOnly } from '../ui/secret';

export default function Integrations() {
  const t = useT();
  const [tab, setTab] = useParam('tab', 'accounts');
  return (
    <div className="page">
      <PageHead title={t('Integrations', 'Integrasi')} lead={t('Let another system, such as case management, add recordings and fetch transcripts.', 'Benarkan sistem lain, seperti pengurusan kes, menambah rakaman dan mengambil transkrip.')} />
      <Tabs label={t('Integrations', 'Integrasi')} value={tab} onChange={setTab} tabs={[{ id: 'accounts', label: t('Connected systems', 'Sistem yang disambung') }, { id: 'webhooks', label: t('Notices', 'Notis') }, { id: 'api', label: t('For developers', 'Untuk pembangun') }]} />
      <div role="tabpanel" id="tabpanel" aria-labelledby={'tab-' + tab}>{tab === 'webhooks' ? <Webhooks /> : tab === 'api' ? <Reference /> : <Accounts />}</div>
    </div>
  );
}
function useScopeName() {
  const t = useT();
  return (s: KeyScope) => ({ 'items:read': t('See items', 'Melihat item'), 'items:write': t('Add items', 'Menambah item'), 'transcripts:read': t('Read transcripts', 'Membaca transkrip'), 'renditions:write': t('Ask for translations and summaries', 'Meminta terjemahan dan ringkasan'), 'exports:read': t('Make and fetch files', 'Membuat dan mengambil fail'), 'reports:read': t('Read reports', 'Membaca laporan'), 'audit:read': t('Read the audit log', 'Membaca log audit') })[s];
}
function Accounts() {
  const t = useT();
  const { me } = useSession();
  const q = useGet<Page<ServiceAccount>>('/service-accounts');
  const depts = useDepartments(), spaces = useGet<Page<Workspace>>('/workspaces');
  const names = useScopeName();
  const [adding, setAdding] = useState(false);
  const [open, setOpen] = useState<{ kind: 'key' | 'grant' | 'disable'; a: ServiceAccount } | { kind: 'revoke'; a: ServiceAccount; k: ApiKey } | { kind: 'ungrant'; id: string; name: string } | null>(null);
  const [secret, setSecret] = useState<string | null>(null);
  const [now] = useState(() => Date.now());
  const add = <Button kind="primary" icon="plus" onClick={() => setAdding(true)}>{t('Connect a system', 'Sambung sistem')}</Button>;
  const place = (g: ServiceAccount['grants'][number]) => (g.scope === 'platform' ? scopeName('platform') : g.scope === 'department' ? depts.data?.items.find((d) => d.id === g.scope_id)?.name : spaces.data?.items.find((w) => w.id === g.scope_id)?.name) ?? scopeName(g.scope);
  const canGrant = (depts.data?.items ?? []).filter((d) => atLeast(d.my_role, 'admin'));
  const mine = (g: ServiceAccount['grants'][number]) => (g.scope === 'platform' ? atLeast(platformRole(me), 'admin') : canGrant.some((x) => x.id === (g.scope === 'department' ? g.scope_id : spaces.data?.items.find((w) => w.id === g.scope_id)?.department_id)));
  return (
    <Load q={q}>{(d) => (d.items.length ? (
      <div className="stack"><div>{add}</div>{d.items.map((a) => {
        const keys = a.keys.filter((k) => !k.revoked_at);
        return (
          <section key={a.id} className="panel stack" aria-label={a.name}>
            <div className="section-head"><div><h2>{a.name}</h2>{a.description && <p className="muted">{a.description}</p>}</div>{a.disabled && <span className="tag bad">{t('Blocked', 'Disekat')}</span>}</div>
            <div><h3>{t('It can work in', 'Ia boleh bekerja dalam')}</h3>{a.grants.length ? <ul>{a.grants.map((g) => <li key={g.id} className="row">{place(g)}: {roleName(g.role)} {mine(g) && <Button small kind="quiet" onClick={() => setOpen({ kind: 'ungrant', id: g.id, name: place(g) })}>{t('Remove', 'Buang')}<span className="sr"> {place(g)}</span></Button>}</li>)}</ul> : <p className="muted">{t('Nothing yet, so its keys open nothing.', 'Belum ada, jadi kuncinya tidak membuka apa-apa.')}</p>}</div>
            {keys.length > 0 && <Table caption={t('Keys of ', 'Kunci ') + a.name} rows={keys} rowKey={(k) => k.id} columns={[{ head: t('Key', 'Kunci'), main: true, cell: (k) => k.name + ' (ech_' + k.prefix + '...)' }, { head: t('May', 'Boleh'), cell: (k) => k.scopes.map(names).join(', ') }, { head: t('Only from', 'Hanya dari'), cell: (k) => k.allowed_cidrs.join(', ') || t('Anywhere', 'Mana-mana') }, { head: t('Ends', 'Tamat'), cell: (k) => (Date.parse(k.expires_at) < now ? <span className="tag bad">{t('Expired', 'Tamat tempoh')}</span> : date(k.expires_at)) }, { head: t('Last used', 'Terakhir digunakan'), cell: (k) => (k.last_used_at ? ago(k.last_used_at) : t('Never', 'Belum pernah')) }, { head: t('Change', 'Ubah'), cell: (k) => <Button small onClick={() => setOpen({ kind: 'revoke', a, k })}>{t('Cancel key', 'Batalkan kunci')}<span className="sr"> {k.name}</span></Button> }]} />}
            {!a.grants.every(mine) && <p className="hint">{t('Only an admin of the department it works in can make keys for it.', 'Hanya pentadbir jabatan tempat ia bekerja boleh membuat kunci untuknya.')}</p>}
            <div className="actions"><Button small icon="key" disabled={a.disabled || !a.grants.every(mine)} onClick={() => setOpen({ kind: 'key', a })}>{t('Make a key', 'Buat kunci')}</Button>{canGrant.length > 0 && <Button small onClick={() => setOpen({ kind: 'grant', a })}>{t('Give access', 'Beri akses')}</Button>}<Button small onClick={() => setOpen({ kind: 'disable', a })}>{a.disabled ? t('Unblock', 'Buka sekatan') : t('Block', 'Sekat')}</Button></div>
          </section>
        );
      })}
        {open?.kind === 'key' && <NewKey a={open.a} onClose={() => setOpen(null)} onKey={setSecret} />}
        {open?.kind === 'grant' && <GiveAccess a={open.a} places={canGrant} onClose={() => setOpen(null)} />}
        {open?.kind === 'disable' && <Confirm title={(open.a.disabled ? t('Unblock ', 'Buka sekatan ') : t('Block ', 'Sekat ')) + open.a.name} action={open.a.disabled ? t('Unblock', 'Buka sekatan') : t('Block', 'Sekat')} danger={!open.a.disabled} onClose={() => setOpen(null)} onDone={async () => { await patch('/service-accounts/' + open.a.id, { disabled: !open.a.disabled }); invalidate('/service-accounts'); }}><p>{open.a.disabled ? t('Its keys work again.', 'Kuncinya berfungsi semula.') : t('All its keys stop working at once.', 'Semua kuncinya berhenti berfungsi serta-merta.')}</p></Confirm>}
        {open?.kind === 'revoke' && <Confirm title={t('Cancel this key', 'Batalkan kunci ini')} action={t('Cancel the key', 'Batalkan kunci')} danger onClose={() => setOpen(null)} onDone={async () => { await del('/service-accounts/' + open.a.id + '/keys/' + open.k.id); invalidate('/service-accounts'); }}><p>{t('The system that uses it is cut off at once.', 'Sistem yang menggunakannya terputus serta-merta.')}</p></Confirm>}
        {open?.kind === 'ungrant' && <Confirm title={t('Remove access to ', 'Buang akses kepada ') + open.name} action={t('Remove', 'Buang')} danger onClose={() => setOpen(null)} onDone={async () => { await del('/grants/' + open.id); invalidate('/service-accounts', '/grants'); }} />}
        {secret && <OnceOnly title={t('The new key', 'Kunci baharu')} value={secret} copy={t('Copy key', 'Salin kunci')} onClose={() => setSecret(null)}><p>{t('Put it in the other system. Do not send it by email or chat.', 'Masukkan ke dalam sistem lain itu. Jangan hantar melalui e-mel atau sembang.')}</p></OnceOnly>}
        {adding && <NewAccount onClose={() => setAdding(false)} />}</div>
    ) : <><Empty title={t('No system is connected', 'Tiada sistem disambung')} action={add}>{t('A connected system has its own access and keys, and everything it does is in the audit log.', 'Sistem yang disambung mempunyai akses dan kuncinya sendiri, dan semua yang dilakukannya ada dalam log audit.')}</Empty>{adding && <NewAccount onClose={() => setAdding(false)} />}</>)}</Load>
  );
}
function NewAccount({ onClose }: { onClose: () => void }) {
  const t = useT();
  const [name, setName] = useState(''), [description, setDescription] = useState('');
  const save = useAction(async () => { await post('/service-accounts', { name: name.trim(), description: description.trim() }); invalidate('/service-accounts'); onClose(); });
  return <Dialog title={t('Connect a system', 'Sambung sistem')} onClose={onClose}><Form busy={save.busy} onSubmit={(e) => { e.preventDefault(); void save.run(); }}><TextField label={t('Name of the system', 'Nama sistem')} required value={name} onChange={(e) => setName(e.target.value)} /><TextField label={t('What it is for', 'Kegunaannya')} value={description} onChange={(e) => setDescription(e.target.value)} /><ErrorNote error={save.error} /><div className="dialog-actions"><Button onClick={onClose}>{t('Cancel', 'Batal')}</Button><Button type="submit" kind="primary" busy={save.busy}>{t('Add', 'Tambah')}</Button></div></Form></Dialog>;
}
function NewKey({ a, onClose, onKey }: { a: ServiceAccount; onClose: () => void; onKey: (k: string) => void }) {
  const t = useT();
  const names = useScopeName();
  const [name, setName] = useState(''), [days, setDays] = useState('90'), [cidrs, setCidrs] = useState('');
  const [scopes, setScopes] = useState<KeyScope[]>(['items:read']);
  const [ask, setAsk] = useState(false);
  if (ask) return <StepUp title={t('Make a key', 'Buat kunci')} action={t('Make the key', 'Buat kunci')} held onClose={onClose} onProof={async (step_up) => { const list = cidrs.split(/[\s,]+/).filter(Boolean); const r = await post<{ key: string }>('/service-accounts/' + a.id + '/keys', { name: name.trim(), expires_days: Number(days), scopes, ...(list.length ? { allowed_cidrs: list } : {}), step_up }); invalidate('/service-accounts'); onKey(r.key); }} />;
  return (
    <Dialog title={t('Make a key for ', 'Buat kunci untuk ') + a.name} onClose={onClose}>
      <form onSubmit={(e) => { e.preventDefault(); setAsk(true); }}>
        <TextField label={t('Name of the key', 'Nama kunci')} required value={name} onChange={(e) => setName(e.target.value)} />
        <fieldset className="plain-set"><legend>{t('What it may do', 'Apa yang boleh dilakukannya')}</legend><div className="pick">{KEY_SCOPES.map((s) => <Check key={s} label={names(s)} checked={scopes.includes(s)} onChange={(e) => setScopes(e.target.checked ? [...scopes, s] : scopes.filter((x) => x !== s))} />)}</div></fieldset>
        <SelectField label={t('Works for', 'Sah selama')} value={days} onChange={(e) => setDays(e.target.value)}>{[30, 90, 180, 365].map((d) => <option key={d} value={d}>{d} {t('days', 'hari')}</option>)}</SelectField>
        <TextField label={t('Only from these addresses (optional)', 'Hanya dari alamat ini (pilihan)')} hint={t('For example 10.1.2.0/24', 'Contohnya 10.1.2.0/24')} value={cidrs} onChange={(e) => setCidrs(e.target.value)} />
        <div className="dialog-actions"><Button onClick={onClose}>{t('Cancel', 'Batal')}</Button><Button type="submit" kind="primary" disabled={!scopes.length}>{t('Continue', 'Teruskan')}</Button></div>
      </form>
    </Dialog>
  );
}
function GiveAccess({ a, places, onClose }: { a: ServiceAccount; places: Department[]; onClose: () => void }) {
  const t = useT();
  const [dept, setDept] = useState(places[0]!.id), [role, setRole] = useState<Role>('viewer');
  const save = useAction(async () => { await post('/grants', { user_id: a.id, scope: 'department', scope_id: dept, role }); invalidate('/service-accounts', '/grants'); onClose(); });
  return <Dialog title={t('Give access to ', 'Beri akses kepada ') + a.name} onClose={onClose}><Form busy={save.busy} onSubmit={(e) => { e.preventDefault(); void save.run(); }}><SelectField label={t('Department', 'Jabatan')} value={dept} onChange={(e) => setDept(e.target.value)}>{places.map((d) => <option key={d.id} value={d.id}>{d.name}</option>)}</SelectField><SelectField label={t('Role', 'Peranan')} value={role} onChange={(e) => setRole(e.target.value as Role)}><option value="viewer">{roleName('viewer')}: {t('reads', 'membaca')}</option><option value="operator">{roleName('operator')}: {t('also adds', 'juga menambah')}</option></SelectField><ErrorNote error={save.error} /><div className="dialog-actions"><Button onClick={onClose}>{t('Cancel', 'Batal')}</Button><Button type="submit" kind="primary" busy={save.busy}>{t('Give access', 'Beri akses')}</Button></div></Form></Dialog>;
}

function useEventName() {
  const t = useT();
  return (e: WebhookEvent | 'test') => ({ 'item.needs_review': t('An item is ready to check', 'Item sedia untuk disemak'), 'batch.finished': t('A batch of files is finished', 'Satu kelompok fail selesai'), 'item.certified': t('An item is certified', 'Item disahkan'), 'item.failed': t('An item failed', 'Item gagal'), 'statement.locked': t('A statement is locked', 'Pernyataan dikunci'), 'export.ready': t('A file is ready', 'Fail sedia'), test: t('Test', 'Ujian') })[e];
}
function Webhooks() {
  const t = useT();
  const { me } = useSession();
  const names = useEventName();
  const plat = platformRole(me);
  const settings = useGet<AiSettings>(plat ? '/settings/ai' : null);
  const q = useGet<Page<Webhook>>('/webhooks');
  const depts = useDepartments();
  const mine = (depts.data?.items ?? []).filter((d) => atLeast(d.my_role, 'admin'));
  const [f, setF] = useState({ department_id: '', url: '', events: ['item.needs_review'] as WebhookEvent[] });
  const [drop, setDrop] = useState<Webhook | null>(null), [look, setLook] = useState<Webhook | null>(null), [secret, setSecret] = useState<string | null>(null);
  const dept = f.department_id || mine[0]?.id;
  const add = useAction(async () => { const w = await post<Webhook & { secret: string }>('/webhooks', { ...f, department_id: dept, url: f.url.trim() }); setSecret(w.secret); setF({ ...f, url: '' }); invalidate('/webhooks'); });
  const test = useAction(async (w: Webhook) => { await post('/webhooks/' + w.id + '/test'); toast(t('Test sent. See its deliveries.', 'Ujian dihantar. Lihat penghantarannya.')); invalidate('/webhooks'); });
  return (
    <div className="stack-l wide-l">
      {settings.data && !settings.data.webhooks_enabled && <Notice>{t('Notices are off for the whole system. An administrator can allow them in Settings.', 'Notis dimatikan bagi seluruh sistem. Pentadbir boleh membenarkannya di Tetapan.')}</Notice>}
      <Load q={q}>{(d) => (d.items.length ? <Table caption={t('Notices', 'Notis')} rows={d.items} rowKey={(w) => w.id} columns={[{ head: t('Sent to', 'Dihantar ke'), main: true, cell: (w) => w.url }, { head: t('Department', 'Jabatan'), cell: (w) => depts.data?.items.find((x) => x.id === w.department_id)?.name }, { head: t('When', 'Bila'), cell: (w) => w.events.map(names).join(', ') }, { head: t('Last one', 'Yang terakhir'), cell: (w) => (w.last_delivery ? <span className={'tag ' + (w.last_delivery.ok ? 'good' : 'bad')}>{w.last_delivery.ok ? t('Arrived ', 'Sampai ') : t('Failed ', 'Gagal ')}{ago(w.last_delivery.at)}</span> : t('None yet', 'Belum ada')) },
        { head: t('Change', 'Ubah'), cell: (w) => <span className="actions"><Button small busy={test.busy} onClick={() => void test.run(w)}>{t('Test', 'Uji')}</Button><Button small onClick={() => setLook(w)}>{t('Deliveries', 'Penghantaran')}</Button><Button small onClick={() => setDrop(w)}>{t('Remove', 'Buang')}</Button></span> }]} /> : <p className="muted">{t('No notices are sent.', 'Tiada notis dihantar.')}</p>)}</Load>
      <ErrorNote error={test.error} />
      {dept && <Form busy={add.busy} className="panel form" onSubmit={(e) => { e.preventDefault(); void add.run(); }}>
        <h2>{t('Add a notice', 'Tambah notis')}</h2>
        <TextField label={t('Address', 'Alamat')} type="url" required placeholder="https://" value={f.url} onChange={(e) => setF({ ...f, url: e.target.value })} />
        {mine.length > 1 && <SelectField label={t('Department', 'Jabatan')} value={dept} onChange={(e) => setF({ ...f, department_id: e.target.value })}>{mine.map((d) => <option key={d.id} value={d.id}>{d.name}</option>)}</SelectField>}
        <fieldset className="plain-set"><legend>{t('Tell it when', 'Maklumkan apabila')}</legend><div className="pick">{WEBHOOK_EVENTS.map((e) => <Check key={e} label={names(e)} checked={f.events.includes(e)} onChange={(x) => setF({ ...f, events: x.target.checked ? [...f.events, e] : f.events.filter((y) => y !== e) })} />)}</div></fieldset>
        <ErrorNote error={add.error} /><div className="form-actions"><Button type="submit" kind="primary" busy={add.busy} disabled={!f.events.length}>{t('Add', 'Tambah')}</Button></div>
      </Form>}
      {drop && <Confirm title={t('Remove this notice', 'Buang notis ini')} action={t('Remove', 'Buang')} danger onClose={() => setDrop(null)} onDone={async () => { await del('/webhooks/' + drop.id); invalidate('/webhooks'); }}><p>{drop.url}</p></Confirm>}
      {secret && <OnceOnly title={t('Key for checking the notices', 'Kunci untuk menyemak notis')} value={secret} copy={t('Copy the key', 'Salin kunci')} onClose={() => setSecret(null)}><p>{t('Give this to whoever runs the other system. With it, that system can check that a notice really comes from Echoes.', 'Berikan ini kepada pengurus sistem yang satu lagi. Dengannya, sistem itu boleh menyemak bahawa notis memang datang daripada Echoes.')}</p></OnceOnly>}
      {look && <Deliveries w={look} onClose={() => setLook(null)} />}
    </div>
  );
}
function Deliveries({ w, onClose }: { w: Webhook; onClose: () => void }) {
  const t = useT();
  const names = useEventName();
  const q = useGet<Page<WebhookDelivery>>('/webhooks/' + w.id + '/deliveries');
  return <Dialog title={t('Deliveries', 'Penghantaran')} onClose={onClose} wide><Load q={q}>{(d) => (d.items.length ? <><Table caption={t('Deliveries', 'Penghantaran')} rows={d.items} rowKey={(x) => x.id} columns={[{ head: t('Event', 'Peristiwa'), main: true, cell: (x) => names(x.event) }, { head: t('When', 'Bila'), cell: (x) => dateTime(x.at) }, { head: t('Try', 'Cubaan'), num: true, cell: (x) => x.attempt }, { head: t('Result', 'Hasil'), cell: (x) => (x.ok ? t('Arrived', 'Sampai') : (x.error === 'The webhook was removed.' ? t(x.error, 'Notis ini telah dibuang.') : x.error) ?? t('Failed', 'Gagal')) + (x.status_code ? ' (' + x.status_code + ')' : '') }]} /><Cut shown={d.items.length} total={d.total} newest /></> : <p>{t('None yet.', 'Belum ada.')}</p>)}</Load></Dialog>;
}
function Reference() {
  const t = useT();
  const { status } = useSession();
  const q = useGet<Record<string, unknown>>('/openapi.json');
  const [find, setFind] = useState('');
  return (
    <Load q={q}>{(doc) => <Ops doc={doc} find={find} head={(
      <>
        <p>{t('Send the key with every call. The reference below is made from the running server, so it fits this version. It is in English.', 'Hantar kunci dengan setiap panggilan. Rujukan di bawah dibuat daripada pelayan yang sedang berjalan, jadi ia sepadan dengan versi ini. Ia dalam bahasa Inggeris.')}</p>
        <pre lang="en" tabIndex={0}>{'GET ' + status.public_url + '/api/v1/items\nAuthorization: Bearer ech_...'}</pre>
        <div className="row"><TextField label={t('Find', 'Cari')} type="search" value={find} onChange={(e) => setFind(e.target.value)} /><LinkButton icon="download" download href={BASE + '/openapi.json'}>openapi.json</LinkButton></div>
      </>)} />}</Load>
  );
}
function Ops({ doc, find, head }: { doc: Record<string, unknown>; find: string; head: ReactNode }) {
  const t = useT();
  const all = useMemo(() => operations(doc), [doc]);
  const f = find.trim().toLowerCase();
  const groups = groupBy(all.filter((o) => !f || (o.path + ' ' + o.summary + ' ' + o.group).toLowerCase().includes(f)), (o) => o.group);
  return (
    <div className="panel stack ref-api">{head}
      {[...groups].map(([g, ops]) => <section key={g} lang="en"><h2>{g}</h2>{ops.map((o) => <details key={o.id}><summary><span className="method">{o.method}</span><span className="path">{o.path}</span><span className="muted">{o.summary}</span></summary><div className="stack">
        {o.text && <p>{o.text}</p>}
        {o.params.length > 0 && <ul>{o.params.map((p) => <li key={p.where + p.name}><strong>{p.name}</strong> <span className="muted">({p.where}{p.required ? ', required' : ''})</span> {p.text}</li>)}</ul>}
        {o.body && <><p><strong>Body</strong></p><pre tabIndex={0}>{o.body}</pre></>}
        {o.answers.map((a) => <div key={a.code}><p><strong>{a.code}</strong></p><pre tabIndex={0}>{a.text}</pre></div>)}</div></details>)}</section>)}
      {!groups.size && <p>{t('Nothing matches.', 'Tiada yang sepadan.')}</p>}
    </div>
  );
}
