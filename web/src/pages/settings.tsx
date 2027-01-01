import { useState } from 'react';
import { atLeast, platformRole } from '../lib/access';
import { del, patch, post } from '../lib/api';
import { dateTime, roleName, scopeName } from '../lib/format';
import { useT } from '../lib/i18n';
import { invalidate, useAction, useGet } from '../lib/query';
import { useSession } from '../lib/session';
import type { AiSettings, AiTest, Endpoint, TextPurpose, Egress, MailSettings, OidcRule, Page, Role, Scope, SignInSettings } from '../lib/types';
import { Protection } from '../ui/masks';
import { useDepartments } from '../ui/ai';
import { StepUp } from '../ui/code';
import { Icon } from '../ui/icons';
import { Agree, useAgreed, AreaField, Button, Check, Choice, Dialog, ErrorNote, Facts, Form, LinkButton, Load, Notice, PageHead, Section, SelectField, Table, TextField, toast } from '../ui/kit';

export default function Settings() {
  const t = useT();
  const { me, status } = useSession();
  const canEdit = atLeast(platformRole(me), 'admin');
  return (
    <div className="page">
      <PageHead title={t('Settings', 'Tetapan')} lead={t('For the whole system. Each department sets its own rules under Departments.', 'Untuk seluruh sistem. Setiap jabatan menetapkan peraturannya sendiri di Jabatan.')} actions={<LinkButton icon="help" href="/docs">{t('Documentation', 'Dokumentasi')}</LinkButton>} />
      <Leaves />
      <Ai canEdit={canEdit} />
      <Mail canEdit={canEdit} />
      <SignIn canEdit={canEdit} />
      <Hooks canEdit={canEdit} />
      {status.oidc_enabled && <Rules canEdit={canEdit} />}
      <Section title={t('This installation', 'Pemasangan ini')}><div className="panel"><Facts rows={[[t('Organisation', 'Organisasi'), me.organisation], [t('Address', 'Alamat'), status.public_url], [t('Version', 'Versi'), status.version], [t('Single sign-on', 'Log masuk tunggal'), status.oidc_enabled ? t('On. It is set up in the server configuration.', 'Aktif. Ia disediakan dalam konfigurasi pelayan.') : t('Off. It is set up in the server configuration.', 'Tidak aktif. Ia disediakan dalam konfigurasi pelayan.')]]} /></div></Section>
    </div>
  );
}
function Leaves() {
  const t = useT();
  const q = useGet<Egress>('/settings/egress');
  const what = { ai: t('Material processed with AI', 'Bahan yang diproses dengan AI'), mail: t('Sign-in codes and notices, never content', 'Kod log masuk dan notis, bukan kandungan'), webhook: t('Item numbers and states, never content', 'Nombor dan status item, bukan kandungan'), web_import: t('Requests for web pages; only their addresses are sent', 'Permintaan laman web; hanya alamatnya dihantar'), sign_in: t('Sign-in with your organisation, never content', 'Log masuk melalui organisasi anda, bukan kandungan') };
  return (
    <Section title={t('What leaves this server', 'Apa yang keluar dari pelayan ini')} lead={t('Echoes talks to these addresses and no others.', 'Echoes berhubung dengan alamat ini sahaja dan tiada yang lain.')}>
      <Protection />
      <Load q={q}>{(d) => (d.items.length ? <Table caption={t('What leaves this server', 'Apa yang keluar dari pelayan ini')} rows={d.items} rowKey={(e) => e.kind + e.host} columns={[
        { head: t('Address', 'Alamat'), main: true, cell: (e) => e.host }, { head: t('What goes there', 'Apa yang dihantar'), cell: (e) => what[e.kind] }, { head: t('Departments', 'Jabatan'), cell: (e) => (e.departments.length ? e.departments.join(', ') : t('All', 'Semua')) },
        { head: t('Now', 'Sekarang'), cell: (e) => (e.enabled ? <span className="tag warn"><Icon name="cloud" size={15} />{t('On', 'Aktif')}</span> : <span className="tag"><Icon name="lock" size={15} />{t('Off', 'Tidak aktif')}</span>) }]} /> : <p className="row"><Icon name="lock" />{t('Echoes sends nothing to other servers now.', 'Echoes tidak menghantar apa-apa kepada pelayan lain sekarang.')}</p>)}</Load>
    </Section>
  );
}
function useSource() {
  const t = useT();
  return (s: 'environment' | 'settings' | null) => (s === 'environment' ? t('from the server configuration', 'daripada konfigurasi pelayan') : s === 'settings' ? t('saved here', 'disimpan di sini') : '');
}
function Ai({ canEdit }: { canEdit: boolean }) {
  const q = useGet<AiSettings>('/settings/ai');
  return <Load q={q}>{(a) => <><AiForm key={a.last4 + a.tier + String(a.enabled)} a={a} canEdit={canEdit} />{canEdit && <TextEndpoints key={JSON.stringify(a.endpoints)} initial={a.endpoints ?? []} />}</>}</Load>;
}
function AiForm({ a, canEdit }: { a: AiSettings; canEdit: boolean }) {
  const t = useT();
  const { status, refresh } = useSession();
  const source = useSource();
  const [enabled, setEnabled] = useState(a.enabled), [tier, setTier] = useState(a.tier), [key, setKey] = useState('');
  const [ask, setAsk] = useState(false);
  const [result, setResult] = useState<AiTest | null>(null);
  const send = async (extra: object) => { await patch('/settings/ai', { enabled, tier, ...extra }); setKey(''); invalidate('/settings'); await refresh(); toast(t('AI settings saved', 'Tetapan AI disimpan')); };
  const save = useAction(async () => { if (key.trim()) setAsk(true); else await send({}); });
  const test = useAction(async () => setResult(await post<AiTest>('/settings/ai/test')));
  return (
    <Section title={t('AI from Google', 'AI daripada Google')} lead={t('Speech, second readings, scans and pictures require a Google key. Text uses Google unless assigned below.', 'Pertuturan, bacaan kedua, imbasan dan gambar memerlukan kunci Google. Teks menggunakan Google kecuali ditetapkan di bawah.')}>
      <Form busy={save.busy} held={!!key.trim()} className="panel form" onSubmit={(e) => { e.preventDefault(); void save.run(); }}>
        <fieldset disabled={!canEdit} className="plain-set form">
          <Check label={t('Use AI in this system', 'Guna AI dalam sistem ini')} hint={t('This is the main switch. When off, no content is sent to an AI model.', 'Ini suis utama. Apabila dimatikan, tiada kandungan dihantar kepada model AI.')} checked={enabled} onChange={(e) => setEnabled(e.target.checked)} />
          <TextField label={t('Google key', 'Kunci Google')} type="password" autoComplete="off" spellCheck={false} value={key} onChange={(e) => setKey(e.target.value)} placeholder={a.configured ? t('Unchanged unless you type here', 'Kekal kecuali anda menaip') : ''} hint={a.configured ? <>{a.last4 ? <>{t('In use: ends in ', 'Digunakan: berakhir dengan ')}<strong>{a.last4}</strong></> : t('In use', 'Digunakan')}, {source(a.source)}.</> : t('No key yet.', 'Belum ada kunci.')} />
          <Choice label={t('Kind of key', 'Jenis kunci')} value={tier} onChange={setTier} options={[{ value: 'paid', label: t('Paid', 'Berbayar') }, { value: 'free', label: t('Free', 'Percuma') }]} />
          {tier === 'free' && <Notice tone="warn">{t('Google may learn from what is sent with a free key, so Echoes only sends material marked public.', 'Google mungkin belajar daripada apa yang dihantar dengan kunci percuma, jadi Echoes hanya menghantar bahan bertanda Umum.')}</Notice>}
        </fieldset>
        <ErrorNote error={save.error ?? test.error} />
        {result && <Notice tone={result.ok ? 'good' : 'danger'} live title={result.ok ? t('It works', 'Ia berfungsi') : t('It does not work', 'Ia tidak berfungsi')}>{result.message}{result.ok ? ' (' + (result.latency_ms / 1000).toFixed(1) + ' s)' : ''}</Notice>}
        {canEdit && <div className="form-actions"><Button type="submit" kind="primary" busy={save.busy}>{t('Save AI settings', 'Simpan tetapan AI')}</Button><Button busy={test.busy} disabled={!a.configured} onClick={() => void test.run()}>{t('Test the key', 'Uji kunci')}</Button></div>}
        {!status.ai.is_google && status.ai.configured && <Notice tone="warn">{t('Google requests go to ', 'Permintaan Google pergi ke ')}<strong>{status.ai.provider_host}</strong>{t(', not to Google. This is meant for testing only.', ', bukan Google. Ini hanya untuk ujian.')}</Notice>}
      </Form>
      {ask && <StepUp title={t('Save the new key', 'Simpan kunci baharu')} action={t('Save the key', 'Simpan kunci')} held onClose={() => setAsk(false)} onProof={(step_up) => send({ gemini_api_key: key.trim(), step_up })} />}
    </Section>
  );
}
function Mail({ canEdit }: { canEdit: boolean }) {
  const t = useT();
  const source = useSource();
  const { me } = useSession();
  const q = useGet<MailSettings>('/settings/mail');
  const [edit, setEdit] = useState(false);
  const [to, setTo] = useState(me.user.email);
  const [result, setResult] = useState<{ ok: boolean; message: string } | null>(null);
  const [approve, setApprove] = useState(false);
  const test = useAction(async () => { setResult(await post('/settings/mail/test', { to: to.trim() })); invalidate('/settings/mail'); });
  return (
    <Section title={t('Email', 'E-mel')} lead={t('Used for sign-in codes, invitations and security notices. Never for content.', 'Digunakan untuk kod log masuk, jemputan dan notis keselamatan. Bukan untuk kandungan.')}>
      <Load q={q}>{(m) => (
        <div className="panel form">
          {m.provider === 'none' ? <Notice tone="warn">{t('Email is not set up. People can sign in only with an authenticator app, and invitations must be handed over by you.', 'E-mel belum disediakan. Pengguna hanya boleh log masuk dengan aplikasi pengesah, dan anda perlu menyerahkan jemputan sendiri.')}</Notice>
            : <Facts rows={[[t('Sent through', 'Dihantar melalui'), <>{m.provider === 'postmark' ? 'Postmark' : m.smtp.host + ':' + m.smtp.port} <span className="muted">({source(m.source)})</span></>], [t('Sender', 'Penghantar'), m.from], [t('Last delivered', 'Terakhir dihantar'), m.last_ok_at ? dateTime(m.last_ok_at) : t('Nothing yet', 'Belum ada')]]} />}
          {!m.confirmed && <div data-testid="mail-unconfirmed"><Notice tone="warn" title={t('These settings are not approved yet', 'Tetapan ini belum diluluskan')} actions={m.may_confirm && <Button small kind="primary" onClick={() => setApprove(true)}>{t('Approve', 'Luluskan')}</Button>}>
            {t((m.changed_by?.name ?? 'Someone') + ' changed them' + (m.changed_at ? ' on ' + dateTime(m.changed_at) : '') + '. Email already goes out this way. Until they are approved, whoever resets a password by email has their access to departments paused.', (m.changed_by?.name ?? 'Seseorang') + ' mengubahnya' + (m.changed_at ? ' pada ' + dateTime(m.changed_at) : '') + '. E-mel sudah dihantar dengan cara ini. Sehingga diluluskan, akses jabatan bagi sesiapa yang menetapkan semula kata laluan melalui e-mel akan dijeda.')}
            {!m.may_confirm && <> {t('Another system administrator approves them on this page, or someone runs this on the server: ', 'Pentadbir sistem lain meluluskannya di halaman ini, atau seseorang menjalankan arahan ini pada pelayan: ')}<code>echoes-api confirm-mail-settings</code></>}</Notice></div>}
          {approve && <StepUp title={t('Approve the email settings', 'Luluskan tetapan e-mel')} to={JSON.stringify([m.provider, m.smtp.host, m.smtp.port, m.from, m.changed_at, m.changed_by?.name])} action={t('Approve', 'Luluskan')} onClose={() => setApprove(false)} onProof={async (step_up) => { await post('/settings/mail/confirm', { changed_at: m.changed_at, step_up }); invalidate('/settings', '/alerts'); toast(t('Email settings approved', 'Tetapan e-mel diluluskan')); }}>
            <p>{t('Sign-in codes and reset links go through this server. Approve it only if you know it is the right one.', 'Kod log masuk dan pautan tetapan semula melalui pelayan ini. Luluskan hanya jika anda pasti ia pelayan yang betul.')}</p>
            <Facts rows={[[t('Sent through', 'Dihantar melalui'), m.provider === 'none' ? t('No email', 'Tiada e-mel') : m.provider === 'postmark' ? 'Postmark' : m.smtp.host + ':' + m.smtp.port], [t('Sender', 'Penghantar'), m.from || '-'], [t('Changed by', 'Diubah oleh'), m.changed_by?.name ?? '-']]} /></StepUp>}
          {m.last_error && <Notice tone="danger" title={t('The last email could not be sent', 'E-mel terakhir tidak dapat dihantar')}>{m.last_error}</Notice>}
          {canEdit && <><div><Button onClick={() => setEdit(true)}>{m.provider === 'none' ? t('Set up email', 'Sediakan e-mel') : t('Change', 'Ubah')}</Button></div>
            {m.provider !== 'none' && <Form busy={test.busy} className="form-row" onSubmit={(e) => { e.preventDefault(); void test.run(); }}><TextField label={t('Send a test to', 'Hantar ujian kepada')} type="email" required value={to} onChange={(e) => setTo(e.target.value)} /><div><Button type="submit" busy={test.busy}>{t('Send test email', 'Hantar e-mel ujian')}</Button></div></Form>}</>}
          <ErrorNote error={test.error} />
          {result && <Notice tone={result.ok ? 'good' : 'danger'} live title={result.ok ? t('Sent', 'Dihantar') : t('Not sent', 'Tidak dihantar')}>{result.message}</Notice>}
          {edit && <MailDialog m={m} onClose={() => setEdit(false)} />}
        </div>
      )}</Load>
    </Section>
  );
}
interface MailForm { provider: MailSettings['provider']; from: string; reply_to: string; postmark_token: string; postmark_stream: string; smtp_host: string; smtp_port: string; smtp_security: 'starttls' | 'tls'; smtp_username: string; smtp_password: string; alert_notices: boolean }
function MailDialog({ m, onClose }: { m: MailSettings; onClose: () => void }) {
  const t = useT();
  const { refresh } = useSession();
  const [f, setF] = useState<MailForm>({ provider: m.provider === 'none' ? 'postmark' : m.provider, from: m.from, reply_to: m.reply_to ?? '', postmark_token: '', postmark_stream: m.postmark.stream || 'outbound', smtp_host: m.smtp.host, smtp_port: String(m.smtp.port || 587), smtp_username: m.smtp.username, smtp_password: '', smtp_security: m.smtp.security, alert_notices: m.alert_notices });
  const [ask, setAsk] = useState(false);
  const set = (k: keyof typeof f) => (e: { target: { value: string } }) => setF({ ...f, [k]: e.target.value });
  if (ask) {
    return <StepUp title={t('Save email settings', 'Simpan tetapan e-mel')} held action={t('Save', 'Simpan')} onClose={onClose} onProof={async (step_up) => {
      const common = { provider: f.provider, from: f.from.trim(), reply_to: f.reply_to.trim() || null, alert_notices: f.alert_notices, step_up };
      await patch('/settings/mail', f.provider === 'postmark' ? { ...common, postmark_stream: f.postmark_stream.trim(), ...(f.postmark_token ? { postmark_token: f.postmark_token.trim() } : {}) } : f.provider === 'smtp' ? { ...common, smtp_host: f.smtp_host.trim(), smtp_port: Number(f.smtp_port), smtp_username: f.smtp_username.trim(), smtp_security: f.smtp_security, ...(f.smtp_password ? { smtp_password: f.smtp_password } : {}) } : common);
      invalidate('/settings'); await refresh(); toast(t('Email settings saved. Send a test.', 'Tetapan e-mel disimpan. Hantar ujian.'));
    }} />;
  }
  const keep = t('Unchanged unless you type here', 'Kekal kecuali anda menaip');
  return (
    <Dialog title={t('Email settings', 'Tetapan e-mel')} onClose={onClose}>
      <form onSubmit={(e) => { e.preventDefault(); setAsk(true); }}>
        <Choice label={t('Send through', 'Hantar melalui')} value={f.provider} onChange={(provider) => setF({ ...f, provider })} options={[{ value: 'postmark', label: 'Postmark' }, { value: 'smtp', label: t('Your own mail server (SMTP)', 'Pelayan e-mel sendiri (SMTP)') }, { value: 'none', label: t('No email', 'Tiada e-mel') }]} />
        {f.provider === 'none' && <Notice tone="warn">{t('People who use emailed codes will not be able to sign in.', 'Pengguna kod e-mel tidak akan dapat log masuk.')}</Notice>}
        {f.provider === 'postmark' && <><TextField label={t('Server API token', 'Token API pelayan')} type="password" autoComplete="off" required={!m.postmark.token_set} placeholder={m.postmark.token_set ? keep : ''} value={f.postmark_token} onChange={set('postmark_token')} hint={t('In Postmark: your server, API Tokens.', 'Dalam Postmark: pelayan anda, API Tokens.')} /><TextField label={t('Message stream', 'Aliran mesej')} required value={f.postmark_stream} onChange={set('postmark_stream')} /></>}
        {f.provider === 'smtp' && <><div className="form-row"><TextField label={t('Mail server', 'Pelayan e-mel')} required placeholder="smtp.example.gov.my" value={f.smtp_host} onChange={set('smtp_host')} /><TextField label={t('Port', 'Port')} type="number" min={1} max={65535} required value={f.smtp_port} onChange={set('smtp_port')} /></div>
          <SelectField label={t('Protection', 'Perlindungan')} value={f.smtp_security} onChange={(e) => setF({ ...f, smtp_security: e.target.value as 'starttls' | 'tls', smtp_port: e.target.value === 'tls' ? '465' : '587' })}><option value="starttls">STARTTLS ({t('usually port 587', 'biasanya port 587')})</option><option value="tls">TLS ({t('usually port 465', 'biasanya port 465')})</option></SelectField>
          <TextField label={t('User name', 'Nama pengguna')} autoComplete="off" value={f.smtp_username} onChange={set('smtp_username')} /><TextField label={t('Password', 'Kata laluan')} type="password" autoComplete="new-password" placeholder={m.smtp.password_set ? keep : ''} value={f.smtp_password} onChange={set('smtp_password')} /></>}
        {f.provider !== 'none' && <><TextField label={t('Sender address', 'Alamat penghantar')} required placeholder="Echoes <echoes@example.gov.my>" value={f.from} onChange={set('from')} /><TextField label={t('Replies go to (optional)', 'Balasan dihantar ke (pilihan)')} type="email" value={f.reply_to} onChange={set('reply_to')} />
          <Check label={t('Also email alerts to the people who can act on them', 'Hantar juga amaran melalui e-mel kepada orang yang boleh bertindak')} checked={f.alert_notices} onChange={(e) => setF({ ...f, alert_notices: e.target.checked })} /></>}
        <div className="dialog-actions"><Button onClick={onClose}>{t('Cancel', 'Batal')}</Button><Button type="submit" kind="primary">{t('Continue', 'Teruskan')}</Button></div>
      </form>
    </Dialog>
  );
}
function SignIn({ canEdit }: { canEdit: boolean }) {
  const t = useT();
  const { status } = useSession();
  const q = useGet<SignInSettings>('/settings/sign-in');
  const save = useAction(async (c: Partial<SignInSettings>) => { await patch('/settings/sign-in', c); invalidate('/settings/sign-in'); toast(t('Saved', 'Disimpan')); });
  return (
    <Section title={t('Sign-in', 'Log masuk')}>
      <Load q={q}>{(s) => (
        <div className="panel form">
          {s.platform_admins_with_totp === 0 && <Notice tone="warn" title={t('No system administrator uses an authenticator app', 'Tiada pentadbir sistem menggunakan aplikasi pengesah')}>{t('If email stops working, nobody will be able to sign in to repair it. Switch at least one administrator to an app, under My account.', 'Jika e-mel tergendala, tiada sesiapa boleh log masuk untuk membaikinya. Tukar sekurang-kurangnya seorang pentadbir kepada aplikasi, di Akaun saya.')}</Notice>}
          <Check disabled={!canEdit || save.busy} label={t('System administrators must use an authenticator app', 'Pentadbir sistem mesti menggunakan aplikasi pengesah')} hint={t('Recommended. ', 'Disyorkan. ') + t(s.platform_admins_with_totp + ' of ' + s.platform_admins + ' use one now.', s.platform_admins_with_totp + ' daripada ' + s.platform_admins + ' menggunakannya sekarang.')} checked={s.require_totp_for_platform_admins} onChange={(e) => void save.run({ require_totp_for_platform_admins: e.target.checked })} />
          {status.oidc_enabled && <Check disabled={!canEdit || save.busy} label={t('Passwords only for marked accounts', 'Kata laluan hanya untuk akaun yang ditandakan')} hint={t('Everyone else signs in with single sign-on. Mark accounts under People and access.', 'Yang lain log masuk dengan log masuk tunggal. Tandakan akaun di Pengguna dan akses.')} checked={s.local_login === 'marked_only'} onChange={(e) => void save.run({ local_login: e.target.checked ? 'marked_only' : 'all' })} />}
          <ErrorNote error={save.error} />
        </div>
      )}</Load>
    </Section>
  );
}
function Hooks({ canEdit }: { canEdit: boolean }) {
  const q = useGet<AiSettings>('/settings/ai');
  return <Load q={q}>{(a) => <HooksForm key={a.webhook_hosts.join() + String(a.webhooks_enabled)} a={a} canEdit={canEdit} />}</Load>;
}
function HooksForm({ a, canEdit }: { a: AiSettings; canEdit: boolean }) {
  const t = useT();
  const [on, setOn] = useState(a.webhooks_enabled), [hosts, setHosts] = useState(a.webhook_hosts.join('\n'));
  const save = useAction(async () => { await patch('/settings/ai', { webhooks_enabled: on, webhook_hosts: hosts.split(/[\s,]+/).filter(Boolean) }); invalidate('/settings'); toast(t('Saved', 'Disimpan')); });
  return (
    <Section title={t('Notices to other systems', 'Notis kepada sistem lain')} lead={t('Echoes can tell another system that an item is ready. Only its number and state are sent.', 'Echoes boleh memberitahu sistem lain bahawa item telah sedia. Hanya nombor dan statusnya dihantar.')}>
      <Form busy={save.busy} className="panel form" onSubmit={(e) => { e.preventDefault(); void save.run(); }}>
        <fieldset disabled={!canEdit} className="plain-set form">
          <Check label={t('Allow notices', 'Benarkan notis')} checked={on} onChange={(e) => setOn(e.target.checked)} />
          {on && <AreaField label={t('Allowed addresses', 'Alamat yang dibenarkan')} hint={t('One host name per line, for example cases.example.gov.my.', 'Satu nama hos setiap baris, contohnya kes.example.gov.my.')} rows={3} value={hosts} onChange={(e) => setHosts(e.target.value)} />}
        </fieldset>
        <ErrorNote error={save.error} />
        {canEdit && <div className="form-actions"><Button type="submit" busy={save.busy}>{t('Save', 'Simpan')}</Button></div>}
      </Form>
    </Section>
  );
}
function Rules({ canEdit }: { canEdit: boolean }) {
  const t = useT();
  const q = useGet<Page<OidcRule>>('/oidc-rules');
  const depts = useDepartments();
  const [group, setGroup] = useState(''), [where, setWhere] = useState('platform'), [role, setRole] = useState<Role>('viewer');
  const add = useAction(async () => { const scope: Scope = where === 'platform' ? 'platform' : 'department'; await post('/oidc-rules', { group: group.trim(), scope, scope_id: scope === 'platform' ? null : where, role }); setGroup(''); invalidate('/oidc-rules'); });
  const drop = useAction(async (id: string) => { await del('/oidc-rules/' + id); invalidate('/oidc-rules'); });
  return (
    <Section title={t('Access from single sign-on groups', 'Akses daripada kumpulan log masuk tunggal')} lead={t('People in a group get this access when they sign in, and lose it when they leave the group.', 'Orang dalam kumpulan mendapat akses ini semasa log masuk, dan kehilangannya apabila keluar daripada kumpulan.')}>
      <Load q={q}>{(d) => (d.items.length ? <Table caption={t('Rules', 'Peraturan')} rows={d.items} rowKey={(r) => r.id} columns={[{ head: t('Group', 'Kumpulan'), main: true, cell: (r) => r.group }, { head: t('Access to', 'Akses kepada'), cell: (r) => (r.scope === 'platform' ? scopeName('platform') : depts.data?.items.find((x) => x.id === r.scope_id)?.name ?? scopeName(r.scope)) }, { head: t('Role', 'Peranan'), cell: (r) => roleName(r.role) }, { head: t('State', 'Status'), cell: (r) => (r.state === 'pending' ? <span className="tag warn">{t('Waiting for the department', 'Menunggu jabatan')}</span> : t('In use', 'Digunakan')) }, { head: t('Change', 'Ubah'), cell: (r) => canEdit && <Button small busy={drop.busy} onClick={() => void drop.run(r.id)}>{t('Remove', 'Buang')}<span className="sr"> {r.group}</span></Button> }]} /> : <p className="muted">{t('No rules yet.', 'Belum ada peraturan.')}</p>)}</Load>
      {canEdit && <Form busy={add.busy} className="form-row" onSubmit={(e) => { e.preventDefault(); void add.run(); }}><TextField label={t('Group name', 'Nama kumpulan')} required value={group} onChange={(e) => setGroup(e.target.value)} /><SelectField label={t('Access to', 'Akses kepada')} value={where} onChange={(e) => setWhere(e.target.value)}><option value="platform">{scopeName('platform')}</option>{depts.data?.items.map((d) => <option key={d.id} value={d.id}>{d.name}</option>)}</SelectField><SelectField label={t('Role', 'Peranan')} value={role} onChange={(e) => setRole(e.target.value as Role)}>{(['viewer', 'operator', 'admin'] as Role[]).map((r) => <option key={r} value={r}>{roleName(r)}</option>)}</SelectField><div><Button type="submit" busy={add.busy}>{t('Add', 'Tambah')}</Button></div></Form>}
      {canEdit && where !== 'platform' && <p className="hint">{t('This lets nobody in until an admin of the department approves it.', 'Ini tidak membenarkan sesiapa masuk sehingga pentadbir jabatan meluluskannya.')}</p>}
      <ErrorNote error={add.error ?? drop.error} />
    </Section>
  );
}

function TextEndpoints({ initial }: { initial: Endpoint[] }) {
  const t = useT();
  const { refresh } = useSession();
  const [rows, setRows] = useState(initial);
  const [ask, setAsk] = useState(false);
  const [result, setResult] = useState<AiTest | null>(null);
  const test = useAction(async (name: string) => setResult(await post<AiTest>('/settings/ai/test?endpoint=' + encodeURIComponent(name))));
  const jobs: [TextPurpose, string][] = [['translate', t('Translation', 'Terjemahan')], ['summary', t('Summary', 'Ringkasan')], ['extract', t('Extraction', 'Pengekstrakan')], ['statement_draft', t('Statement draft', 'Draf pernyataan')]];
  const change = (i: number, patch: Partial<Endpoint>) => setRows(rows.map((e, n) => n === i ? { ...e, ...patch } : e));
  return <Section title={t('Text AI', 'AI teks')} lead={t('OpenAI-compatible servers. Save before testing. Changes can stop queued jobs.', 'Pelayan serasi OpenAI. Simpan sebelum menguji. Perubahan boleh menghentikan kerja dalam giliran.')}>
    <div className="panel form">
      {rows.map((e, i) => <fieldset key={i} className="form">
        <legend>{t('Server ', 'Pelayan ') + (i + 1)}</legend>
        <TextField label={t('Name', 'Nama')} value={e.name} onChange={(v) => change(i, { name: v.target.value, confirmed: false, has_key: false, api_key: '' })} />
        <TextField label={t('Base URL without /v1', 'URL asas tanpa /v1')} value={e.url} onChange={(v) => change(i, { url: v.target.value, confirmed: false, has_key: false, api_key: '' })} />
        <TextField label={t('Model', 'Model')} value={e.model} onChange={(v) => change(i, { model: v.target.value, confirmed: false })} />
        <TextField label={t('Optional API key', 'Kunci API pilihan')} type="password" autoComplete="new-password" value={e.api_key ?? ''} hint={t('Changing the URL or name removes the saved key.', 'Menukar URL atau nama membuang kunci tersimpan.')} onChange={(v) => change(i, { api_key: v.target.value })} />
        {e.has_key && <Button onClick={() => change(i, { api_key: '', has_key: false })}>{t('Remove saved key', 'Buang kunci tersimpan')}</Button>}
        <Check label={t('Our own network', 'Rangkaian sendiri')} checked={e.local} onChange={(v) => change(i, { local: v.target.checked, confirmed: false })} />
        {e.local ? <LocalConfirmation endpoint={e} onChange={(confirmed) => change(i, { confirmed })} /> : <>
          <Notice tone="warn">{t('Material will leave the organisation. Check your policy and the provider’s retention rules.', 'Bahan akan dihantar ke luar organisasi. Semak dasar anda dan peraturan penyimpanan penyedia.')}</Notice>
          <TextField label={t('USD per million tokens, input and output', 'USD setiap sejuta token, input dan output')} type="number" step="any" value={e.usd_per_million ?? ''} onChange={(v) => change(i, { usd_per_million: v.target.valueAsNumber })} />
        </>}
        <div className="form-actions">
          <Button onClick={() => setRows(rows.filter((_, n) => n !== i))}>{t('Remove', 'Buang')}</Button>
          <Button disabled={JSON.stringify(rows) !== JSON.stringify(initial)} busy={test.busy} onClick={() => void test.run(e.name)}>{t('Test', 'Uji')}</Button>
        </div>
      </fieldset>)}
      <Button onClick={() => setRows([...rows, { name: '', model: '', url: '', local: true, confirmed: false, purposes: [], usd_per_million: null }])}>{t('Add endpoint', 'Tambah pelayan')}</Button>
      {jobs.map(([job, label]) => <SelectField key={job} label={label} value={rows.findIndex((e) => e.purposes.includes(job))} onChange={(v) => setRows(rows.map((e, i) => ({ ...e, purposes: [...e.purposes.filter((p) => p !== job), ...(i === Number(v.target.value) ? [job] : [])] })))}>
        <option value={-1}>Google</option>{rows.map((e, i) => <option key={i} value={i}>{e.name || i + 1}</option>)}
      </SelectField>)}
      <ErrorNote error={test.error} />
      {result && <Notice live tone={result.ok ? 'good' : 'danger'}>{result.message}</Notice>}
      <Button kind="primary" onClick={() => setAsk(true)}>{t('Save text AI settings', 'Simpan tetapan AI teks')}</Button>
    </div>
    {ask && <StepUp held title={t('Save text AI settings', 'Simpan tetapan AI teks')} action={t('Save', 'Simpan')} onClose={() => setAsk(false)} onProof={async (step_up) => {
      await patch('/settings/ai', { endpoints: rows, step_up });
      setAsk(false); setRows(initial); invalidate('/settings'); await refresh();
    }} />}
  </Section>;
}

function LocalConfirmation({ endpoint, onChange }: { endpoint: Endpoint; onChange: (confirmed: boolean) => void }) {
  const t = useT();
  const sure = useAgreed(JSON.stringify([endpoint.name, endpoint.url, endpoint.model]));
  return <Agree name="local-ai" label={t('I confirm this server runs its models itself', 'Saya mengesahkan pelayan ini menjalankan modelnya sendiri')} hint={t('Required for restricted material. Block outbound internet access.', 'Wajib untuk bahan terhad. Sekat akses internet keluar.')} agreed={{ ...sure, yes: endpoint.confirmed, set: (on) => { sure.set(on); onChange(on); } }} />;
}
