import type { Classification, DepartmentSettings, Grant, Me, Offer, Role, Signature, SignerRole, Statement, Status } from './types';
import { CLASSIFICATIONS } from './types';

const RANK: Record<Role, number> = { viewer: 1, operator: 2, admin: 3 };
export const atLeast = (have: Role | null | undefined, need: Role) => !!have && RANK[have] >= RANK[need];
const top = (roles: Role[]): Role | null => roles.reduce<Role | null>((best, r) => (!best || RANK[r] > RANK[best] ? r : best), null);

export const platformRole = (me: Me) => top(me.grants.filter((g) => g.scope === 'platform').map((g) => g.role));
export const departmentRole = (me: Me, id: string) => top(me.grants.filter((g) => g.scope === 'department' && g.department_id === id).map((g) => g.role));
/** Highest department role held anywhere: decides which menu entries are worth showing. */
export const anyDepartmentRole = (me: Me) => top(me.grants.filter((g) => g.scope === 'department').map((g) => g.role));
export const hasContentAccess = (me: Me) => me.grants.some((g) => g.scope !== 'platform') || me.break_glass.length > 0;
export const canAdd = (me: Me) => me.grants.some((g) => g.scope !== 'platform' && atLeast(g.role, 'operator'));

/** Who has to sign a statement, in this order. */
/** Given by a witness or an interpreter without the device having been handed over, or nobody knows. */
export const doubtful = (x: Pick<Signature, 'signer_role' | 'handed_over'>) => x.signer_role !== 'officer' && x.handed_over !== true;
export const signersOf = (s: Pick<Statement, 'readback'>): SignerRole[] => ['witness', ...(s.readback?.method === 'interpreter' ? ['interpreter' as const] : []), 'officer'];
export const isAbove = (a: Classification, b: Classification) => CLASSIFICATIONS.indexOf(a) > CLASSIFICATIONS.indexOf(b);

export type AiVerdict = import('./types').TextDestination | 'sent' | 'stub' | 'no_key' | 'off' | 'department_off' | 'too_sensitive' | 'free_tier';
/** Repeats the API's policy gate so a person knows before uploading what will happen. The API still decides. */
export function aiVerdict(ai: Status['ai'], dept: Pick<DepartmentSettings, 'ai_enabled' | 'max_ai_classification' | 'max_local_ai_classification'> | null, c: Classification, endpoint?: import('./types').TextDestination): AiVerdict {
  if (!ai.enabled) return 'off';
  if (!endpoint && !ai.configured) return 'no_key';
  if (dept && !dept.ai_enabled) return 'department_off';
  if (endpoint?.local) {
    if ((c === 'restricted' && !endpoint.confirmed) || isAbove(c, dept?.max_local_ai_classification ?? 'internal')) return 'too_sensitive';
    return endpoint;
  }
  if (dept && isAbove(c, dept.max_ai_classification)) return 'too_sensitive';
  if (endpoint) return endpoint;
  if (ai.tier === 'free' && c !== 'public') return 'free_tier';
  return ai.is_google ? 'sent' : 'stub';
}

/** Those who have access now. What is only offered to an address is not access yet, and there is nobody to name. */
export const given = (list: readonly (Grant | Offer)[]): Grant[] => list.filter((g) => !g.pending);
/** The admins who may open the item, without the person who asks. A sealed case is open only to its own admins, not to those of the department. */
export function otherAdmins(department: readonly (Grant | Offer)[], workspace: readonly (Grant | Offer)[], sealed: boolean, without: readonly (string | undefined)[]): string[] {
  const names = new Map<string, string>();
  // An account of another system cannot answer for a text.
  for (const g of given([...(sealed ? [] : department), ...workspace])) if (g.role === 'admin' && !g.user.service && !without.includes(g.user.id)) names.set(g.user.id, g.user.display_name);
  return [...names.values()].sort((a, b) => a.localeCompare(b));
}
