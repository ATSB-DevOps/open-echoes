import { useState } from 'react';
import { del, post } from '../lib/api';
import { date, roleName } from '../lib/format';
import { useT } from '../lib/i18n';
import { invalidate, useAction, useGet } from '../lib/query';
import { useSession } from '../lib/session';
import type { Grant, Offer, Page, PersonRef, Role, Scope } from '../lib/types';
import { Button, Confirm, ErrorNote, Form, Load, Notice, SelectField, Table, TextField, toast } from './kit';

export function useRoleHelp() {
  const t = useT();
  return (scope: Scope): Record<Role, string> => (scope === 'platform' ? {
    viewer: t('sees health, use and the system audit log', 'melihat kesihatan, penggunaan dan log audit sistem'), operator: t('also runs day-to-day operation', 'juga menguruskan operasi harian'), admin: t('also adds departments, people and settings', 'juga menambah jabatan, pengguna dan tetapan'),
  } : {
    viewer: t('reads', 'membaca'), operator: t('also adds, corrects and translates', 'juga menambah, membetulkan dan menterjemah'), admin: t('also certifies, locks and gives access', 'juga mengesahkan, mengunci dan memberi akses'),
  });
}
/** Whoever saw an invitation link could have used it. The server drops this once the account has shown to be in the hands of the person: a new password alone does not. */
export function SeenLink({ by }: { by: PersonRef | null | undefined }) {
  const t = useT();
  return by ? <span className="seen-link">{t(by.name + ' saw the invitation link', by.name + ' telah melihat pautan jemputan')}</span> : null;
}
/** An address that somebody may only have typed in at the sign-in service. */
export function Unverified({ yes }: { yes: boolean | null | undefined }) {
  const t = useT();
  return yes ? <span className="seen-link">{t('Address not confirmed', 'Alamat belum disahkan')}</span> : null;
}
/** Who has which role in one place, and a form to add someone. */
export function GrantTable({ scope, id, canEdit }: { scope: Scope; id: string | null; canEdit: boolean }) {
  const t = useT();
  const { me } = useSession();
  const path = '/grants?scope=' + scope + (id ? '&id=' + id : '');
  const q = useGet<Page<Grant | Offer>>(path);
  const [sure, setSure] = useState<Offer | null>(null);
  const [drop, setDrop] = useState<Grant | Offer | null>(null);
  const [email, setEmail] = useState('');
  const [role, setRole] = useState<Role>(scope === 'platform' ? 'viewer' : 'operator');
  const help = useRoleHelp()(scope);
  const [sent, setSent] = useState<Offer | null>(null);
  const [told, setTold] = useState<Grant | null>(null);
  const add = useAction(async () => { setTold(null); setSent(null); const g = await post<Grant | Offer>('/grants', { email: email.trim(), scope, scope_id: id, role }); setEmail(''); invalidate('/grants'); if (g.pending) { setSent(g); return; } if (g.user.invite_seen_by) setTold(g); toast(t('Access given', 'Akses diberi')); });
  const called = (g: Grant | Offer) => (g.pending ? g.user.email : g.user.display_name);
  // Only whoever gives access here is told the addresses of others.
  const address = { head: t('Email', 'E-mel'), cell: (g: Grant | Offer) => (g.user.service ? '-' : <>{g.user.email}<Unverified yes={g.user.email_unverified} /></>) };
  const clears = t('This also settles itself once the person has signed in with a code sent to that address and then changed the password, or has set a new password through a link that was mailed to them.', 'Perkara ini juga selesai sendiri apabila orang itu telah log masuk dengan kod yang dihantar ke alamat itu lalu menukar kata laluan, atau telah menetapkan kata laluan baharu melalui pautan yang dihantar kepada mereka melalui e-mel.');
  return (
    <div className="stack">
      <Load q={q}>{(d) => (d.items.length ? <Table caption={t('People with access', 'Orang yang ada akses')} rows={d.items} rowKey={(g) => g.id} columns={[
        { head: t('Name', 'Nama'), main: true, cell: (g) => (g.pending ? (g.waits ? <><span className="tag warn">{t('Waits for a confirmation', 'Menunggu pengesahan')}</span><SeenLink by={g.user.invite_seen_by} /></> : <span className="muted">{t('Offered, not taken yet', 'Ditawarkan, belum diterima')}</span>) : <>{g.user.display_name}{g.user.service && <span className="muted"> ({t('another system', 'sistem lain')})</span>}<SeenLink by={g.user.invite_seen_by} /></>) }, ...(d.items.some((g) => g.user.email && !g.user.service && g.user.id !== me.user.id) ? [address] : []), { head: t('Role', 'Peranan'), cell: (g) => roleName(g.role) }, { head: t('Since', 'Sejak'), cell: (g) => (g.pending ? t('Lapses on ', 'Luput pada ') + date(g.expires_at) : date(g.created_at)) },
        { head: t('Change', 'Ubah'), cell: (g) => (g.source === 'oidc' ? <span className="muted">{g.rule ? t('Through the sign-in group ', 'Melalui kumpulan log masuk ') + g.rule : t('Set by your sign-in system', 'Ditetapkan oleh sistem log masuk anda')}</span> : canEdit ? <span className="row">{g.pending && g.waits && <Button small kind="primary" onClick={() => setSure(g)}>{t('Confirm', 'Sahkan')}<span className="sr"> {called(g)}</span></Button>}<Button small onClick={() => setDrop(g)}>{g.pending ? t('Take back', 'Tarik balik') : t('Remove', 'Buang')}<span className="sr"> {called(g)}</span></Button></span> : null) },
      ]} /> : <p className="muted">{t('Nobody has been given access here directly.', 'Tiada sesiapa diberi akses secara terus di sini.')}</p>)}</Load>
      {canEdit && (
        <Form busy={add.busy} className="form-row" onSubmit={(e) => { e.preventDefault(); void add.run(); }}>
          <TextField label={t('Give access to (email)', 'Beri akses kepada (e-mel)')} type="email" required value={email} onChange={(e) => setEmail(e.target.value)} />
          <SelectField label={t('Role', 'Peranan')} value={role} onChange={(e) => setRole(e.target.value as Role)}>{(['viewer', 'operator', 'admin'] as Role[]).map((r) => <option key={r} value={r}>{roleName(r)}</option>)}</SelectField>
          <div><Button type="submit" busy={add.busy}>{t('Give access', 'Beri akses')}</Button></div>
        </Form>
      )}
      {told?.user.invite_seen_by && <Notice tone="warn" live title={t(told.user.invite_seen_by.name + ' saw the invitation link of ' + told.user.display_name, told.user.invite_seen_by.name + ' telah melihat pautan jemputan ' + told.user.display_name)}><p>{t('They have the access now, but someone else could have used that link to sign in as them. Make sure, in person or on a number you already know, that the account is in their hands, or remove the access.', 'Mereka mempunyai akses ini sekarang, tetapi orang lain mungkin telah menggunakan pautan itu untuk log masuk sebagai mereka. Pastikan, secara bersemuka atau melalui nombor yang anda sudah tahu, bahawa akaun itu berada di tangan mereka, atau buang akses ini.')}</p><p>{clears}</p></Notice>}
      {canEdit && <p className="hint">{roleName(role) + ' ' + help[role] + '.'} {t('Type the complete email address of the person.', 'Taip alamat e-mel penuh orang itu.')}</p>}
      {sent && <div data-testid="offered"><Notice tone="info" live title={t('Offered to ', 'Ditawarkan kepada ') + sent.user.email}>{t('Whoever has this address gets the access at their next sign-in, until ' + date(sent.expires_at) + '. If somebody else has seen the invitation link of the account, the offer then waits here until you confirm it. Echoes does not say whether there is such an account. Check that the address is right. Whoever has no account yet must be invited by a system administrator.', 'Pemilik alamat ini mendapat akses pada log masuk mereka yang seterusnya, sehingga ' + date(sent.expires_at) + '. Jika orang lain telah melihat pautan jemputan akaun itu, tawaran ini kemudian menunggu di sini sehingga anda mengesahkannya. Echoes tidak menyatakan sama ada akaun itu wujud. Pastikan alamat itu betul. Sesiapa yang belum mempunyai akaun mesti dijemput oleh pentadbir sistem.')}</Notice></div>}
      <ErrorNote error={add.error} />
      {sure && <Confirm title={t('Confirm the access of ', 'Sahkan akses bagi ') + sure.user.email} action={t('Confirm', 'Sahkan')} onClose={() => setSure(null)} onDone={async () => { try { await post('/grants/' + sure.id + '/confirm'); } finally { invalidate('/grants'); } setSent(null); toast(t('Access given', 'Akses diberi')); }}>
        <p>{t('Somebody has signed in to this account, but ' + (sure.user.invite_seen_by?.name ?? 'somebody else') + ' has seen its invitation link and could have been the one. Speak to the person first, face to face or on a number you already know, and make sure that they signed in themselves. If they did not, take the offer back and tell your security team.', 'Seseorang telah log masuk ke akaun ini, tetapi ' + (sure.user.invite_seen_by?.name ?? 'orang lain') + ' telah melihat pautan jemputannya dan mungkin orang itulah yang log masuk. Bercakap dengan orang yang berkenaan dahulu, secara bersemuka atau melalui nombor yang anda sudah tahu, dan pastikan mereka sendiri yang log masuk. Jika tidak, tarik balik tawaran ini dan maklumkan pasukan keselamatan anda.')}</p><p>{t('They get the role ', 'Mereka mendapat peranan ')}{roleName(sure.role)}. {clears}</p></Confirm>}
      {drop && <Confirm title={drop.pending ? t('Take back the offer', 'Tarik balik tawaran') : t('Remove access', 'Buang akses')} action={drop.pending ? t('Take back', 'Tarik balik') : t('Remove', 'Buang')} danger onClose={() => setDrop(null)} onDone={async () => { await del('/grants/' + drop.id); setSent(null); invalidate('/grants'); }}><p>{drop.pending ? t(drop.user.email + ' will not get this access. If they have signed in meanwhile, look at the list again.', drop.user.email + ' tidak akan mendapat akses ini. Jika mereka telah log masuk sementara itu, lihat senarai itu semula.') : t(called(drop) + ' will no longer be able to open this.', called(drop) + ' tidak lagi boleh membuka ini.')}</p></Confirm>}
    </div>
  );
}
