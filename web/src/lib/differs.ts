import { say } from './i18n';
import { warningName } from './warnings';

/** How the message begins: now, and as an earlier server wrote it. */
const LEADS: readonly (readonly [string, string])[] = [
  ['The records of this item contradict the audit log.', 'Rekod item ini bercanggah dengan log audit.'],
  ['No pack can be made until this is looked into.', 'Pakej tidak boleh dibuat sehingga perkara ini disiasat.'],
];
const LOG = ' tidak sama dengan yang dinamakan dalam log audit';
const KINDS: Record<string, string> = { 'read-backs': 'Pembacaan semula', signatures: 'Tandatangan', 'speaker confirmations': 'Pengesahan penutur', 'removed speaker marks': 'Tanda penutur yang dibuang', 'speaker names': 'Nama penutur' };
const WHOLE: Record<string, string> = {
  'The report of the recording device is not the one that the audit log names.': 'Laporan peranti rakaman' + LOG + '.',
  'The original file is not the one that the audit log names.': 'Fail asal' + LOG + '.',
  'The item is not in the case that the audit log names.': 'Item ini tidak berada dalam kes yang dinamakan dalam log audit.',
  'The masking list differs from the audit record.': 'Senarai penyamaran berbeza daripada rekod audit.',
  'The original file is not the one that the record of the item names.': 'Fail asal tidak sama dengan yang dinamakan dalam rekod item.',
  'The certificate is about another text than the present one.': 'Pengesahan ini mengenai teks yang lain, bukan teks yang ada sekarang.',
  'The certificate of the disposal is missing. The audit log names it.': 'Sijil pelupusan tiada. Log audit menamakannya.',
  'The signature of the certificate of the disposal is wrong.': 'Tandatangan pada sijil pelupusan tidak betul.',
  'The certificate of the disposal is about another item.': 'Sijil pelupusan ini mengenai item lain.',
  'The audit log does not hold the disposal.': 'Pelupusan ini tiada dalam log audit.',
  'The certificate of the disposal is not the one that the audit log names.': 'Sijil pelupusan' + LOG + '.',
  'The item is not the one that the certificate of the disposal describes.': 'Item ini bukan item yang diterangkan dalam sijil pelupusan.',
};
/** What the server calls one record, in Malay. Null for a name that is new. */
function record(name: string): string | null {
  const m = /^The (certificate|statement|model call|rendition|record) (\S+)$/.exec(name), pass = /^Pass (\S+) of the transcript with its revisions$/.exec(name);
  const signs = /^The list of flags and word times of pass (\S+) of the transcript$/.exec(name);
  if (signs) return 'Senarai tanda dan masa perkataan bagi pusingan ' + signs[1] + ' transkrip';
  if (pass) return 'Pusingan ' + pass[1] + ' transkrip bersama pindaannya';
  if (m) return ({ certificate: 'Pengesahan ', statement: 'Pernyataan ', 'model call': 'Panggilan model ', rendition: 'Terjemahan atau ringkasan ', record: 'Rekod ' }[m[1]!] ?? '') + m[2];
  return { 'The record of the item': 'Rekod item', 'The record of the speakers': 'Rekod penutur', 'The picture history': 'Sejarah gambar', 'The list of warnings': 'Senarai amaran' }[name] ?? null;
}
const STATES: readonly (readonly [RegExp, string])[] = [
  [/^(.+) is not what the audit log says it was after its last change\.$/, ' tidak sama seperti yang dinyatakan dalam log audit selepas perubahan terakhirnya.'],
  [/^(.+) is missing\. The audit log names it\.$/, ' tiada. Log audit menamakannya.'],
  [/^(.+) is not in the audit log\.$/, ' tiada dalam log audit.'],
  [/^(.+) was changed between two entries of the audit log\.$/, ' telah diubah di antara dua catatan log audit.'],
];
/** One sentence of the server about a record that contradicts the audit log. */
export function differText(x: string): string {
  if (WHOLE[x]) return say(x, WHOLE[x]);
  for (const [re, ms] of STATES) { const m = re.exec(x), name = m && record(m[1]!); if (name) return say(x, name + ms); }
  let m;
  if ((m = /^The warnings about the source are not the ones that the audit log names: (.+)\.$/.exec(x))) { const names = m[1]!.split(', ').map(warningName).join(', '); return say('The warnings about the source are not the ones that the audit log names: ' + names + '.', 'Amaran tentang sumber' + LOG + ': ' + names + '.'); }
  if ((m = /^The acknowledgement of the warning (.+) is not the one that the audit log names\.$/.exec(x))) { const name = warningName(m[1]!); return say('The acknowledgement of the warning "' + name + '" is not the one that the audit log names.', 'Pengambilan maklum bagi amaran "' + name + '"' + LOG + '.'); }
  if ((m = /^The audit log does not hold the certificate of (\S+)\.$/.exec(x))) return say(x, 'Pengesahan pada ' + m[1] + ' tiada dalam log audit.');
  if ((m = /^The audit log names another number of words in dispute for the certificate of (\S+)\.$/.exec(x))) return say(x, 'Log audit menamakan bilangan lain bagi perkataan yang dipertikaikan dalam pengesahan pada ' + m[1] + '.');
  if ((m = /^The versions of the statement (\S+) that were sent back are not/.exec(x))) return say(x, 'Versi yang dikembalikan bagi pernyataan ' + m[1] + LOG + '.');
  if ((m = /^The locked statement (\S+) was changed\.$/.exec(x))) return say(x, 'Pernyataan ' + m[1] + ' yang dikunci telah diubah.');
  if ((m = /^The signature of the locked statement (\S+) is wrong\.$/.exec(x))) return say(x, 'Tandatangan pada pernyataan ' + m[1] + ' yang dikunci tidak betul.');
  if ((m = /^The audit log does not hold the lock of the statement (\S+)\.$/.exec(x))) return say(x, 'Penguncian pernyataan ' + m[1] + ' tiada dalam log audit.');
  if ((m = /^The (.+) of the statement (\S+) are not/.exec(x)) && KINDS[m[1]!]) return say(x, KINDS[m[1]!] + ' bagi pernyataan ' + m[2] + LOG + '.');
  return x;
}
/** Why the server refused something: the records differ from the audit log. It writes one sentence for each difference. */
export function differsText(message: string): string {
  const lead = LEADS.find(([en]) => message.startsWith(en)), rest = (lead ? message.slice(lead[0].length) : message).trim();
  // "X is missing. The audit log names it." is one sentence for us.
  const each = rest ? rest.split(/(?<=\.) (?=The |Pass )(?!The audit log names it\.)/).map(differText) : [];
  return [...(lead ? [say(...lead)] : []), ...each].join(' ');
}
/** Kinds of records for which the log holds nothing to compare with. */
const MANY: Record<string, string> = { 'record of the item': 'rekod item', 'record of the speakers': 'rekod penutur', 'picture history': 'sejarah gambar', 'list of warnings': 'senarai amaran', certificates: 'pengesahan', 'passes of the transcript': 'pusingan transkrip', 'flags and word times of the transcript': 'tanda dan masa perkataan dalam transkrip', statements: 'pernyataan', 'model calls': 'panggilan model', 'translations and summaries': 'terjemahan dan ringkasan', records: 'rekod',
  'all records of the item': 'semua rekod item', 'the audit logs themselves': 'log audit itu sendiri', 'times in the report of the recording device': 'masa dalam laporan peranti rakaman', 'warnings of the last pass': 'amaran pusingan terakhir', 'notes and times of the acknowledgements': 'catatan dan masa pengambilan maklum amaran',
  'details of the read-backs': 'butiran pembacaan semula', 'read-backs and speaker marks of the statements': 'pembacaan semula dan tanda penutur dalam pernyataan' };
export const manyRecords = (kinds: readonly string[]) => kinds.map((k) => say(k, MANY[k] ?? k)).join(', ');
