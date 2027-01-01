import { useState } from 'react';
import { anyDepartmentRole, atLeast, platformRole } from '../lib/access';
import { post } from '../lib/api';
import { dateTime } from '../lib/format';
import { useT } from '../lib/i18n';
import { invalidate, useGet } from '../lib/query';
import { useSession } from '../lib/session';
import type { AccessRestoration, Page, ResetReason } from '../lib/types';
import { Button, Confirm, Cut, LinkButton, Load, Notice, Section, toast } from './kit';

export function useResetName() {
  const t = useT();
  return (r: ResetReason) => (r === 'password_reset' ? t('password was reset', 'kata laluan ditetapkan semula') : t('second step of sign-in was reset', 'langkah kedua log masuk ditetapkan semula'));
}
const useRestorations = () => {
  const { me } = useSession();
  const may = atLeast(anyDepartmentRole(me), 'admin') || atLeast(platformRole(me), 'admin');
  return useGet<Page<AccessRestoration>>(may ? '/access-restorations' : null);
};
/** On My work: someone cannot do their job until this is decided. */
export function RestoreNotice() {
  const t = useT();
  const n = useRestorations().data?.items.filter((r) => r.may_approve).length ?? 0;
  return n ? <Notice tone="warn" title={n === 1 ? t('1 person is waiting for their access back', '1 orang menunggu aksesnya dipulihkan') : t(n + ' people are waiting for their access back', n + ' orang menunggu akses mereka dipulihkan')} actions={<LinkButton small href="/people">{t('See who', 'Lihat siapa')}</LinkButton>} /> : null;
}
export function Restorations() {
  const t = useT();
  const q = useRestorations();
  const why = useResetName();
  const [asked, setAsked] = useState<AccessRestoration | null>(null);
  if (!q.error && !q.data?.items.length) return null;
  return (
    <Section title={t('Waiting for access', 'Menunggu akses')} lead={t('When an administrator resets an account, its access stops until an admin of the department has made sure who is behind it.', 'Apabila pentadbir menetapkan semula akaun, aksesnya terhenti sehingga pentadbir jabatan memastikan siapa di sebaliknya.')}>
      <Load q={q}>{(d) => <ul className="ledger" data-testid="restorations">{d.items.map((r) => (
        <li key={r.id}><div className="ledger-main"><p><strong>{r.user.display_name}</strong>, {r.user.email}</p><p className="muted small-text">{r.department + ': ' + why(r.reason) + t(' by ', ' oleh ') + r.reset_by.name + ', ' + dateTime(r.reset_at)}</p></div>
          {r.may_approve ? <Button small onClick={() => setAsked(r)}>{t('Restore access', 'Pulihkan akses')}<span className="sr"> {r.user.display_name}</span></Button> : <span className="muted small-text">{t('Another admin of ' + r.department + ' decides this.', 'Pentadbir lain bagi ' + r.department + ' memutuskannya.')}</span>}</li>
      ))}</ul>}</Load>
      <Cut shown={q.data?.items.length ?? 0} total={q.data?.total} newest />
      {asked && <Confirm title={t('Restore access for ', 'Pulihkan akses bagi ') + asked.user.display_name} action={t('Restore access', 'Pulihkan akses')} onClose={() => setAsked(null)} onDone={async () => { await post('/access-restorations/' + asked.id + '/approve'); invalidate('/access-restorations', '/grants'); toast(t('Access restored', 'Akses dipulihkan')); }}>
        <p>{t('First speak to them, in person or on a number you already know, and make sure they asked for the reset. If they did not, do not restore it: tell your security team.', 'Bercakap dengan mereka dahulu, secara bersemuka atau melalui nombor yang anda sudah tahu, dan pastikan mereka yang meminta tetapan semula itu. Jika tidak, jangan pulihkan: maklumkan pasukan keselamatan anda.')}</p>
      </Confirm>}
    </Section>
  );
}
