import { useFilter } from '../lib/useFind';
import { useState } from 'react';
import { atLeast, platformRole } from '../lib/access';
import { del, patch, post } from '../lib/api';
import { ago, roleName } from '../lib/format';
import { useT } from '../lib/i18n';
import { invalidate, useAction, useGet } from '../lib/query';
import { useParam } from '../lib/router';
import { useSession } from '../lib/session';
import type { Department, OidcRule, Page, Role, User } from '../lib/types';
import { useDepartments } from '../ui/ai';
import { GrantTable, SeenLink, Unverified, useRoleHelp } from '../ui/grants';
import { Button, Confirm, Dialog, Empty, ErrorNote, Form, Load, Loading, PageHead, Section, SelectField, Table, TextField, toast } from '../ui/kit';
import { Restorations } from '../ui/restore';
import { NoAdmin } from '../ui/noadmin';
import { OnceOnly } from '../ui/secret';

const searchable = (x: User) => x.display_name + ' ' + (x.email ?? '');

export default function People() {
  const t = useT();
  const { me } = useSession();
  const plat = platformRole(me);
  const depts = useDepartments();
  const [asked, setAsked] = useParam('access');
  if (!depts.data) return <Loading />;
  const mine = depts.data.items.filter((d) => atLeast(d.my_role, 'admin') || plat);
  const at = asked || (plat ? 'platform' : mine[0]?.id ?? '');
  const dept = mine.find((d) => d.id === at);
  // Running the system gives no say in who sees a department's material.
  const canEdit = at === 'platform' ? atLeast(plat, 'admin') : atLeast(dept?.my_role, 'admin');
  return (
    <div className="page">
      <PageHead title={t('People and access', 'Pengguna dan akses')} />
      <Restorations />
      {plat && <Accounts admin={atLeast(plat, 'admin')} />}
      <Section title={t('Who has access to what', 'Siapa ada akses kepada apa')} lead={t('Access to a department opens everything in it, except sealed cases. To give access to one case, open the case.', 'Akses kepada jabatan membuka semua di dalamnya, kecuali kes yang dimeterai. Untuk memberi akses kepada satu kes, buka kes itu.')}>
        {at ? <><div className="filters"><SelectField label={t('Access to', 'Akses kepada')} value={at} onChange={(e) => setAsked(e.target.value)}>{plat && <option value="platform">{t('Running the system (no content)', 'Mengurus sistem (tanpa kandungan)')}</option>}{mine.map((d) => <option key={d.id} value={d.id}>{d.name}</option>)}</SelectField></div>
          {dept && plat && <NoAdmin key={'n' + at} d={dept} />}
          {dept && !canEdit && dept.admin_state === 'ok' && <p className="muted">{t('Only the admins of this department give or remove access to it.', 'Hanya pentadbir jabatan ini memberi atau membuang akses kepadanya.')}</p>}
          <GrantTable key={at} scope={at === 'platform' ? 'platform' : 'department'} id={at === 'platform' ? null : at} canEdit={canEdit} /></> : <Empty title={t('No department is yours to manage', 'Tiada jabatan untuk anda uruskan')} />}
      </Section>
      {mine.some((d) => atLeast(d.my_role, 'admin')) && <GroupRules departments={mine.filter((d) => atLeast(d.my_role, 'admin'))} />}
    </div>
  );
}
/** Sign-in groups that lead into a department: its own admin decides, whoever wrote the rule. */
function GroupRules({ departments }: { departments: Department[] }) {
  const t = useT();
  const q = useGet<Page<OidcRule>>('/oidc-rules');
  const [act, setAct] = useState<{ kind: 'approve' | 'drop'; r: OidcRule } | null>(null);
  const rules = (q.data?.items ?? []).filter((r) => departments.some((d) => d.id === r.scope_id));
  if (!rules.length) return null;
  const name = (r: OidcRule) => departments.find((d) => d.id === r.scope_id)?.name ?? '';
  return (
    <Section title={t('Access through sign-in groups', 'Akses melalui kumpulan log masuk')} lead={t('Everyone in such a group of your sign-in system gets this access when they sign in.', 'Semua orang dalam kumpulan ini pada sistem log masuk anda mendapat akses ini semasa log masuk.')}>
      <ul className="ledger" data-testid="group-rules">{rules.map((r) => (
        <li key={r.id}><div className="ledger-main"><p><strong>{r.group}</strong></p><p className="muted small-text">{name(r)}, {roleName(r.role)}</p></div>
          {r.state === 'pending' ? <><span className="tag warn">{t('Waiting for you', 'Menunggu anda')}</span><Button small kind="primary" onClick={() => setAct({ kind: 'approve', r })}>{t('Approve', 'Luluskan')}<span className="sr"> {r.group}</span></Button><Button small onClick={() => setAct({ kind: 'drop', r })}>{t('Refuse', 'Tolak')}<span className="sr"> {r.group}</span></Button></>
            : <Button small onClick={() => setAct({ kind: 'drop', r })}>{t('Remove', 'Buang')}<span className="sr"> {r.group}</span></Button>}</li>
      ))}</ul>
      {act && <Confirm title={act.kind === 'approve' ? t('Let this group in', 'Benarkan kumpulan ini') : act.r.state === 'pending' ? t('Refuse this rule', 'Tolak peraturan ini') : t('Remove this rule', 'Buang peraturan ini')} action={act.kind === 'approve' ? t('Approve', 'Luluskan') : act.r.state === 'pending' ? t('Refuse', 'Tolak') : t('Remove', 'Buang')} danger={act.kind === 'drop'} onClose={() => setAct(null)}
        onDone={async () => { if (act.kind === 'approve') await post('/oidc-rules/' + act.r.id + '/approve'); else await del('/oidc-rules/' + act.r.id); invalidate('/oidc-rules', '/grants'); }}>
        <p>{act.kind === 'approve' ? t('Everyone in ' + act.r.group + ', now and later, gets the role ' + roleName(act.r.role) + ' in ' + name(act.r) + '. Whoever manages that group decides who is in it.', 'Semua orang dalam ' + act.r.group + ', kini dan akan datang, mendapat peranan ' + roleName(act.r.role) + ' dalam ' + name(act.r) + '. Pengurus kumpulan itu menentukan ahlinya.') : t('Nobody gets access to ' + name(act.r) + ' through this group.', 'Tiada sesiapa mendapat akses kepada ' + name(act.r) + ' melalui kumpulan ini.')}</p></Confirm>}
    </Section>
  );
}
/** What came of making a link. It has no address when it went by email: then nobody here gets to see it. */
interface LinkMade { url: string | null; kind: 'invite' | 'reset'; name: string; email: string | null }
type Act = { kind: 'disable' | 'mfa' | 'sessions' | 'reset' | 'local' | 'invite'; user: User };
function Accounts({ admin }: { admin: boolean }) {
  const t = useT();
  const { me, status } = useSession();
  const q = useGet<Page<User>>('/users');
  const [find, setFind] = useState('');
  const rows = useFilter(q.data?.items, find, searchable);
  const [adding, setAdding] = useState(false);
  const [open, setOpen] = useState<User | null>(null);
  const [act, setAct] = useState<Act | null>(null);
  const [link, setLink] = useState<LinkMade | null>(null);
  const state = (u: User) => (u.disabled ? <span className="tag bad">{t('Blocked', 'Disekat')}</span> : u.invited ? <span className="tag warn">{t('Invited, not signed in yet', 'Dijemput, belum log masuk')}</span> : u.last_sign_in_at ? t('Signed in ', 'Log masuk ') + ago(u.last_sign_in_at) : t('Active', 'Aktif'));
  const how = (u: User) => (u.sso ? t('Single sign-on', 'Log masuk tunggal') : u.mfa_method === 'totp' ? t('Password and authenticator app', 'Kata laluan dan aplikasi pengesah') : t('Password and emailed code', 'Kata laluan dan kod e-mel'));
  const user = (id: string) => '/users/' + id;
  const done = () => invalidate('/users');
  const paused = <p>{t('Their access to departments stops until an admin of each department restores it.', 'Akses mereka kepada jabatan terhenti sehingga pentadbir setiap jabatan memulihkannya.')}</p>;
  return (
    <Section title={t('Accounts', 'Akaun')} actions={admin && <Button kind="primary" icon="plus" onClick={() => setAdding(true)}>{t('Invite someone', 'Jemput seseorang')}</Button>}>
      <Load q={q}>{(d) => {
        return <>{d.items.length > 10 && <TextField label={t('Find by name or email', 'Cari mengikut nama atau e-mel')} type="search" autoComplete="off" value={find} onChange={(e) => setFind(e.target.value)} />}
          <Table caption={t('Accounts', 'Akaun')} rows={rows} rowKey={(u) => u.id} columns={[{ head: t('Name', 'Nama'), main: true, cell: (u) => <>{u.display_name}<SeenLink by={u.invite_seen_by} /></> }, ...(d.items.some((u) => u.email && u.id !== me.user.id) ? [{ head: t('Email', 'E-mel'), cell: (u: User) => <>{u.email ?? <span className="muted">{t('Not shown to you', 'Tidak ditunjukkan kepada anda')}</span>}<Unverified yes={u.email_unverified} /></> }] : []), { head: t('Signs in with', 'Log masuk dengan'), cell: how }, { head: t('State', 'Status'), cell: state }, ...(admin ? [{ head: t('Manage', 'Urus'), cell: (u: User) => <Button small onClick={() => setOpen(u)}>{t('Manage', 'Urus')}<span className="sr"> {u.display_name}</span></Button> }] : [])]} /></>;
      }}</Load>
      {adding && <Invite onClose={() => setAdding(false)} onLink={setLink} />}
      {open && !act && (
        <Dialog title={open.display_name} onClose={() => setOpen(null)}>
          {open.email && <p>{open.email}</p>}<p className="muted">{how(open)}</p>
          {open.email_unverified && <p>{t('Nobody has shown yet that this address is theirs. They get no access before they have signed in once with a code sent to it, or through a sign-in service that says it is confirmed.', 'Belum ada bukti bahawa alamat ini milik mereka. Mereka tidak boleh diberi akses sebelum log masuk sekali dengan kod yang dihantar ke alamat itu, atau melalui perkhidmatan log masuk yang menyatakan alamat itu telah disahkan.')}</p>}
          <div className="menu-list">
            {open.invited && <Button onClick={() => setAct({ kind: 'invite', user: open })}>{t('Send the invitation again', 'Hantar semula jemputan')}</Button>}
            {!open.sso && !open.invited && <Button onClick={() => setAct({ kind: 'reset', user: open })}>{t('Make a password reset link', 'Buat pautan tetapan semula kata laluan')}</Button>}
            {!open.sso && !open.invited && open.id !== me.user.id && <Button onClick={() => setAct({ kind: 'mfa', user: open })}>{t('Reset the second step of sign-in', 'Tetapkan semula langkah kedua log masuk')}</Button>}
            {status.oidc_enabled && <Button onClick={() => setAct({ kind: 'local', user: open })}>{open.local_allowed ? t('Stop sign-in with a password', 'Hentikan log masuk dengan kata laluan') : t('Allow sign-in with a password', 'Benarkan log masuk dengan kata laluan')}</Button>}
            <Button onClick={() => setAct({ kind: 'sessions', user: open })}>{t('Sign out everywhere', 'Log keluar di semua tempat')}</Button>
            {open.id !== me.user.id && <Button kind={open.disabled ? 'plain' : 'danger'} onClick={() => setAct({ kind: 'disable', user: open })}>{open.disabled ? t('Unblock the account', 'Buka sekatan akaun') : t('Block the account', 'Sekat akaun')}</Button>}
          </div>
        </Dialog>
      )}
      {act && <Confirm {...{
        disable: { title: act.user.disabled ? t('Unblock the account', 'Buka sekatan akaun') : t('Block the account', 'Sekat akaun'), action: act.user.disabled ? t('Unblock', 'Buka sekatan') : t('Block', 'Sekat'), danger: !act.user.disabled, children: <p>{act.user.disabled ? t('They can sign in again with the access they had.', 'Mereka boleh log masuk semula dengan akses sedia ada.') : t('They are signed out at once and cannot sign in. Their work and history stay.', 'Mereka dilog keluar serta-merta dan tidak boleh log masuk. Kerja dan sejarah mereka kekal.')}</p>, onDone: async () => { await patch(user(act.user.id), { disabled: !act.user.disabled }); done(); } },
        mfa: { title: t('Reset the second step of sign-in', 'Tetapkan semula langkah kedua log masuk'), action: t('Reset it', 'Tetapkan semula'), danger: false, children: <><p>{t('Use this when someone lost their phone. Make sure it is really them, by phone or in person.', 'Guna ini apabila seseorang kehilangan telefon. Pastikan ia benar-benar mereka, melalui telefon atau secara bersemuka.')}</p>{paused}</>, onDone: async () => { await post(user(act.user.id) + '/reset-mfa'); done(); invalidate('/access-restorations'); toast(t('Reset', 'Ditetapkan semula')); } },
        sessions: { title: t('Sign out everywhere', 'Log keluar di semua tempat'), action: t('Sign them out', 'Log keluarkan'), danger: false, children: <p>{t('Every device they use is signed out.', 'Setiap peranti yang digunakan akan dilog keluar.')}</p>, onDone: async () => { await del(user(act.user.id) + '/sessions'); toast(t('Signed out', 'Dilog keluar')); } },
        local: { title: act.user.local_allowed ? t('Stop sign-in with a password', 'Hentikan log masuk dengan kata laluan') : t('Allow sign-in with a password', 'Benarkan log masuk dengan kata laluan'), action: t('Save', 'Simpan'), danger: false, children: <p>{t('Useful for a few accounts that must work when single sign-on is down.', 'Berguna untuk beberapa akaun yang mesti berfungsi apabila log masuk tunggal tidak tersedia.')}</p>, onDone: async () => { await patch(user(act.user.id), { local_allowed: !act.user.local_allowed }); done(); } },
        reset: { title: t('Make a password reset link', 'Buat pautan tetapan semula kata laluan'), action: t('Make the link', 'Buat pautan'), danger: false, children: <><p>{t('Make sure it is really them who asked. Give them the link yourself.', 'Pastikan mereka sendiri yang meminta. Berikan pautan itu sendiri.')}</p>{paused}</>, onDone: async () => { const r = await post<{ reset_url: string }>(user(act.user.id) + '/reset-password'); setLink({ url: r.reset_url, kind: 'reset', name: act.user.display_name, email: act.user.email }); } },
        invite: { title: t('Send the invitation again', 'Hantar semula jemputan'), action: t('Send again', 'Hantar semula'), danger: false, children: <p>{t('The earlier link stops working.', 'Pautan terdahulu tidak lagi berfungsi.')}</p>, onDone: async () => { const r = await post<{ invite_url: string | null }>(user(act.user.id) + '/invite'); done(); setLink({ url: r.invite_url, kind: 'invite', name: act.user.display_name, email: act.user.email }); } },
      }[act.kind]} onClose={() => { setAct(null); setOpen(null); }} />}
      {link && link.url === null && <Dialog title={t('Invitation sent', 'Jemputan dihantar')} onClose={() => setLink(null)}><p>{t('The invitation was sent to ', 'Jemputan telah dihantar ke ')}<strong>{link.email ?? link.name}</strong>. {t('Whoever has the link in it can use it, so it must stay with them.', 'Sesiapa yang mempunyai pautan di dalamnya boleh menggunakannya, jadi pautan itu mesti disimpan oleh mereka sahaja.')}</p><div className="dialog-actions"><Button kind="primary" onClick={() => setLink(null)}>{t('Close', 'Tutup')}</Button></div></Dialog>}
      {link?.url && <OnceOnly title={link.kind === 'invite' ? t('Invitation for ', 'Jemputan untuk ') + link.name : t('Password reset for ', 'Tetapan semula kata laluan untuk ') + link.name} value={link.url} copy={t('Copy link', 'Salin pautan')} onClose={() => setLink(null)}><p>{t('Give this link only to them, by a safe route.', 'Berikan pautan ini hanya kepada mereka, melalui cara yang selamat.')}</p>{link.kind === 'invite' && <p>{t('Echoes notes that you saw it. The note goes when they have signed in with a code sent to their email address and then changed the password.', 'Echoes mencatat bahawa anda telah melihatnya. Catatan itu hilang apabila mereka telah log masuk dengan kod yang dihantar ke alamat e-mel mereka dan kemudian menukar kata laluan.')}</p>}</OnceOnly>}
    </Section>
  );
}
function Invite({ onClose, onLink }: { onClose: () => void; onLink: (l: LinkMade) => void }) {
  const t = useT();
  const depts = useDepartments();
  const help = useRoleHelp()('department');
  const [name, setName] = useState(''), [email, setEmail] = useState(''), [dept, setDept] = useState(''), [role, setRole] = useState<Role>('operator');
  const [made, setMade] = useState<User | null>(null);
  // A department without an admin and without items may be given its first one; otherwise only its own admins let people in.
  const places = (depts.data?.items ?? []).filter((d) => atLeast(d.my_role, 'admin') || d.admin_state === 'empty');
  const first = !!dept && !atLeast(places.find((d) => d.id === dept)?.my_role, 'admin');
  const save = useAction(async () => {
    // Kept between tries, so that a failure half-way does not try to create the same person twice.
    const u = made ?? await post<User>('/users', { email: email.trim(), display_name: name.trim() });
    setMade(u);
    if (dept) await post('/grants', { user_id: u.id, scope: 'department', scope_id: dept, role: first ? 'admin' : role });
    const r = await post<{ invite_url: string | null }>('/users/' + u.id + '/invite');
    invalidate('/users', '/grants'); onClose(); onLink({ url: r.invite_url, kind: 'invite', name: u.display_name, email: u.email });
  });
  return (
    <Dialog title={t('Invite someone', 'Jemput seseorang')} onClose={onClose}>
      <Form busy={save.busy} onSubmit={(e) => { e.preventDefault(); void save.run(); }}>
        <TextField label={t('Full name', 'Nama penuh')} required disabled={!!made} value={name} onChange={(e) => setName(e.target.value)} />
        <TextField label={t('Work email', 'E-mel kerja')} type="email" required disabled={!!made} value={email} onChange={(e) => setEmail(e.target.value)} />
        {places.length > 0 ? <SelectField label={t('Give access to', 'Beri akses kepada')} value={dept} onChange={(e) => setDept(e.target.value)}><option value="">{t('Nothing yet', 'Belum lagi')}</option>{places.map((d) => <option key={d.id} value={d.id}>{d.name}</option>)}</SelectField>
          : <p className="hint">{t('An admin of their department gives them access after this.', 'Pentadbir jabatan mereka memberi akses selepas ini.')}</p>}
        {first && <p className="hint">{t('They become the first admin of this department.', 'Mereka menjadi pentadbir pertama jabatan ini.')}</p>}
        {dept && !first && <SelectField label={t('Role', 'Peranan')} hint={roleName(role) + ' ' + help[role] + '.'} value={role} onChange={(e) => setRole(e.target.value as Role)}>{(['viewer', 'operator', 'admin'] as Role[]).map((r) => <option key={r} value={r}>{roleName(r)}</option>)}</SelectField>}
        <ErrorNote error={save.error} />
        <div className="dialog-actions"><Button onClick={onClose}>{t('Cancel', 'Batal')}</Button><Button type="submit" kind="primary" busy={save.busy}>{t('Invite', 'Jemput')}</Button></div>
      </Form>
    </Dialog>
  );
}
