import { readFileSync } from 'node:fs';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it, vi } from 'vitest';
import { aiVerdict, atLeast, canAdd, isAbove, platformRole } from '../../src/lib/access';
import { actorText, ago, alertText, bytes, classificationName, dateTime, jobName, keepFor, languageName, length, period, problemText, span } from '../../src/lib/format';
import { ACTION_NAMES, actionName } from '../../src/lib/actions';
import type { Me, Status } from '../../src/lib/types';
import { LangProvider } from '../../src/lib/i18n';
import { deviceName } from '../../src/pages/account';
import { niceTop } from '../../src/ui/charts';
import { daysBetween } from '../../src/ui/period';

vi.hoisted(() => {
  Object.assign(globalThis, { matchMedia: () => ({ matches: false, addEventListener: () => {} }), location: { pathname: '/', search: '' }, localStorage: { getItem: () => null }, addEventListener: () => {} });
  Object.assign(globalThis, { window: globalThis, document: { documentElement: { dataset: {} }, querySelector: () => null } });
});
const me = (...grants: object[]) => ({ grants, break_glass: [] }) as unknown as Me;
describe('who may do what', () => {
  it('ranks the roles', () => { expect(atLeast('admin', 'operator')).toBe(true); expect(atLeast('viewer', 'operator')).toBe(false); expect(atLeast(null, 'viewer')).toBe(false); });
  it('a system administrator has no way into content', () => { const a = me({ scope: 'platform', role: 'admin' }); expect(platformRole(a)).toBe('admin'); expect(canAdd(a)).toBe(false); });
  it('a viewer cannot add', () => { expect(canAdd(me({ scope: 'department', role: 'viewer' }))).toBe(false); expect(canAdd(me({ scope: 'workspace', role: 'operator' }))).toBe(true); });
  it('orders the classifications', () => { expect(isAbove('restricted', 'confidential')).toBe(true); expect(isAbove('internal', 'internal')).toBe(false); });
});
describe('what happens to content sent for processing', () => {
  const ai = { enabled: true, configured: true, tier: 'paid', is_google: true } as Status['ai'], dept = { ai_enabled: true, max_ai_classification: 'confidential' as const };
  it('applies the ceiling of the selected server without needing a Google key', () => {
    const server = { name: 'one', local: true, confirmed: true, purposes: [] };
    const noKey = { ...ai, configured: false, tier: 'free' as const };
    const both = { ...dept, max_local_ai_classification: 'restricted' as const };
    expect(aiVerdict(noKey, both, 'restricted', server)).toEqual(server);
    expect(aiVerdict(noKey, both, 'restricted', { ...server, confirmed: false })).toBe('too_sensitive');
    expect(aiVerdict(noKey, both, 'restricted', { ...server, local: false })).toBe('too_sensitive');
    expect(aiVerdict(noKey, both, 'internal', { ...server, local: false })).toMatchObject({ local: false });
    expect(aiVerdict(noKey, { ...both, ai_enabled: false }, 'public', server)).toBe('department_off');
    expect(aiVerdict({ ...noKey, enabled: false }, both, 'public', { ...server, local: false })).toBe('off');
    expect(aiVerdict(noKey, both, 'public')).toBe('no_key');
  });
  it('goes to Google when all rules allow it', () => expect(aiVerdict(ai, dept, 'confidential')).toBe('sent'));
  it('stops at the first rule that says no', () => {
    expect(aiVerdict({ ...ai, enabled: false }, dept, 'public')).toBe('off'); expect(aiVerdict({ ...ai, configured: false }, dept, 'public')).toBe('no_key');
    expect(aiVerdict(ai, { ...dept, ai_enabled: false }, 'public')).toBe('department_off'); expect(aiVerdict(ai, dept, 'restricted')).toBe('too_sensitive');
    expect(aiVerdict({ ...ai, tier: 'free' }, dept, 'internal')).toBe('free_tier'); expect(aiVerdict({ ...ai, tier: 'free' }, dept, 'public')).toBe('sent');
  });
  it('does not claim that a test stand-in is Google', () => expect(aiVerdict({ ...ai, is_google: false }, dept, 'public')).toBe('stub'));
});
describe('words and figures', () => {
  it('lengths', () => { expect(length(10_800_000)).toBe('3 h'); expect(length(5_400_000)).toBe('1 h 30 min'); expect(length(95_000)).toBe('2 min'); expect(length(9_000)).toBe('9 s'); });
  it('says how long ago without rounding up', () => { const at = Date.parse('2026-05-01T12:00:00Z'), back = (s: number) => ago(new Date(at - s * 1000).toISOString(), at); expect(back(59.9)).toBe('just now'); expect(back(119)).toBe('1 min ago'); expect(back(59 * 60 + 50)).toBe('59 min ago'); expect(back(119 * 60)).toBe('1 hour ago'); expect(back(23.9 * 3600)).toBe('23 hours ago'); });
  it('gives every time its zone', () => expect(dateTime('2026-05-01T12:00:00Z')).toMatch(/(UTC|GMT|MYT|[A-Z]{3,4})([+-]\d+)?$/));
  it('names the levels as the contract says', () => expect((['public', 'internal', 'confidential', 'restricted'] as const).map(classificationName)).toEqual(['Public', 'Internal', 'Confidential', 'Highly confidential']));
  it('names whoever did something', () => {
    const by = (actor_kind: 'user' | 'service' | 'server' | 'system', actor_name: string | null = null, actor: { id: string; name: string } | null = null) => actorText({ actor, actor_kind, actor_name });
    expect(by('user', 'Aisyah', { id: '1', name: 'Aisyah' })).toBe('Aisyah'); expect(by('server', 'server operator (root)')).toBe('Server operator (root)'); expect(by('server')).toBe('Server operator');
    expect(by('service', 'Case system')).toBe('Case system'); expect(by('service')).toBe('Another system'); expect(by('system')).toBe('Echoes itself');
  });
  it('sizes and spans', () => { expect(bytes(999)).toBe('999 B'); expect(bytes(5_400_000)).toBe('5.4 MB'); expect(span(null)).toBe('no data'); expect(span(90)).toBe('2 min'); expect(keepFor(2555)).toBe('7 years'); expect(keepFor(365)).toBe('1 year'); expect(keepFor(90)).toBe('90 days'); });
  it('uses the server\'s sentence for a code it does not know', () => { expect(problemText({ code: 'new_code', message: 'Something new.' })).toBe('Something new.'); expect(problemText(null)).toBeNull(); expect(alertText({ kind: 'odd', message: 'Odd.' })).toBe('Odd.'); });
  it('shows a language it does not know by its code', () => { expect(languageName('ms')).toBe('Malay'); expect(languageName('zh-Hant')).toBe('Traditional Chinese'); expect(languageName('zh-CN')).toBe('Mandarin Chinese'); expect(languageName('xx')).toBe('xx'); });
  it('recognises devices', () => { expect(deviceName('Mozilla/5.0 (Windows NT 10.0) AppleWebKit/537 Chrome/150 Safari/537 Edg/150')).toBe('Edge, Windows'); expect(deviceName('Mozilla/5.0 (iPhone) Version/19 Safari/605')).toBe('Safari, iOS'); });
});
describe('charts', () => {
  it('ends the scale on a round figure at or above the highest value', () => { for (const m of [0.3, 1, 7, 12, 99, 101, 2499]) { expect(niceTop(m, false)).toBeGreaterThanOrEqual(m); expect(niceTop(m, true) % 4).toBe(0); expect(niceTop(m, true)).toBeGreaterThanOrEqual(m); } expect(niceTop(0, true)).toBe(4); });
  it('ends a period of the server on its last day, not on the midnight after it', () => {
    expect(daysBetween('2026-11-26T16:00:00Z', '2026-11-28T16:00:00Z')).toEqual(['2026-11-27', '2026-11-28']); expect(period('2026-11-26T16:00:00Z', '2026-12-26T16:00:00Z')).toBe('27 Nov 2026 - 26 Dec 2026'); expect(period('2026-12-25T16:00:00Z', '2026-12-26T16:00:00Z')).toBe('26 Dec 2026'); expect(period('2026-12-01', '2026-12-26')).toBe('1 Dec 2026 - 26 Dec 2026');
  });
  it('names every kind of work, and keeps short times honest', () => { for (const k of ['ingest_media', 'ingest_document', 'ingest_web', 'translate', 'translate_file', 'summary', 'extraction', 'statement_draft', 'export', 'report']) expect(jobName(k)).not.toMatch(/_|ingest/); expect(span(0.4)).toBe('under 1 s'); expect(span(0)).toBe('0 s'); expect(languageName('und')).toBe('Language not noted'); });
  it('gives a quiet day its place', () => { expect(daysBetween('2026-02-27', '2026-03-02')).toEqual(['2026-02-27', '2026-02-28', '2026-03-01', '2026-03-02']); expect(daysBetween('2026-03-02', '2026-03-01')).toEqual([]); });
});
describe('the audit log', () => {
  // Every action that crates/api writes today.
  const actions = 'statement.speaker_confirmed glossary.viewed audit.check_failed audit.heads_differ audit.heads_exported report_schedule.skipped report_schedule.failed access.restored access.suspended admin_proposal.applied admin_proposal.lapsed admin_proposal.made admin_proposal.stopped admin_proposal.waiting admin_proposal.waiting_closed alert.acknowledged api.call api.refused api_key.created api_key.revoked audit.checkpoint audit.exported audit.sealed blob.download break_glass.ended break_glass.opened department.admins_lost department.changed department.created export.created export.download export.requested file.checked glossary.added glossary.removed grant.added grant.offered grant.offer_waits grant.offer_confirmed grant.offer_withdrawn grant.offer_lapsed grant.removed grant.synced handover.end_failed handover.ended handover.expired handover.started item.access_changed item.certified item.created item.disposed item.lineage_view item.media_view item.processed item.rejected item.rendition_view item.reopened item.reprocess item.speakers_changed item.statement_view item.stored item.transcript_view item.updated item.view item.warning_acknowledged job.cancelled job.failed job.retried mail.send mfa.changed mfa.reset model.call model.outcome model.refused oidc_rule.added oidc_rule.approved oidc_rule.removed password.changed password.reset password.reset_issued password.reset_requested rendition.created rendition.download rendition.edited rendition.requested report.created report.download report.run report_schedule.added report_schedule.removed segment.accepted segment.edited segment.merged segment.split service_account.changed service_account.created session.end session.start sessions.ended settings.ai settings.ai_tested settings.mail settings.mail_confirmed settings.mail_tested settings.mail_unconfirmed settings.mail_withdrawn settings.sign_in setup.completed sign_in.code_failed sign_in.failed sign_in.failures_counted statement.created statement.drafted statement.locked statement.read_back statement.returned statement.saved statement.signed statement.submitted template.changed template.created upload.cancelled upload.expired upload.started user.accepted_invite user.changed user.created user.invited user.linked_sso user.renamed webhook.created webhook.delivery webhook.removed webhook.tested workspace.changed workspace.created item.changed item.warning_raised master_key.changed session.ended_by_provider statement.speaker_mark_removed statement.speaker_named system.restored'.split(' ');
  it('are the same in the reports of the API', () => {
    // crates/api/assets/actions.json is a copy of the names here. After a change: run this test, and put the names it prints into that file.
    expect(JSON.parse(readFileSync(new URL('../../../crates/api/assets/actions.json', import.meta.url), 'utf8'))).toEqual(ACTION_NAMES);
  });
  it('has words for each action, and shows the code of one it does not know', () => { expect(actions.filter((a) => actionName(a) === a)).toEqual([]); expect(actionName('new.thing')).toBe('new.thing'); });
});
describe('Malay', () => {
  // Every code that the workers raise today, and the alert kinds of the contract.
  const codes = 'file_too_large file_damaged unknown_format file_too_complex password_protected no_times no_text model_output_invalid media_too_long file_empty api_unreachable xml_refused worker_stopped upload_corrupted unknown_job_kind source_hash_mismatch signature_unreadable sandbox_unavailable processing_failed playback_failed nothing_to_read no_audio media_unreadable macros_refused internal_error image_too_large cancelled bad_request audio_encode_failed archive_refused policy_denied'.split(' ');
  const alerts = 'queue_stalled worker_missing storage_low cost_80 cost_100 chain_broken sign_in_failures backup_old break_glass_opened mail_unconfirmed chain_unchecked heads_not_saved restored settings_changed storage_unwritable clock_wrong record_differs'.split(' ');
  it('has a sentence for every code with which a job can fail, and says which rule stopped it', () => {
    const list = readFileSync(new URL('../../../crates/api/assets/failures.txt', import.meta.url), 'utf8').split('\n').filter((x) => x && !x.startsWith('#')).map((x) => ({ code: x.split(' ')[0]!.replace('#', '502'), message: x.slice(x.indexOf(' ') + 1).replaceAll('#', '7') })); expect(list.length).toBeGreaterThan(80);
    vi.stubGlobal('localStorage', { getItem: () => 'ms' }); renderToStaticMarkup(createElement(LangProvider, null, null)); expect(list.filter((e) => problemText(e) === e.message).map((e) => e.code)).toEqual([]);
    const rules = list.filter((e) => e.code === 'policy_denied').map(problemText); expect(rules.length).toBeGreaterThan(5); expect(new Set(rules).size).toBe(rules.length);
    expect(problemText({ code: 'item_changed', message: 'EN' })).toContain('Echoes memulakannya semula');
  });
  it('has its own sentence for each of them', () => {
    vi.stubGlobal('localStorage', { getItem: () => 'ms' }); renderToStaticMarkup(createElement(LangProvider, null, null));
    for (const code of codes) expect(problemText({ code, message: 'EN' }), code).not.toBe('EN');
    for (const kind of alerts) expect(alertText({ kind, message: 'EN' }), kind).not.toBe('EN');
    const glass = { break_glass_id: 'g', started_at: '', ended_at: 'x', minutes: 0, items_opened: 1 }, told = (more: object) => alertText({ kind: 'break_glass_opened', message: 'EN', emergency: { ...glass, ...more } });
    expect(told({})).toMatch(/selama kurang daripada seminit dan membuka 1 item\./); expect(told({ minutes: 12, items_opened: 3 })).toMatch(/selama 12 minit dan membuka 3 item\./); expect(told({ ended_at: null, items_opened: 2 })).toMatch(/setakat ini: 2 item\./);
    expect(alertText({ kind: 'worker_missing', message: '1 of 3 workers went silent without having been stopped. The others go on.' })).toContain('1 daripada 3 pekerja');
    expect(keepFor(2555)).toBe('7 tahun'); expect(actorText({ actor: null, actor_kind: 'server', actor_name: 'server operator (root)' })).toBe('Pengendali pelayan (root)');
  });
});
