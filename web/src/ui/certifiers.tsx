import { atLeast, otherAdmins } from '../lib/access';
import { useT } from '../lib/i18n';
import { useGet } from '../lib/query';
import { useSession } from '../lib/session';
import type { Grant, Item, Offer, Page, PersonRef, Workspace } from '../lib/types';

/** Names who can do what this person may not: certify a transcript or lock a statement. The server says so itself; an older one leaves it out. */
export function Certifiers({ item, people, worked }: { item: Item; people: PersonRef[] | null | undefined; worked: string | undefined }) {
  const { me } = useSession();
  if (!people) return <FromGrants item={item} worked={worked} />;
  return <Names item={item} names={people.filter((p) => p.id !== me.user.id).map((p) => p.name)} sure />;
}
function FromGrants({ item, worked }: { item: Item; worked: string | undefined }) {
  const { me } = useSession();
  const may = atLeast(item.my_role, 'operator');
  const dept = useGet<Page<Grant | Offer>>(may ? '/grants?scope=department&id=' + item.department_id : null), own = useGet<Page<Grant | Offer>>(may ? '/grants?scope=workspace&id=' + item.workspace_id : null), spaces = useGet<Page<Workspace>>(may ? '/workspaces' : null);
  if (!dept.data || !own.data || !spaces.data) return null;
  const sealed = spaces.data.items.find((w) => w.id === item.workspace_id)?.sealed ?? false;
  return <Names item={item} names={otherAdmins(dept.data.items, own.data.items, sealed, [me.user.id, item.allow_self_certify ? undefined : worked])} sure={false} />;
}
function Names({ item, names, sure }: { item: Item; names: string[]; sure: boolean }) {
  const t = useT();
  const admin = atLeast(item.my_role, 'admin');
  if (!names.length) return <span data-testid="certifiers">{sure ? t('Nobody else may do that now. An admin can add another admin under People and access.', 'Tiada orang lain dibenarkan melakukannya sekarang. Pentadbir boleh menambah pentadbir lain di Pengguna dan akses.') : t('Nobody else is an admin of this case. An admin can add someone under People and access.', 'Tiada orang lain menjadi pentadbir kes ini. Pentadbir boleh menambah seseorang di Pengguna dan akses.')}</span>;
  return <span data-testid="certifiers">{sure ? t('Who may do it: ', 'Yang dibenarkan melakukannya: ') : admin ? t(names.length === 1 ? 'The other admin of this case: ' : 'Other admins of this case: ', 'Pentadbir lain bagi kes ini: ') : t(names.length === 1 ? 'The admin of this case: ' : 'Admins of this case: ', 'Pentadbir kes ini: ')}<strong>{names.join(', ')}</strong>.{!sure && !item.allow_self_certify && ' ' + t('It has to be someone who has not worked on it.', 'Orang itu mestilah belum pernah mengerjakannya.')}</span>;
}
