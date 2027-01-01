// Sample data for the mock server. Invented people and events; used in development and tests only.
import type { AuditEntry, Department, Grant, Item, ModelCall, Segment, Statement, Template, User, Workspace, SourceWarning } from '../src/lib/types.ts';

export const NOW = Date.now();
export const iso = (minutesAgo: number) => new Date(NOW - minutesAgo * 60_000).toISOString();
export const hex = (seed: string) => { let h = 2166136261; let out = ''; for (let i = 0; out.length < 64; i++) { h = Math.imul(h ^ (seed.charCodeAt(i % seed.length) + i), 16777619) >>> 0; out += h.toString(16).padStart(8, '0'); } return out.slice(0, 64); };
const id = (n: number) => '00000000-0000-4000-8000-' + String(n).padStart(12, '0');

export const D = { enforcement: id(1), legal: id(2) };
export const U = { admin: id(11), aisyah: id(12), badrul: id(13), chong: id(14), devi: id(15) };
export const W = { case: id(21), sealed: id(22), project: id(23) };
export const I = { interview: id(31), long: id(32), doc: id(33), working: id(34), failed: id(35), certified: id(36), damaged: id(37), scan: id(38), slides: id(39) };
export const S = { draft: id(51) };

/** Echoes knows every address; it does not tell everybody. */
export type Account = User & { email: string };
const user = (uid: string, display_name: string, email: string, extra: Partial<Account> = {}): Account => ({ id: uid, email, display_name, disabled: false, mfa_method: 'email', local_allowed: false, sso: false, invited: false, created_at: iso(90_000), last_sign_in_at: iso(300), invite_seen_by: null, ...extra });
export const users = (): Account[] => [
  user(U.admin, 'Farid Osman', 'admin@example.test'), user(U.aisyah, 'Aisyah Rahman', 'aisyah@example.test'), user(U.badrul, 'Badrul Hisham', 'badrul@example.test'),
  user(U.chong, 'Chong Mei Ling', 'chong@example.test', { mfa_method: 'totp' }), user(U.devi, 'Devi Subramaniam', 'devi@example.test', { invited: true, last_sign_in_at: null }),
];
const grant = (n: number, uid: string, scope: Grant['scope'], scope_id: string | null, role: Grant['role']): Grant => { const u = users().find((x) => x.id === uid)!; return { id: id(100 + n), user: { id: u.id, display_name: u.display_name, email: u.email, email_unverified: false, service: false }, scope, scope_id, role, source: 'manual', rule: null, created_at: iso(80_000) }; };
export const grants = (): Grant[] => [grant(1, U.admin, 'platform', null, 'admin'), grant(2, U.aisyah, 'department', D.enforcement, 'admin'), grant(3, U.badrul, 'department', D.enforcement, 'operator'), grant(4, U.chong, 'department', D.enforcement, 'viewer'), grant(5, U.aisyah, 'department', D.legal, 'viewer')];
export const departments = (): Department[] => [
  { id: D.enforcement, name: 'Enforcement', my_role: null, admin_state: 'ok', proposal: null, created_at: iso(90_000), settings: { describe_pictures: true, picture_language: 'en', ai_enabled: true, max_ai_classification: 'confidential', second_opinion: true, retention_days: 2555, allow_self_certify: false, daily_cost_cap_usd: 20, url_import_hosts: ['www.example.gov.my'], default_classification: null } },
  { id: D.legal, name: 'Legal', my_role: null, admin_state: 'ok', proposal: null, created_at: iso(90_000), settings: { describe_pictures: true, picture_language: 'en', ai_enabled: false, max_ai_classification: 'internal', second_opinion: false, retention_days: null, allow_self_certify: false, daily_cost_cap_usd: null, url_import_hosts: [], default_classification: null } },
];
const space = (sid: string, name: string, kind: Workspace['kind'], reference: string | null, extra: Partial<Workspace> = {}): Workspace => ({ id: sid, department_id: D.enforcement, name, kind, reference, sealed: false, closed: false, item_count: 0, my_role: 'viewer', created_at: iso(50_000), ...extra });
export const workspaces = (): Workspace[] => [space(W.case, 'Seri Bayu Holdings', 'case', 'ENF/2026/0147'), space(W.sealed, 'Teluk Merbau inquiry', 'case', 'ENF/2026/0151', { sealed: true }), space(W.project, 'Hotline calls, December', 'project', null)];

const LINES: [string, string, string][] = [
  ['Speaker 1', 'ms', 'Selamat pagi. Saya Badrul Hisham, pegawai penyiasat. Rakaman ini bermula pada pukul sembilan lima belas pagi.'],
  ['Speaker 1', 'ms', 'Boleh nyatakan nama penuh dan pekerjaan encik?'],
  ['Speaker 2', 'ms', 'Nama saya Tan Wei Kiat. Saya akauntan di Seri Bayu Holdings, sejak tahun dua ribu sembilan belas.'],
  ['Speaker 1', 'ms', 'Bila kali pertama encik nampak invois daripada Maju Trading?'],
  ['Speaker 2', 'en', 'I think it was early March. The invoice came by email, for four hundred and twenty thousand ringgit.'],
  ['Speaker 1', 'ms', 'Siapa yang luluskan bayaran itu?'],
  ['Speaker 2', 'ms', 'Pengarah urusan sendiri. Dia kata urgent, kena bayar before Friday.'],
  ['Speaker 2', 'zh', '他说这个是老客户,不用再检查。'],
  ['Speaker 1', 'ms', 'Ada sesiapa lain dalam bilik mesyuarat waktu itu?'],
  ['Speaker 2', 'ms', 'Ada, Puan Kavitha dari bahagian perolehan. Dia cakap dalam bahasa Tamil dengan pembekal.'],
  ['Speaker 3', 'ta', 'இந்த பில் சரியா இருக்கா என்று நான் கேட்டேன்.'],
  ['Speaker 3', 'en', 'I asked whether the bill was correct. Nobody gave me a purchase order number.'],
  ['Speaker 1', 'ms', 'Baik. Encik ada simpan salinan e-mel itu?'],
  ['Speaker 2', 'ms', 'Ada. Saya simpan dalam pendrive, dan saya boleh serahkan hari ini.'],
  ['Speaker 1', 'ms', 'Terima kasih. Kita berhenti sekejap, sekarang pukul sembilan empat puluh.'],
];
const split = (text: string, lang: string) => (lang === 'zh' ? [...text].reduce<string[]>((a, c) => { if (/[,。]/.test(c) && a.length) a[a.length - 1] += c; else a.push(c); return a; }, []) : text.split(' '));
/** Speech for `total` ms, with pauses. The same idx always gives the same words and times. */
export function speech(total: number, prefix: number): Segment[] {
  const out: Segment[] = [];
  let at = 600;
  for (let i = 0; at < total - 2500; i++) {
    const [speaker, language, text] = LINES[i % LINES.length]!;
    const tokens = split(text, language), unit = language === 'zh' ? 300 : 70;
    let s = at;
    const words = tokens.map((t) => { const e = Math.min(total - 200, s + (language === 'zh' ? unit : 120 + t.length * unit)); const w = { t, s, e }; s = e + 40; return w; });
    const doubt = i % LINES.length === 4 ? [12, 13] : i % LINES.length === 9 ? [2] : [];
    out.push({ id: id(prefix * 1_000_000 + i), idx: i, start_ms: at, end_ms: words.at(-1)!.e, speaker, language, text, words: words.map((w, k) => (doubt.includes(k) ? { ...w, d: true, ...(k === doubt[0] ? { alt: k === 12 ? 'five hundred' : 'Kavita', alt_from: 'second_model' } : { alt_span: true }) } : w)), locator: null, revision: 1, edited: false, flags: doubt.length ? ['disagreement'] : [] });
    at = words.at(-1)!.e + 700;
  }
  return out;
}
/** Now and then no time is found for a word; the API then sends null for both. */
export const untimed = (list: Segment[]): Segment[] => list.map((g, i) => (i === 1 ? { ...g, words: g.words.map((w, k) => (k === 2 ? { ...w, s: null, e: null } : w)) } : g));
export const documentText = (): Segment[] => ['Notice of inquiry', 'The Commission is looking into payments made by Seri Bayu Holdings between January and June 2026.', 'You are asked to bring the original invoices and bank slips on 12 January 2027 at 9.30 am.', 'Jumlah keseluruhan: RM420,000.00'].map((text, i) => ({ id: id(3_300_000 + i), idx: i, start_ms: null, end_ms: null, speaker: null, language: i === 3 ? 'ms' : 'en', text, words: [], locator: i === 3 ? 'body/t1/r4/c2/p1' : 'body/p' + (i + 1), revision: 1, edited: false, flags: [] }));

/** A scan of three pages. Page 3 gave no text at all, so there is no passage to go to. */
export const scanText = (): Segment[] => ['Delivery note', 'Maju Trading, 4 March 2026', 'Received by: the signature cannot be read'].map((text, i) => ({ id: id(3_800_000 + i), idx: i, start_ms: null, end_ms: null, speaker: null, language: 'en', text, words: [], locator: 'page' + (i < 2 ? 1 : 2) + '/p' + (i + 1) + '@72,90,520,130', revision: 1, edited: false, flags: [] }));
/** Two slides; words on the second were read from a picture. */
export const slideText = (): Segment[] => [['slide1/shape1/p1', 'Payments to Maju Trading'], ['slide2/shape1/p1', 'Bank slips'], ['slide2/picture1/p1', 'RM420,000.00 to Maju Trading']].map(([locator, text], i) => ({ id: id(3_900_000 + i), idx: i, start_ms: null, end_ms: null, speaker: null, language: 'en', text: text!, words: [], locator: locator!, revision: 1, edited: false, flags: [] }));
const warn = (n: number, code: string, serious: boolean, params: Record<string, unknown> = {}): SourceWarning => ({ id: id(900 + n), code, serious, params, acknowledged_by: null, acknowledged_at: null, note: null });
export const fileWarnings = (): SourceWarning[] => [warn(20, 'embedded_content_skipped', true, { count: 2 }), warn(21, 'chart_text_skipped', false)];

const item = (iid: string, title: string, extra: Partial<Item>): Item => ({
  id: iid, workspace_id: W.case, department_id: D.enforcement, title, kind: 'audio', status: 'needs_review', stage: null, progress: null, error: null, classification: 'confidential', duration_ms: 95_000, size: 1_520_044,
  language_hints: ['ms', 'en'], languages_detected: ['ms', 'en', 'zh', 'ta'], restricted: false, legal_hold: false, retention_until: iso(-3_600_000), created_by: { id: U.badrul, name: 'Badrul Hisham' }, created_at: iso(180), certified_at: null, certified_by: null,
  filename: title.toLowerCase().replace(/\W+/g, '-') + '.wav', mime: 'audio/wav', sha256: hex(iid), options: { diarize: true, second_opinion: true, translate_to: [] }, speakers: [], renditions: [], statements: [], acl: [], my_role: 'viewer', last_edited_by: null, allow_self_certify: false, jobs: [], transcript_version: 1, worked_on_by_me: false, open_warnings: 0, warnings: [], state: '', certification: null, ...extra,
});
const three = [{ label: 'Speaker 1', name: 'Badrul Hisham', role: 'officer' as const, revision: 1 }, { label: 'Speaker 2', name: null, role: null, revision: 1 }, { label: 'Speaker 3', name: null, role: null, revision: 1 }];
export const items = (): Item[] => [
  item(I.interview, 'Interview with Tan Wei Kiat', { speakers: three }),
  item(I.long, 'Meeting recording, full day', { duration_ms: 10_800_000, size: 86_400_044, speakers: three.map((s) => ({ ...s, name: null, role: null })), created_at: iso(1500) }),
  item(I.doc, 'Notice of inquiry', { kind: 'document', duration_ms: null, size: 48_211, mime: 'application/vnd.openxmlformats-officedocument.wordprocessingml.document', filename: 'notice-of-inquiry.docx', languages_detected: ['en', 'ms'], classification: 'internal', created_at: iso(2900) }),
  item(I.working, 'Call from hotline 0312', { workspace_id: W.project, status: 'processing', stage: 'transcribing', progress: 0.42, languages_detected: [], created_at: iso(4), classification: 'internal' }),
  item(I.failed, 'Voice note from supplier', { status: 'failed', stage: null, error: { code: 'no_audio', message: 'This file has no sound track, so there is nothing to transcribe.' }, languages_detected: [], created_at: iso(75) }),
  item(I.certified, 'Interview with Kavitha a/p Raman', { status: 'certified', certified_at: iso(1200), certified_by: { id: U.aisyah, name: 'Aisyah Rahman' }, certification: { id: id(3_400_000), note: null, open_marks: 0, self_certified: false }, speakers: three, created_at: iso(4300), duration_ms: 60_000 }),
  item(I.damaged, 'Phone recording, lobby', { speakers: three, created_at: iso(4400), duration_ms: 74_000, warnings: [warn(1, 'media_incomplete', true, { expected_ms: 120_000, decoded_ms: 74_000 }), warn(2, 'second_model_heard_more', true, { ranges: [[14_000, 17_500], [48_000, 52_000]] }), warn(3, 'other_audio_tracks', false, { tracks: [2] }), warn(4, 'length_not_stated', false)] }),
  item(I.scan, 'Delivery note, scanned', { kind: 'document', duration_ms: null, size: 912_004, mime: 'application/pdf', filename: 'delivery-note.pdf', languages_detected: ['en'], classification: 'internal', created_at: iso(4500), retention_until: iso(60), warnings: [warn(11, 'text_layer_unreliable', true, { pages: [2] }), warn(12, 'page_images_not_read', true, { pages: [1, 3] })] }),
  item(I.slides, 'Payments, slides', { kind: 'document', duration_ms: null, size: 1_204_551, mime: 'application/vnd.openxmlformats-officedocument.presentationml.presentation', filename: 'payments.pptx', languages_detected: ['en'], classification: 'internal', created_at: iso(4600), warnings: [warn(13, 'pictures_not_read', true, { count: 2, slides: [2] })] }),
];
const tpl = (n: number, name: string, language: string, style: Template['style'], labels: string[], opening: string, closing: string): Template => ({ id: id(70 + n), name, language, style, header_fields: labels.map((label, i) => ({ key: 'field_' + (i + 1), label, required: i < 3 })), opening, closing, built_in: true, department_id: null });
export const templates = (): Template[] => [
  tpl(1, 'Witness statement', 'en', 'qa', ['Full name', 'Identity card number', 'Occupation', 'Address'], 'This statement was recorded from me in the language I understand.', 'I have nothing more to add. The statement was read to me and it is true.'),
  tpl(2, 'Pernyataan saksi', 'ms', 'qa', ['Nama penuh', 'Nombor kad pengenalan', 'Pekerjaan', 'Alamat'], 'Pernyataan ini direkodkan daripada saya dalam bahasa yang saya fahami.', 'Saya tiada apa-apa lagi untuk ditambah. Pernyataan ini telah dibacakan kepada saya dan ia benar.'),
  tpl(3, 'Narrative statement', 'en', 'narrative', ['Full name', 'Identity card number', 'Occupation'], 'I make this statement of my own free will.', 'This is the end of my statement.'),
  tpl(4, 'Pernyataan naratif', 'ms', 'narrative', ['Nama penuh', 'Nombor kad pengenalan', 'Pekerjaan'], 'Saya membuat pernyataan ini dengan rela hati.', 'Demikian pernyataan saya.'),
];
export function draftBlocks(segs: Segment[], language: string): Statement['blocks'] {
  const q = language === 'ms' ? ['Apakah nama penuh dan pekerjaan encik?', 'Bilakah encik mula-mula melihat invois daripada Maju Trading?', 'Siapakah yang meluluskan bayaran itu?'] : ['What is your full name and occupation?', 'When did you first see the invoice from Maju Trading?', 'Who approved the payment?'];
  const a = language === 'ms' ? ['Nama saya Tan Wei Kiat. Saya akauntan di Seri Bayu Holdings sejak tahun 2019.', 'Pada awal bulan Mac. Invois itu dihantar melalui e-mel untuk RM420,000.', 'Pengarah urusan sendiri. Dia berkata bayaran perlu dibuat sebelum hari Jumaat.'] : ['My name is Tan Wei Kiat. I have been an accountant at Seri Bayu Holdings since 2019.', 'In early March. The invoice came by email, for RM420,000.', 'The managing director himself. He said it had to be paid before Friday.'];
  const from = [[2], [4], [6, 7]];
  return q.map((question, i) => ({ id: 'b' + (i + 1), type: 'qa' as const, question, answer: a[i]!, segment_ids: from[i]!.map((x) => segs[x]!.id), origin: 'ai' as const }));
}
export const modelCalls = (): ModelCall[] => [
  { id: id(81), at: iso(170), purpose: 'transcribe', provider: 'google', host: 'generativelanguage.googleapis.com', model: 'gemini-transcribe-1', prompt_id: null, prompt_version: null, prompt_sha256: null, input_sha256: hex('in1'), request_sha256: hex('rq1'), output_sha256: hex('out1'), input_tokens: 3040, output_tokens: 611, audio_ms: 95_000, cost_usd: 0.0095, latency_ms: 8120, status: 'ok', policy_decision: 'allowed', policy_reason: null, job_id: id(91), item_id: I.interview, user: { id: U.badrul, name: 'Badrul Hisham' } },
  { id: id(82), at: iso(169), purpose: 'transcribe', provider: 'google', host: 'generativelanguage.googleapis.com', model: 'gemini-3.8-flash', prompt_id: 'transcribe.check', prompt_version: '1', prompt_sha256: hex('p1'), input_sha256: hex('in1'), request_sha256: hex('rq2'), output_sha256: hex('out2'), input_tokens: 3280, output_tokens: 640, audio_ms: 95_000, cost_usd: 0.0121, latency_ms: 9320, status: 'ok', policy_decision: 'allowed', policy_reason: null, job_id: id(91), item_id: I.interview, user: { id: U.badrul, name: 'Badrul Hisham' } },
  { id: id(83), at: iso(60), purpose: 'translate', provider: 'google', host: 'generativelanguage.googleapis.com', model: 'gemini-3.8-flash', prompt_id: 'translate', prompt_version: '2', prompt_sha256: hex('p2'), input_sha256: hex('in3'), request_sha256: null, output_sha256: null, input_tokens: null, output_tokens: null, audio_ms: null, cost_usd: null, latency_ms: null, status: 'refused', policy_decision: 'denied', policy_reason: 'This department does not send restricted material to AI.', job_id: id(92), item_id: I.interview, user: { id: U.badrul, name: 'Badrul Hisham' } },
  { id: id(84), at: iso(58), purpose: 'summary', provider: 'google', host: 'generativelanguage.googleapis.com', model: 'gemini-3.8-flash', prompt_id: 'summary', prompt_version: '1', prompt_sha256: hex('p3'), input_sha256: hex('in4'), request_sha256: hex('rq4'), output_sha256: null, input_tokens: null, output_tokens: null, audio_ms: null, cost_usd: null, latency_ms: null, status: 'sent', policy_decision: 'allowed', policy_reason: null, job_id: id(93), item_id: I.interview, user: { id: U.badrul, name: 'Badrul Hisham' } },
];
export function auditTrail(): AuditEntry[] {
  const rows: [string, string | null, string | null, Record<string, unknown>, number][] = [['item.created', 'item', I.interview, { size: 1520044 }, 180], ['model.call', 'item', I.interview, { model: 'gemini-transcribe-1' }, 170], ['item.view', 'item', I.interview, {}, 160], ['segment.edited', 'segment', id(31_000_002), { rev: 2 }, 150], ['item.certified', 'item', I.certified, {}, 1200], ['blob.download', 'item', I.interview, { sha256: hex(I.interview) }, 90], ['mystery.action', null, null, {}, 80]];
  return rows.map(([action, object_type, object_id, detail, at], i) => ({ seq: i + 1, at: iso(at), department_id: D.enforcement, actor: { id: U.badrul, name: 'Badrul Hisham' }, actor_kind: 'user' as const, actor_name: 'Badrul Hisham', action, object_type, object_id, detail, request_id: 'req-' + (i + 1), entry_hash: hex('e' + (i + 1)), prev_hash: hex('e' + i) }))
    .concat([{ seq: rows.length + 1, at: iso(70), department_id: D.enforcement, actor: null, actor_kind: 'server', actor_name: 'server operator (root)', action: 'admin_proposal.applied', object_type: 'department', object_id: D.enforcement, detail: {}, request_id: 'req-s', entry_hash: hex('e' + (rows.length + 1)), prev_hash: hex('e' + rows.length) } as unknown as never]).reverse();
}
