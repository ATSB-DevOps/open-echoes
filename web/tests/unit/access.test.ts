import { describe, expect, it } from 'vitest';
import { given, otherAdmins } from '../../src/lib/access';
import type { Grant, Offer } from '../../src/lib/types';

const grant = (id: string, role: Grant['role'], email: string | null = id + '@example.test', service = false): Grant => ({ id: 'g' + id, user: { id, display_name: id.toUpperCase(), email, email_unverified: false, service }, scope: 'department', scope_id: 'd', role, source: 'manual', rule: null, created_at: '' });
describe('who may certify instead', () => {
  const dept = [grant('zara', 'admin'), grant('ali', 'admin'), grant('ben', 'operator')], own = [grant('chong', 'admin'), grant('ali', 'admin')];
  it('names every admin once, in order, without who may not', () => { expect(otherAdmins(dept, own, false, [])).toEqual(['ALI', 'CHONG', 'ZARA']); expect(otherAdmins(dept, own, false, ['ali', undefined])).toEqual(['CHONG', 'ZARA']); });
  it('does not name department admins for a sealed case', () => expect(otherAdmins(dept, own, true, [])).toEqual(['ALI', 'CHONG']));
  it('does not name an address to which access was only offered', () => { const o: Offer = { id: 'o', user: { id: null, display_name: null, email: 'someone@example.test', email_unverified: null, service: false, invite_seen_by: null }, scope: 'department', scope_id: 'd', role: 'admin', source: 'manual', rule: null, created_at: '', pending: true, waits: null, expires_at: '' }; expect(otherAdmins([o], [o], false, [])).toEqual([]); expect(given([o, ...dept])).toEqual(dept); });
  it('does not name accounts of other systems', () => expect(otherAdmins([grant('bot', 'admin', 'bot@example.test', true)], [], false, [])).toEqual([]));
  it('names people whose address this person is not told', () => expect(otherAdmins([grant('zara', 'admin', null), grant('bot', 'admin', null, true)], [], false, [])).toEqual(['ZARA']));
});
