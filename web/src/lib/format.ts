import { differsText } from './differs';
import { IN_MALAY } from './errors';
import { ApiError } from './api';
import { getLang, say } from './i18n';
import type { Alert, Classification, ItemKind, ItemStatus, ReportKind, Role, Scope, SpeakerRole, StatementStatus, StatementSummary, WorkStatus, SentBack } from './types';

const locale = () => (getLang() === 'ms' ? 'ms-MY' : 'en-MY');
const cache = new Map<string, Intl.DateTimeFormat>();
function dtf(name: string, o: Intl.DateTimeFormatOptions) {
  const k = locale() + name;
  let f = cache.get(k);
  if (!f) { f = new Intl.DateTimeFormat(locale(), o); cache.set(k, f); }
  return f;
}
/** The calendar day in Malaysia at a moment, as YYYY-MM-DD: the days of reports, retention and the log are Malaysian ones wherever the browser is. There is no summer time. */
export const dayOf = (at: number) => new Date(at + 8 * 3_600_000).toISOString().slice(0, 10);
/** A calendar day. A plain one is shown as it stands and never passes through a time zone; of a moment it is the day in Malaysia. */
export const date = (iso: string) => dtf('d', { day: 'numeric', month: 'short', year: 'numeric', timeZone: 'UTC' }).format(new Date((/^\d{4}-\d\d-\d\d$/.test(iso) ? iso : dayOf(Date.parse(iso))) + 'T00:00:00Z'));
/** A check of an audit log counts for two hours. A time that is still to come proves nothing. */
export const isRecent = (iso: string, now = Date.now()) => { const age = now - Date.parse(iso); return age > -5 * 60_000 && age <= 2 * 3_600_000; };
export const dateTime = (iso: string) => dtf('dt', { day: 'numeric', month: 'short', year: 'numeric', hour: 'numeric', minute: '2-digit', timeZoneName: 'short' }).format(new Date(iso));
export const exact = (iso: string) => dtf('x', { day: 'numeric', month: 'short', year: 'numeric', hour: 'numeric', minute: '2-digit', second: '2-digit', timeZoneName: 'short' }).format(new Date(iso));
/** The time alone when it was today, with seconds: somebody compares it with what they remember. */
export const moment = (iso: string) => (new Date(iso).toDateString() === new Date().toDateString() ? dtf('m', { hour: 'numeric', minute: '2-digit', second: '2-digit' }).format(new Date(iso)) : exact(iso));
export const dayShort = (day: string) => dtf('ds', { day: 'numeric', month: 'short', timeZone: 'UTC' }).format(new Date(day + 'T00:00:00Z'));
export const daysAgo = (n: number) => dayOf(Date.now() - n * 86_400_000);
/** The last second of a calendar day in Malaysia. */
export const endOfDay = (day: string) => new Date(day + 'T23:59:59+08:00').toISOString();

/**
 * First and last day of a period as the server gives it: moments, of which the second is the midnight after the last day.
 * Plain days stand for themselves.
 */
export function periodDays(from: string, to: string): [string, string] {
  return [from.length > 10 ? dayOf(Date.parse(from)) : from, to.length > 10 ? dayOf(Date.parse(to) - 1) : to];
}
export const period = (from: string, to: string) => { const [a, b] = periodDays(from, to).map((d) => date(d)); return a === b ? a! : a + ' - ' + b; };

export function ago(iso: string, now = Date.now()): string {
  const s = Math.floor((now - Date.parse(iso)) / 1000);
  if (s < 60) return say('just now', 'baru sahaja');
  const m = Math.floor(s / 60);
  if (m < 60) return say(m + ' min ago', m + ' min lalu');
  const h = Math.floor(m / 60);
  if (h < 24) return say(h + (h === 1 ? ' hour ago' : ' hours ago'), h + ' jam lalu');
  return dateTime(iso);
}
export const num = (n: number, digits = 0) => n.toLocaleString(locale(), { maximumFractionDigits: digits, minimumFractionDigits: digits });
export const usd = (n: number) => 'US$' + n.toLocaleString(locale(), { minimumFractionDigits: 2, maximumFractionDigits: n !== 0 && Math.abs(n) < 0.1 ? 4 : 2 });
export const percent = (part: number, digits = 1) => num(part * 100, digits) + '%';
export function bytes(n: number): string {
  if (n < 1000) return n + ' B';
  const units = ['kB', 'MB', 'GB', 'TB'];
  let i = -1;
  while (n >= 1000 && i < units.length - 1) { n /= 1000; i++; }
  return num(n, n < 10 ? 1 : 0) + ' ' + units[i];
}
export function span(seconds: number | null): string {
  if (seconds === null) return say('no data', 'tiada data');
  if (seconds > 0 && seconds < 1) return say('under 1 s', 'bawah 1 s');
  if (seconds < 60) return Math.round(seconds) + ' s';
  if (seconds < 3600) return Math.round(seconds / 60) + ' min';
  if (seconds < 86400 * 2) return num(seconds / 3600, seconds < 36000 ? 1 : 0) + say(' hours', ' jam');
  return num(seconds / 86400, seconds % 86400 < 4320 || seconds % 86400 > 82080 ? 0 : 1) + say(' days', ' hari');
}
const PROBLEMS_MS: Record<string, string> = {
  no_audio: 'Fail ini tiada bunyi, jadi tiada apa-apa untuk ditranskripsi.', media_unreadable: 'Fail ini tidak dapat dibaca sebagai audio atau video.', media_too_long: 'Rakaman ini lebih panjang daripada yang disokong.',
  file_damaged: 'Fail ini rosak dan tidak dapat dibuka.', file_empty: 'Fail ini kosong.', file_too_large: 'Fail ini terlalu besar atau terlalu panjang untuk diproses.', file_too_complex: 'Fail ini terlalu rumit untuk diproses.', image_too_large: 'Imej ini terlalu besar untuk diproses.',
  password_protected: 'Fail ini dilindungi kata laluan. Buang kata laluan dan cuba lagi.', macros_refused: 'Fail ini mengandungi makro atau kawalan aktif. Simpan tanpanya dan cuba lagi.', legacy_office: 'Ini fail Office lama atau yang dilindungi kata laluan. Simpan sebagai docx, xlsx atau pptx tanpa kata laluan.',
  unsupported_file: 'Jenis fail ini tidak disokong. Guna Word, Excel atau PowerPoint (docx, xlsx, pptx), PDF, imej, teks, Markdown, HTML, SRT atau VTT.', archive_refused: 'Fail ini mengembang kepada saiz yang tidak munasabah dan ditolak.', xml_refused: 'Fail ini mengandungi takrif XML yang tidak dibenarkan.', no_text: 'Tiada teks ditemui.', nothing_to_read: 'Item ini tiada teks.',
  no_times: 'Sari kata hanya boleh dibuat daripada rakaman.', processing_failed: 'Fail ini tidak dapat dibaca. Ia mungkin rosak atau dalam format luar biasa.', source_hash_mismatch: 'Fail yang disimpan tidak sepadan dengan cap jari digital yang direkodkan.',
  model_output_invalid: 'Model memberi jawapan yang tidak boleh digunakan.', invalid_citations: 'Model tidak menyatakan dari mana perkara itu datang, jadi tiada apa-apa disimpan.', translation_incomplete: 'Model tertinggal sebahagian teks, jadi tiada apa-apa disimpan.',
  policy_denied: 'Peraturan jabatan tidak membenarkan kandungan ini dihantar kepada AI.', internal_error: 'Ada masalah berlaku semasa memproses.', api_unreachable: 'Pelayan tidak dapat dihubungi.', worker_stopped: 'Pekerja dihentikan semasa melakukan kerja ini.',
  upload_corrupted: 'Fail yang diterima berbeza daripada yang dihantar. Hantar sekali lagi.', signature_unreadable: 'Gambar tandatangan tidak dapat dibaca.', playback_failed: 'Salinan untuk dimainkan tidak dapat dibuat.', audio_encode_failed: 'Bunyi tidak dapat disediakan untuk diproses.',
  protection_unavailable: "Perlindungan teks tidak tersedia. Echoes akan mencuba lagi.",
  model_unavailable: 'Google tidak dapat dihubungi atau tidak tersedia sekarang.', model_error: 'Model berhenti sebelum selesai.', model_key_refused: 'Google menolak kunci API. Pentadbir sistem boleh menyemaknya dalam Tetapan.',
  result_refused: 'Fail hasil tidak dibuat seperti yang dijangka, jadi ia tidak digunakan.', worker_storage: 'Pekerja tiada ruang untuk bekerja.',
  model_empty: 'Model tidak memberi apa-apa jawapan, jadi tiada apa-apa disimpan.', earlier_transcript: 'Ini milik transkrip terdahulu, jadi tiada fail dibuat daripadanya. Buat yang baharu.', rendition_stale: 'Sesuatu yang menjadi asas fail ini telah berubah sejak ia dibuat. Buat semula, atau minta yang lapuk secara jelas.',
  sandbox_unavailable: 'Ruang selamat untuk membuka fail tidak tersedia pada pelayan. Maklumkan pentadbir.', unknown_format: 'Format yang diminta tidak disokong.', unknown_job_kind: 'Pelayan tidak mengenali kerja ini.', bad_request: 'Permintaan ini tidak lengkap.', cancelled: 'Dihentikan sebelum selesai.',
  http_: 'Pelayan tidak dapat menyelesaikan langkah ini.', invalid_request: 'Pelayan menolak permintaan pekerja.', invalid_result: 'Hasil ini tidak sah, jadi ia tidak digunakan.', unavailable: 'Pangkalan data tidak menjawab sekarang. Cuba lagi sebentar lagi.',
  forbidden: 'Kerja ini tidak boleh menggunakan AI.', not_found: 'Ini tidak wujud, atau anda tidak mempunyai akses kepadanya.', version_conflict: 'Pernyataan telah diubah semasa drafnya ditulis.',
};
const NO_KEY = 'Kunci API Google belum ditetapkan.';
/** Sentences that say more than their code does: which rule stopped it is what a person has to know. */
const SAID_MS: Record<string, string> = {
  'The selected AI endpoint failed or returned an incomplete answer.': 'Pelayan AI terpilih gagal atau memberikan jawapan yang tidak lengkap.',
  'The AI destination changed. Start a new job.': 'Destinasi AI berubah. Mulakan kerja baharu.',
  'The AI server address is not allowed.': 'Alamat pelayan AI tidak dibenarkan.',
  'The AI server is busy. Echoes will try again.': 'Pelayan AI sibuk. Echoes akan mencuba lagi.',
  'AI is switched off for this installation.': 'AI dimatikan bagi seluruh sistem ini.', 'AI is switched off for this department.': 'AI dimatikan bagi jabatan ini.', 'No Google API key is set.': NO_KEY, 'No Google API key is set. A platform administrator can add one in Settings.': NO_KEY + ' Pentadbir sistem boleh menambahnya dalam Tetapan.',
  "This item's classification is above what this department allows to be sent to AI.": 'Pengelasan item ini melebihi apa yang dibenarkan oleh jabatan ini untuk dihantar kepada AI.', 'The Google key is on the free tier, whose content Google may use. Only public items can be sent.': 'Kunci Google ini menggunakan peringkat percuma, dan Google boleh menggunakan kandungannya. Hanya item umum boleh dihantar.',
  'This department has reached its AI cost limit for today.': 'Jabatan ini telah mencapai had kos AI bagi hari ini.',
};
/** Why a job failed. The server writes plain English; the codes and sentences that it can send (crates/api/assets/failures.txt) have their Malay here. */
export const problemText = (e: { code: string; message: string } | null | undefined): string | null => (e ? e.code === 'record_differs' ? differsText(e.message) : say(e.message, SAID_MS[e.message] ?? PROBLEMS_MS[/^http_\d+$/.test(e.code) ? 'http_' : e.code] ?? IN_MALAY[e.code] ?? e.message) : null);
const ALERTS_MS: Record<string, string> = {
  protection_unavailable: "Perlindungan teks tidak tersedia. Kerja yang dilindungi akan menunggu.",
  queue_stalled: 'Kerja menunggu terlalu lama dalam giliran.', worker_missing: 'Tiada pekerja yang memproses kerja.', storage_low: 'Ruang storan hampir penuh.', cost_80: 'Kos AI hari ini melebihi 80% daripada had.', cost_100: 'Satu destinasi AI telah mencapai had harian dan dihentikan.',
  restored: 'Echoes telah dipulihkan daripada sandaran. Apa yang dibuat selepas sandaran itu tiada lagi di sini. Ambil maklum jika anda mengetahuinya, dan hubungi pasukan keselamatan anda jika tidak.',
  chain_broken: 'Semakan log audit gagal: log telah diubah, atau tidak sepadan dengan salinan di luar. Biarkan sistem seperti sedia ada dan hubungi pasukan keselamatan anda.', chain_unchecked: 'Log audit tidak disemak lebih daripada dua jam. Lihat log sistem.', heads_not_saved: 'Hujung log audit yang ditandatangani tidak disimpan di luar pangkalan data selama dua hari.', sign_in_failures: 'Banyak cubaan log masuk yang gagal.', backup_old: 'Sandaran terakhir gagal, tiada, atau lebih lama daripada 26 jam.', break_glass_opened: 'Akses kecemasan telah dibuka.', storage_unwritable: 'Ruang storan tidak boleh ditulis, jadi tiada apa-apa boleh disimpan. Lihat log sistem.', clock_wrong: 'Jam pelayan ini, atau jam mesin yang berhubung dengannya, tidak betul: ada masa yang tercatat pada masa hadapan. Betulkan jam itu dahulu.',
  record_differs: 'Rekod satu item bercanggah dengan log audit. Seseorang mungkin telah mengubah pangkalan data. Biarkan sistem seperti sedia ada dan hubungi pasukan keselamatan anda.', mail_unconfirmed: 'Tetapan e-mel telah diubah dan belum disahkan oleh pentadbir sistem yang kedua.',
  settings_changed: 'Pentadbir sistem telah mengubah tetapan jabatan ini. Log audit menyatakan siapa, serta nilai lama dan nilai baharu.',
};
/** The settings of a department, as an alert names them. */
const SETTINGS_MS: Record<string, string> = {
  'automatic picture descriptions': 'huraian gambar automatik', 'picture description language': 'bahasa huraian gambar',
  'name of the department': 'nama jabatan', 'use of AI': 'penggunaan AI', 'most sensitive material AI on our own network may process': 'bahan paling sensitif untuk AI di rangkaian sendiri', 'most sensitive material that AI may process': 'bahan paling sensitif yang boleh diproses oleh AI', 'check by a second model': 'semakan oleh model kedua', 'retention period': 'tempoh simpanan',
  "certifying one's own work": 'pengesahan kerja sendiri', 'daily AI cost limit': 'had kos AI harian', 'websites for import': 'laman web untuk import', 'sensitivity chosen for new files': 'pengelasan yang dipilih untuk fail baharu',
};
/** Different troubles under one name: the backup itself, or its copy in another place. Null for a sentence that is new. */
function backupMs(message: string): string | null {
  // The second one of each is what an alert says that an earlier version raised.
  if (/copy at the other place could not be confirmed|could not be copied/.test(message)) return 'Sandaran terakhir baik, tetapi salinannya di tempat lain tidak dapat disahkan. Selagi belum disahkan, anggaplah sandaran itu akan hilang bersama pelayan ini.';
  const late = /(\d+) hours later (?:nothing has been heard of its copy|it has still not reached the other place)/.exec(message), old = /older than (\d+) hours/.exec(message);
  if (late) return 'Sandaran terakhir baik, tetapi ' + late[1] + ' jam kemudian masih tiada berita tentang salinannya di tempat lain. Penyalinan itu mungkin tersekat, atau telah terputus.';
  if (old) return 'Sandaran terakhir lebih lama daripada ' + old[1] + ' jam.';
  if (message.includes('dated in the future')) return 'Sandaran terakhir bertarikh pada masa hadapan, jadi usianya tidak diketahui. Semak jam pelayan dan buat sandaran baharu.';
  if (message.includes('the older ones are not in order')) return 'Sandaran terakhir baik, tetapi sandaran lama tidak teratur: ada yang rosak, atau ada sesuatu yang tidak dikenali di antaranya. Tiada sandaran lama dibuang sehingga seseorang menyemaknya. Log sandaran harian menamakannya.';
  if (message.startsWith('No backup has been recorded')) return 'Tiada sandaran yang direkodkan.';
  return message.startsWith('The last backup failed') ? 'Sandaran terakhir gagal.' : null;
}
/** What the server says about the backup, on the page about its health. */
export const backupText = (message: string) => say(message, backupMs(message) ?? message);
export function alertText(a: Pick<Alert, 'kind' | 'message' | 'emergency'>): string {
  const e = a.emergency;
  const item = a.kind === 'record_differs' ? /^The records of the item (\S+) contradict the audit log\./.exec(a.message) : null;
  if (item) return say(a.message, ALERTS_MS.record_differs!.replace('satu item', () => 'item ' + item[1]));
  if (a.kind === 'backup_old') return say(a.message, backupMs(a.message) ?? ALERTS_MS.backup_old!);
  const changed = a.kind === 'settings_changed' ? /^A platform administrator changed settings of this department: (.+)\. The audit log says/.exec(a.message) : null;
  if (changed) return say(a.message, ALERTS_MS.settings_changed!.replace('jabatan ini.', () => 'jabatan ini: ' + changed[1]!.split(', ').map((x) => SETTINGS_MS[x] ?? x).join(', ') + '.'));
  // The server writes the time of the backup as machines do.
  const backup = a.kind === 'restored' ? /^(Echoes was restored from a backup) at (\d{4}-\d\d-\d\dT[\d:.]+(?:Z|[+-]\d\d:\d\d))(?=\.)/.exec(a.message) : null;
  // Work goes on as long as one of them is there.
  const silent = a.kind === 'worker_missing' ? /^(\d+) of (\d+) workers went silent/.exec(a.message) : null;
  if (silent) return say(a.message, silent[1] + ' daripada ' + silent[2] + ' pekerja yang memproses kerja tidak lagi memberi khabar, walaupun tidak dihentikan. Yang lain meneruskan kerja.');
  if (backup) return say(a.message.replace(backup[0], () => backup[1] + ' of ' + dateTime(backup[2]!)), ALERTS_MS.restored!.replace('sandaran.', () => 'sandaran pada ' + dateTime(backup[2]!) + '.'));
  if (!e) return say(a.message, ALERTS_MS[a.kind] ?? a.message);
  const time = e.minutes < 1 ? 'kurang daripada seminit' : e.minutes + ' minit', which = ' Log audit menyatakan siapa, sebabnya dan item yang mana.';
  return say(a.message, (e.ended_at ? 'Pentadbir sistem mempunyai akses kecemasan kepada jabatan ini selama ' + time + ' dan membuka ' + num(e.items_opened) + ' item.' : 'Pentadbir sistem telah membuka akses kecemasan kepada jabatan ini. Dibuka dengannya setakat ini: ' + num(e.items_opened) + ' item.') + which);
}
/** The particulars of the forms that come with Echoes. Those labels are ours and follow the language of the page; whatever a department wrote itself stays as it is. */
const FIELDS: readonly (readonly [string, string])[] = [
  ['Case reference', 'Rujukan kes'], ['Full name of witness', 'Nama penuh saksi'], ['Identity card or passport number', 'No. kad pengenalan atau pasport'], ['Address', 'Alamat'], ['Occupation', 'Pekerjaan'], ['Date', 'Tarikh'],
  ['Time started', 'Masa mula'], ['Time ended', 'Masa tamat'], ['Place', 'Tempat'], ['Language spoken', 'Bahasa pertuturan'], ['Recording officer', 'Pegawai perakam'], ['Interpreter', 'Jurubahasa'],
];
export function fieldLabel(label: string): { text: string; ours: boolean } { const f = FIELDS.find((x) => x[0] === label || x[1] === label); return f ? { text: say(...f), ours: true } : { text: label, ours: false }; }
/** 2,555 days means little; 7 years does. */
export const keepFor = (days: number) => { const y = days / 365; return Number.isInteger(y) ? y + (y === 1 ? say(' year', ' tahun') : say(' years', ' tahun')) : num(days) + say(' days', ' hari'); };
export function length(ms: number): string {
  const m = Math.round(ms / 60000);
  if (m < 1) return Math.round(ms / 1000) + ' s';
  if (m < 60) return m + ' min';
  return Math.floor(m / 60) + say(' h', ' j') + (m % 60 ? ' ' + (m % 60) + ' min' : '');
}

const SPOKEN: Record<string, [string, string]> = {
  ms: ['Malay', 'Melayu'], en: ['English', 'Inggeris'], zh: ['Mandarin Chinese', 'Mandarin'], ta: ['Tamil', 'Tamil'], id: ['Indonesian', 'Indonesia'], yue: ['Cantonese', 'Kantonis'],
  bn: ['Bengali', 'Benggali'], ne: ['Nepali', 'Nepal'], my: ['Burmese', 'Burma'], th: ['Thai', 'Thai'], vi: ['Vietnamese', 'Vietnam'], hi: ['Hindi', 'Hindi'], ur: ['Urdu', 'Urdu'],
  ar: ['Arabic', 'Arab'], tl: ['Filipino', 'Filipino'], ja: ['Japanese', 'Jepun'], ko: ['Korean', 'Korea'],
};
export const LANGUAGE_CODES = Object.keys(SPOKEN);
const LANGS: Record<string, [string, string]> = {
  ...SPOKEN,
  'zh-Hant': ['Traditional Chinese', 'Cina Tradisional'],
  'fr': ['French', 'Perancis'],
  'de': ['German', 'Jerman'],
  'es': ['Spanish', 'Sepanyol'],
  'pt': ['Portuguese', 'Portugis'],
  'it': ['Italian', 'Itali'],
  'nl': ['Dutch', 'Belanda'],
  'ru': ['Russian', 'Rusia'],
  'uk': ['Ukrainian', 'Ukraine'],
  'pl': ['Polish', 'Poland'],
  'cs': ['Czech', 'Czech'],
  'ro': ['Romanian', 'Romania'],
  'hu': ['Hungarian', 'Hungary'],
  'el': ['Greek', 'Yunani'],
  'tr': ['Turkish', 'Turki'],
  'sv': ['Swedish', 'Sweden'],
  'da': ['Danish', 'Denmark'],
  'no': ['Norwegian', 'Norway'],
  'fi': ['Finnish', 'Finland'],
  'fil': ['Filipino', 'Filipino'],
};
export const MAIN_TARGETS = ['ms', 'en', 'zh', 'ta'];
export const OTHER_TARGETS = ['id', 'vi', 'th', 'tl', 'hi', 'bn', 'ne', 'my', 'ur', 'ar', 'ja', 'ko',
  'zh-Hant', 'fr', 'de', 'es', 'pt', 'it', 'nl', 'ru', 'uk', 'pl', 'cs', 'ro', 'hu', 'el', 'tr', 'sv', 'da', 'no', 'fi'];
export const otherTargets = () => [...OTHER_TARGETS].sort((a, b) => languageName(a).localeCompare(languageName(b), getLang()));
export const targetAdvice = () => say(
  'Echoes was tested most with Malay, English, Mandarin and Tamil. Have a speaker of this language check the translation.',
  'Echoes paling banyak diuji dengan bahasa Melayu, Inggeris, Mandarin dan Tamil. Minta penutur bahasa ini menyemak terjemahan.'
);
export const languageName = (code: string) => { const l = code === 'und' ? ['Language not noted', 'Bahasa tidak dicatat'] as const : LANGS[code] ?? LANGS[code.split('-')[0]!]; return l ? say(l[0], l[1]) : code; };

/** The highest level is not called restricted: in Malaysia that word (Terhad) is the lowest official level. */
export const classificationName = (c: Classification) => ({
  public: say('Public', 'Umum'), internal: say('Internal', 'Dalaman'), confidential: say('Confidential', 'Sulit'), restricted: say('Highly confidential', 'Sangat sulit'),
})[c];
export const itemStatusName = (s: ItemStatus) => ({
  uploaded: say('Waiting to start', 'Menunggu giliran'), processing: say('Being processed', 'Sedang diproses'), needs_review: say('Needs review', 'Perlu disemak'),
  certified: say('Certified', 'Disahkan'), failed: say('Could not be processed', 'Gagal diproses'), disposed: say('Disposed', 'Dilupuskan'),
})[s];
export const statementStatusName = (s: StatementStatus) => ({
  draft: say('Draft', 'Draf'), in_review: say('In review', 'Dalam semakan'), read_back: say('Read back', 'Telah dibacakan semula'), signed: say('Signed', 'Ditandatangani'), locked: say('Locked', 'Dikunci'),
})[s];
/** How far a statement is, in a list. "Signed" only when everybody has. */
export function statementState(s: Pick<StatementSummary, 'status' | 'signatures_done' | 'signatures_needed'>): string {
  const { signatures_done: done, signatures_needed: all } = s, name = statementStatusName(s.status);
  if (done === undefined || all === undefined || done >= all || (s.status !== 'signed' && s.status !== 'locked')) return name;
  const signed = say(done + ' of ' + all + ' signed', done + ' daripada ' + all + ' telah menandatangani');
  return s.status === 'signed' ? signed : name + ', ' + signed;
}
/** Why a version was sent back, as a sentence about whoever it concerns. */
export function sentBackText({ code, signer }: Pick<SentBack, 'code' | 'signer'>): string {
  const [en, ms] = { witness: ['the witness', 'saksi'], officer: ['the officer', 'pegawai'], interpreter: ['the interpreter', 'jurubahasa'], none: ['a signer', 'seorang penandatangan'] }[signer ?? 'none'] as [string, string];
  const The = 'T' + en.slice(1), A = signer ? The : 'A signer', M = ms.charAt(0).toUpperCase() + ms.slice(1);
  switch (code) {
    case 'signer_refused': return say(A + ' did not want to sign, or took the signature back.', M + ' enggan menandatangani, atau menarik balik tandatangannya.');
    case 'signer_unavailable': return say(A + ' had left or could not be reached.', M + ' telah pergi atau tidak dapat dihubungi.');
    case 'signature_invalid': return say('The signature of ' + en + ' was not valid.', 'Tandatangan ' + ms + ' tidak sah.');
    case 'text_wrong': return say('The text was wrong.', 'Teksnya salah.');
    case 'speaker_unclear': return say('It was not clear who said something.', 'Tidak jelas siapa yang menuturkan sesuatu.');
    case 'other': return say('Sent back for another reason.', 'Dikembalikan atas sebab lain.');
    default: return say('Sent back for changes.', 'Dikembalikan untuk pembetulan.');
  }
}
export const kindName = (k: ItemKind) => ({
  audio: say('Audio', 'Audio'), video: say('Video', 'Video'), document: say('Document', 'Dokumen'), image: say('Image', 'Imej'), web: say('Web page', 'Laman web'),
})[k];
export const roleName = (r: Role) => ({ viewer: say('Viewer', 'Pembaca'), operator: say('Operator', 'Pengendali'), admin: say('Admin', 'Pentadbir') })[r];
/** Who did something, for the audit log. Someone at the server's own keyboard has no account here: the server then sends "server operator (root)". */
export const actorText = (e: { actor: { name: string } | null; actor_kind: 'user' | 'service' | 'server' | 'system'; actor_name?: string | null }): string => {
  if (e.actor) return e.actor.name;
  if (e.actor_kind === 'server') { const who = /\(.*\)$/.exec(e.actor_name ?? '')?.[0]; return say('Server operator', 'Pengendali pelayan') + (who ? ' ' + who : ''); }
  return e.actor_name || (e.actor_kind === 'system' ? say('Echoes itself', 'Echoes sendiri') : e.actor_kind === 'service' ? say('Another system', 'Sistem lain') : '');
};
export const scopeName = (s: Scope) => ({ platform: say('Whole system', 'Seluruh sistem'), department: say('Department', 'Jabatan'), workspace: say('Case or project', 'Kes atau projek') })[s];
export const speakerRoleName = (r: SpeakerRole) => ({ officer: say('Officer', 'Pegawai'), witness: say('Witness', 'Saksi'), interpreter: say('Interpreter', 'Jurubahasa'), other: say('Other', 'Lain-lain') })[r];
export const workStatusName = (s: WorkStatus) => ({ queued: say('Waiting', 'Menunggu'), running: say('Working', 'Sedang berjalan'), done: say('Ready', 'Sedia'), failed: say('Failed', 'Gagal'), cancelled: say('Stopped', 'Dihentikan') })[s];

/** What a job is doing. One that waits for the provider says until when, or it would look stuck. */
export const jobStage = (j: { stage: string | null; waits_until?: string | null } | undefined): string =>
  (j?.waits_until ? say('Waiting for the AI provider until ' + dateTime(j.waits_until) + '. It goes on by itself.', 'Menunggu pembekal AI hingga ' + dateTime(j.waits_until) + '. Ia akan diteruskan sendiri.') : stageName(j ? j.stage : 'queued'));
export function stageName(code: string | null): string {
  const m: Record<string, [string, string]> = {
    queued: ['Waiting for its turn', 'Menunggu giliran'], checking: ['Checking that the file arrived whole', 'Memeriksa fail diterima dengan lengkap'], probing: ['Checking the file', 'Memeriksa fail'], extracting_audio: ['Reading the sound', 'Membaca bunyi'],
    transcribing: ['Writing down what was said', 'Menulis apa yang dituturkan'], second_check: ['Second model is checking', 'Model kedua sedang menyemak'], aligning: ['Matching words to the sound', 'Memadankan perkataan dengan bunyi'],
    reading: ['Reading the document', 'Membaca dokumen'], translating: ['Translating', 'Menterjemah'], summarising: ['Summarising', 'Meringkaskan'], drafting: ['Drafting', 'Mendraf'],
    rendering: ['Making the file', 'Menyediakan fail'], packing: ['Packing the evidence', 'Membungkus bukti'],
  };
  const v = code ? m[code] : undefined;
  return v ? say(v[0], v[1]) : say('Working', 'Sedang berjalan');
}
/** Kinds of work as the server names them. */
const JOBS: Record<string, [string, string]> = {
  describe_pictures: ['Describing pictures', 'Menghuraikan gambar'],
  ingest_media: ['Transcription', 'Transkripsi'], ingest_document: ['Reading documents', 'Membaca dokumen'], ingest_web: ['Fetching web pages', 'Mengambil laman web'], translate: ['Translation', 'Terjemahan'], translate_file: ['Translated files', 'Fail terjemahan'], summary: ['Summaries', 'Ringkasan'], extraction: ['Fact lists', 'Senarai fakta'],
  statement_draft: ['Statement drafts', 'Draf pernyataan'], export: ['Files made', 'Fail dibuat'], report: ['Reports', 'Laporan'],
};
export const jobName = (kind: string) => { const j = JOBS[kind]; return j ? say(...j) : kind.replaceAll('_', ' '); };
export const purposeName = (p: string) => ({
  describe_picture: say('Picture description', 'Penerangan gambar'),
  transcribe: say('Transcription', 'Transkripsi'), translate: say('Translation', 'Terjemahan'), summary: say('Summary', 'Ringkasan'), extract: say('Finding facts', 'Mencari fakta'), statement_draft: say('Statement draft', 'Draf pernyataan'), ocr: say('Reading scans', 'Membaca imbasan'), test: say('Connection test', 'Ujian sambungan'),
} as Record<string, string>)[p] ?? p;
export const reportName = (k: ReportKind) => ({
  usage_and_cost: say('Use and cost', 'Penggunaan dan kos'), turnaround_and_backlog: say('Turnaround and backlog', 'Tempoh siap dan tunggakan'), transcription_quality: say('Transcription quality', 'Mutu transkripsi'),
  ai_register_and_use: say('AI register and use', 'Daftar dan penggunaan AI'), access_review: say('Who has access', 'Siapa ada akses'), audit_activity: say('Audit activity', 'Aktiviti audit'),
  retention_and_disposal: say('Retention and disposal', 'Penyimpanan dan pelupusan'), evidence_status: say('Evidence status', 'Status bukti'), security_events: say('Security events', 'Peristiwa keselamatan'),
})[k];

/** Turns any failure into a sentence that says what happened and what to do. */
export function errorText(e: unknown): string {
  if (e instanceof ApiError) {
    switch (e.code) {
      case 'offline': return say('Echoes cannot be reached. Check the network and try again.', 'Echoes tidak dapat dihubungi. Semak rangkaian dan cuba lagi.');
      case 'invalid_code': return say('That code is not right. Check the newest code and try again.', 'Kod itu tidak betul. Semak kod yang terbaharu dan cuba lagi.');
      case 'mail_unavailable': return say('Echoes cannot send email right now, so it cannot send your code. Tell your administrator. People who use an authenticator app can still sign in.', 'Echoes tidak dapat menghantar e-mel sekarang, jadi kod anda tidak dapat dihantar. Maklumkan pentadbir anda. Pengguna aplikasi pengesah masih boleh log masuk.');
      case 'ticket_expired': return say('This code has expired or was tried too many times. Start again to get a new one.', 'Kod ini telah tamat tempoh atau terlalu banyak kali dicuba. Mula semula untuk mendapatkan kod baharu.');
      case 'locked_out': return say('Too many tries. Sign-in for this account is paused for a while.', 'Terlalu banyak cubaan. Log masuk akaun ini digantung seketika.') + (e.retryAfter ? ' ' + say('Try again in ', 'Cuba lagi dalam ') + span(e.retryAfter) + '.' : '');
      case 'rate_limited': return e.retryAfter ? say('Too many tries. Try again in ', 'Terlalu banyak cubaan. Cuba lagi dalam ') + span(e.retryAfter) + '.' : say('Too many requests. Wait a moment and try again.', 'Terlalu banyak permintaan. Tunggu sebentar dan cuba lagi.');
      case 'held_elsewhere': return say('This recording is in use in another tab. Finish there first.', 'Rakaman ini sedang digunakan di tab lain. Selesaikan di sana dahulu.');
      case 'other_account': return say('Someone else has signed in here meanwhile, so nothing was sent. The recording is still on this device and waits for the person it belongs to.', 'Orang lain telah log masuk di sini sementara itu, jadi tiada apa-apa dihantar. Rakaman masih ada pada peranti ini dan menunggu pemiliknya.');
      case 'recording_gone': return say('This recording is no longer on this device. If it was sent from another tab, you find it in its case or project.', 'Rakaman ini tiada lagi pada peranti ini. Jika dihantar dari tab lain, ia ada dalam kes atau projeknya.');
      case 'still_recording': return say('This recording is not finished yet.', 'Rakaman ini belum selesai.');
      case 'capture_refused': return say('The server did not accept what this device reports about the recording: when it began and ended, and where sound is missing. Nothing was sent, and the recording is still on this device. Try again. If it happens again, reload this page or tell your administrator, and do not delete the recording.', 'Pelayan tidak menerima apa yang dilaporkan oleh peranti ini tentang rakaman: bila ia bermula dan tamat, dan di mana bunyi tiada. Tiada apa-apa dihantar, dan rakaman masih ada pada peranti ini. Cuba lagi. Jika ia berulang, muat semula halaman ini atau maklumkan pentadbir anda, dan jangan padam rakaman itu.');
      case 'already_signed': return say('This signature has already been given for this version. Nothing was signed a second time. If it is wrong, send the statement back: everybody then signs the new version.', 'Tandatangan ini telah pun diberikan bagi versi ini. Tiada apa-apa ditandatangani kali kedua. Jika ia salah, kembalikan pernyataan: semua orang kemudian menandatangani versi baharu.');
      case 'signature_not_visible': return say('No signature can be seen in the picture, so nothing was signed. Clear it and sign again.', 'Tiada tandatangan kelihatan dalam gambar itu, jadi tiada apa-apa ditandatangani. Padam dan tandatangan semula.');
      case 'signature_unreadable': return say('The picture of the signature could not be read, so nothing was signed. Sign again.', 'Gambar tandatangan tidak dapat dibaca, jadi tiada apa-apa ditandatangani. Tandatangan semula.');
      case 'earlier_transcript': return say('This belongs to an earlier transcript, so no file is made of it. Make a new one.', 'Ini milik transkrip terdahulu, jadi tiada fail dibuat daripadanya. Buat yang baharu.');
      case 'rendition_stale': return say('This is out of date. Something that it was made from has changed since: the words, who is speaking, a settled word or how the text is divided. Or a line of the translation is missing. So you get no file from it. Make it again first.', 'Ini lapuk. Sesuatu yang menjadi asasnya telah berubah: perkataan, siapa yang bercakap, perkataan yang telah diputuskan atau pembahagian teks. Atau satu baris terjemahan tiada. Jadi tiada fail diberikan. Buat semula dahulu.');
      case 'record_differs': return differsText(e.message) || say('Nothing was done, because the records of this item contradict the audit log. Tell your administrator.', 'Tiada apa-apa dilakukan, kerana rekod item ini bercanggah dengan log audit. Maklumkan pentadbir anda.');
      case 'signer_not_needed': return say('This version was read back without an interpreter, so the interpreter does not sign it.', 'Versi ini dibacakan tanpa jurubahasa, jadi jurubahasa tidak menandatanganinya.');
      case 'handover_needed': return say('A witness or an interpreter can sign only after the device has been handed over to them. Use the button for that beside the statement.', 'Saksi atau jurubahasa hanya boleh menandatangani selepas peranti diserahkan kepada mereka. Guna butang untuknya di sebelah pernyataan.');
      case 'return_again': return say('Nothing was sent back, because the statement changed meanwhile. Close this and look at it first.', 'Tiada apa-apa dikembalikan, kerana pernyataan telah berubah sementara itu. Tutup ini dan lihat dahulu.');
      case 'signatures_missing': return say('It cannot be locked yet. Still to sign: ', 'Ia belum boleh dikunci. Belum menandatangani: ') + (e.signers.length ? e.signers.map((r) => speakerRoleName(r as SpeakerRole).toLocaleLowerCase()).join(', ') : say('the witness or the officer', 'saksi atau pegawai')) + '.';
      case 'item_gone': return say('What was sent is no longer on the server, or you may no longer open it. "Send again" sends all of it anew.', 'Apa yang dihantar tiada lagi pada pelayan, atau anda tidak lagi boleh membukanya. "Hantar semula" menghantar semuanya sekali lagi.');
      case 'no_words': return say('There are no words in this transcript.', 'Tiada perkataan dalam transkrip ini.');
      case 'pictures_running': return say('Pictures are already being described.', 'Gambar sedang dihuraikan.');
      case 'check_slow': return say('It was sent, but the server has not finished checking it. "Send again" asks once more, and sends nothing twice.', 'Ia telah dihantar, tetapi pelayan belum selesai memeriksanya. "Hantar semula" bertanya sekali lagi, dan tidak menghantar dua kali.');
      case 'file_gone': return say('This device could not read the file. It may have been moved or changed since it was chosen.', 'Peranti ini tidak dapat membaca fail itu. Ia mungkin telah dipindahkan atau diubah sejak dipilih.');
      case 'sent_elsewhere': return say('Another version of this file is being sent from elsewhere, so this one was not sent.', 'Versi lain bagi fail ini sedang dihantar dari tempat lain, jadi yang ini tidak dihantar.');
      // The same code for the limit of a person and that of a department. Only the sentence tells them apart.
      case 'too_many_uploads': if (e.message.startsWith('You have ')) return say(e.message, 'Anda mempunyai terlalu banyak muat naik yang belum selesai. Selesaikan atau batalkan satu dahulu.'); break;
      case 'copy_kept': return say('What the server has is not the whole recording, so the copy on this device was kept. Send it again.', 'Apa yang ada pada pelayan bukan keseluruhan rakaman, jadi salinan pada peranti ini disimpan. Hantar semula.');
      case 'revision_conflict': return say('Someone else changed this passage first. Your text is still here; compare it with theirs before saving.', 'Orang lain telah mengubah petikan ini dahulu. Teks anda masih di sini; bandingkan dengan teks mereka sebelum menyimpan.');
      case 'seen_changed': return say('Nothing was done, because something that this refers to has changed since you opened it. Look at it again, then go on.', 'Tiada apa-apa dilakukan, kerana sesuatu yang dirujuk telah berubah sejak anda membukanya. Lihat semula, kemudian teruskan.');
      case 'certify_again': return say('It was not certified. The words are the same, but meanwhile a word in dispute was settled or something else about the text was changed. Look at it again, then certify it.', 'Ia tidak disahkan. Perkataannya sama, tetapi sementara itu satu perkataan yang dipertikaikan telah diputuskan atau perkara lain tentang teks telah diubah. Lihat semula, kemudian sahkan.');
      case 'version_conflict': return say('Someone else saved this statement after you opened it. Copy what you need, then load their version.', 'Orang lain telah menyimpan pernyataan ini selepas anda membukanya. Salin apa yang perlu, kemudian muatkan versi mereka.');
      case 'hash_mismatch': return say('The file changed on the way to the server, so it was not accepted. Send it again.', 'Fail berubah semasa penghantaran, jadi ia tidak diterima. Hantar semula.');
      case 'different_file': return say('This is not the same file. Choose the one you started sending, or cancel it and start again.', 'Ini bukan fail yang sama. Pilih fail yang mula dihantar tadi, atau batalkan dan mula semula.');
      case 'empty_file': return say('This file is empty.', 'Fail ini kosong.');
      case 'speaker_unconfirmed': return say('Part of this statement rests on words whose speaker is not known. Settle who said them first.', 'Sebahagian pernyataan ini bergantung pada perkataan yang penuturnya tidak diketahui. Tentukan siapa yang menuturkannya dahulu.');
      case 'confirm_again': return say('Someone else saved this statement meanwhile. Nothing was confirmed. Look at this part again, then confirm it.', 'Orang lain telah menyimpan pernyataan ini sementara itu. Tiada apa-apa disahkan. Lihat bahagian ini semula, kemudian sahkan.');
      case 'speaker_already_clear': return say('This part no longer needs it: somebody has settled who said it.', 'Bahagian ini tidak lagi memerlukannya: seseorang telah menentukan siapa yang menuturkannya.');
      case 'speaker_unknown': return say('One of these two passages has no known speaker. Joined, its words would stand under the name of the other. Choose who is speaking there and save it, then join them.', 'Penutur salah satu daripada dua petikan ini tidak diketahui. Jika dicantum, perkataannya akan berada di bawah nama penutur yang lain. Pilih siapa yang bercakap di situ dan simpan, kemudian cantumkannya.');
      case 'speakers_differ': return say('These two passages have different speakers. Joined, the words of one would stand under the name of the other. If one of them is wrong, choose the right speaker and save it, then join them.', 'Dua petikan ini mempunyai penutur yang berbeza. Jika dicantum, perkataan seorang akan berada di bawah nama yang lain. Jika salah satunya silap, pilih penutur yang betul dan simpan, kemudian cantumkannya.');
      case 'self_certify': return say('You worked on this, so someone else must confirm it.', 'Anda telah mengerjakannya, jadi orang lain perlu mengesahkannya.');
      case 'already_acknowledged': return say('Someone has already acknowledged this warning.', 'Seseorang telah mengambil maklum tentang amaran ini.');
      case 'retention_active': return say('This item must be kept until its retention date. Change the date first if it is wrong.', 'Item ini mesti disimpan hingga tarikh simpanannya. Ubah tarikh itu dahulu jika salah.');
      case 'no_original': return say('The original of this item did not arrive whole. Please send it again.', 'Fail asal item ini tidak diterima sepenuhnya. Sila hantar semula.');
      case 'own_grant': return say('You cannot give access to yourself. Ask another administrator, or use emergency access.', 'Anda tidak boleh memberi akses kepada diri sendiri. Minta pentadbir lain, atau guna akses kecemasan.');
      case 'own_account': return say('You cannot change your own account here. Use My account.', 'Anda tidak boleh mengubah akaun sendiri di sini. Guna Akaun saya.');
      case 'access_suspended': return say('Your access is paused until an admin of the department restores it.', 'Akses anda dijeda sehingga pentadbir jabatan memulihkannya.');
      case 'warnings_open': return say('This source has a warning that nobody has acknowledged yet. Read it at the top of the page first.', 'Sumber ini mempunyai amaran yang belum diambil maklum. Baca amaran di bahagian atas halaman dahulu.');
      case 'item_certified': return say('This is certified and cannot be changed. Reopen it first.', 'Ini telah disahkan dan tidak boleh diubah. Buka semula dahulu.');
      case 'setup_token_invalid': return say('That setup code is not right. It is in the installation settings on the server.', 'Kod pemasangan itu tidak betul. Ia ada dalam tetapan pemasangan di pelayan.');
      case 'not_found': return say('This does not exist, or you do not have access to it.', 'Ini tidak wujud, atau anda tiada akses kepadanya.');
      case 'forbidden': return say(e.message || 'Your role does not allow this.', 'Peranan anda tidak membenarkan tindakan ini.');
    }
    if (e.message) return say(e.message, IN_MALAY[e.code] ?? e.message);
    return say('The server could not do this (error ' + e.status + '). Try again; if it keeps happening, tell your administrator.', 'Pelayan tidak dapat melakukannya (ralat ' + e.status + '). Cuba lagi; jika berterusan, maklumkan pentadbir anda.');
  }
  // The storage of this device.
  if (e instanceof DOMException) return e.name === 'QuotaExceededError' ? say('This device is out of space, so it could not be stored. Free some space and try again.', 'Peranti ini kehabisan ruang, jadi ia tidak dapat disimpan. Kosongkan ruang dan cuba lagi.')
    : say('This browser does not let Echoes use its storage now (' + e.name + '). Close other Echoes tabs and try again. In a private window, use a normal one.', 'Pelayar ini tidak membenarkan Echoes menggunakan storannya sekarang (' + e.name + '). Tutup tab Echoes yang lain dan cuba lagi. Jika ini tetingkap peribadi, guna tetingkap biasa.');
  const part = e instanceof Error ? /^Part (\d+) of this recording is missing$/.exec(e.message) : null;
  if (part) return say('Part ' + part[1] + ' of this recording is missing from this device.', 'Bahagian ' + part[1] + ' rakaman ini tiada pada peranti ini.');
  if (e instanceof Error && e.message === 'This recording is no longer on this device') return errorText(new ApiError(400, 'recording_gone', ''));
  if (e instanceof Error && e.message) return e.message;
  return say('Something went wrong. Try again.', 'Ada masalah berlaku. Cuba lagi.');
}
