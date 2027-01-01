import { execFileSync } from 'node:child_process';
import { writeFileSync } from 'node:fs';
import type { Browser } from 'playwright-core';

/** Two people talking, made with espeak-ng: what the microphone of the browser hears, over and over. */
export function speech(folder: string) {
  const lines: [string, string][] = [['ms', 'Selamat pagi. Boleh encik terangkan kerja encik di syarikat itu?'], ['en-gb', 'I was the accountant. I paid the invoice in March, because the director told me to.'], ['ms', 'Siapa yang meluluskan bayaran itu?'], ['en-gb', 'Nobody. There was no approval from the board.']];
  const parts = lines.map(([voice, words], i) => { const f = folder + '/line' + i + '.wav'; execFileSync('espeak-ng', ['-v', voice, '-p', i % 2 ? '30' : '70', '-s', '150', '-w', f, words]); return f; });
  const out = folder + '/speech.wav';
  execFileSync('ffmpeg', ['-hide_banner', '-loglevel', 'error', '-y', ...parts.flatMap((f) => ['-i', f]), '-filter_complex', 'concat=n=' + parts.length + ':v=0:a=1,aresample=48000', '-ac', '1', '-c:a', 'pcm_s16le', out]);
  return out;
}
/**
 * An interview in tones. The stand-in for Google turns every tone into the same word each time, a low and a high voice into two
 * people, and its second model always mishears "invoice": so the words, the speakers and the marks are known beforehand.
 */
/** With `unknown` there are two answers in a voice so high that only the second model hears it: the worker cannot say whose they are. */
export function tones(unknown = false) {
  const rate = 16_000, wav: number[] = [], quiet = (s: number) => { for (let i = 0; i < rate * s; i++) wav.push(0); };
  const say = (words: number[]) => { for (const n of words) { const hz = n * 25; for (let i = 0; i < rate * 0.32; i++) wav.push(Math.round(Math.sin(2 * Math.PI * hz * i / rate) * 9000)); quiet(0.1); } quiet(1); };
  say([8, 9, 10, 4, 5, 6, 7]);         // low: pada bulan Mac the company was registered
  say([25, 26, 4 + 40, 27, 32, 33, 34]); // high: I saw the invoice betul selepas mesyuarat
  if (unknown) say([109, 110, 112]);   // yes tuan betul
  say([16, 17, 18, 19, 20, 21]);       // low: director signed surat itu tanpa approval
  if (unknown) say([113, 114, 111]);   // selepas mesyuarat no
  say([29, 30, 25, 26, 27, 37]);       // high: yes tuan I saw invoice semalam
  const data = Buffer.from(Int16Array.from(wav).buffer), head = Buffer.alloc(44);
  head.write('RIFF', 0); head.writeUInt32LE(36 + data.length, 4); head.write('WAVEfmt ', 8); head.writeUInt32LE(16, 16); head.writeUInt16LE(1, 20); head.writeUInt16LE(1, 22);
  head.writeUInt32LE(rate, 24); head.writeUInt32LE(rate * 2, 28); head.writeUInt16LE(2, 32); head.writeUInt16LE(16, 34); head.write('data', 36); head.writeUInt32LE(data.length, 40);
  return Buffer.concat([head, data]);
}
/** A PDF from its objects, numbered from 1; the first is the catalogue. */
function pdf(objects: (string | [string, Buffer])[]) {
  const out: Buffer[] = [Buffer.from('%PDF-1.7\n')], at: number[] = [];
  let size = out[0]!.length;
  const add = (b: Buffer) => { out.push(b); size += b.length; };
  objects.forEach((o, i) => {
    at.push(size);
    if (typeof o === 'string') add(Buffer.from((i + 1) + ' 0 obj\n' + o + '\nendobj\n', 'latin1'));
    else { add(Buffer.from((i + 1) + ' 0 obj\n<< ' + o[0] + ' /Length ' + o[1].length + ' >>\nstream\n')); add(o[1]); add(Buffer.from('\nendstream\nendobj\n')); }
  });
  const start = size;
  add(Buffer.from('xref\n0 ' + (objects.length + 1) + '\n0000000000 65535 f \n' + at.map((n) => String(n).padStart(10, '0') + ' 00000 n \n').join('') + 'trailer\n<< /Size ' + (objects.length + 1) + ' /Root 1 0 R >>\nstartxref\n' + start + '\n%%EOF\n'));
  return Buffer.concat(out);
}
const LETTER = '<html lang="en"><body style="font:18px serif;margin:60px"><h1>Syarikat Contoh Sdn Bhd</h1><p>12 March 2024</p><p>We confirm that invoice INV-0042 for RM 18,500.00 was paid to Pembekal Utama Sdn Bhd.</p><p>The payment was made without a decision of the board.</p></body></html>';
/** A letter that was saved from a computer, and the same letter as a copier gives it: a picture without any text. */
export async function letters(browser: Browser) {
  const page = await browser.newPage({ viewport: { width: 794, height: 1123 } });
  await page.setContent(LETTER);
  const typed = await page.pdf({ format: 'A4' }), picture = await page.screenshot({ type: 'jpeg', quality: 80 });
  await page.close();
  const scan = pdf(['<< /Type /Catalog /Pages 2 0 R >>', '<< /Type /Pages /Kids [3 0 R] /Count 1 >>', '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /XObject << /Scan 4 0 R >> >> /Contents 5 0 R >>',
    ['/Type /XObject /Subtype /Image /Width 794 /Height 1123 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode', picture], ['', Buffer.from('q 595 0 0 842 0 0 cm /Scan Do Q')]]);
  return { typed, scan };
}
/** A form that somebody filled in: the answers are in its fields, not in the text of the page. */
export function form() {
  const field = (name: string, value: string, y: number, look: number) => '<< /Type /Annot /Subtype /Widget /FT /Tx /T (' + name + ') /V (' + value + ') /DA (/F 12 Tf 0 g) /Rect [200 ' + y + ' 500 ' + (y + 22) + '] /P 3 0 R /F 4 /AP << /N ' + look + ' 0 R >> >>';
  const look = (value: string): [string, Buffer] => ['/Type /XObject /Subtype /Form /BBox [0 0 300 22] /Resources << /Font << /F 5 0 R >> >>', Buffer.from('/Tx BMC BT /F 12 Tf 4 6 Td (' + value + ') Tj ET EMC')];
  return pdf(['<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [6 0 R 7 0 R] /DA (/F 12 Tf 0 g) /DR << /Font << /F 5 0 R >> >> >> >>', '<< /Type /Pages /Kids [3 0 R] /Count 1 >>', '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F 5 0 R >> >> /Contents 4 0 R /Annots [6 0 R 7 0 R] >>',
    ['', Buffer.from('BT /F 16 Tf 60 780 Td (Declaration of interest) Tj /F 12 Tf 0 -60 Td (Name of the officer) Tj 0 -40 Td (Company concerned) Tj ET')], '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
    field('officer_name', 'Lim Wei Ming', 714, 8), field('company', 'Pembekal Utama Sdn Bhd', 674, 9), look('Lim Wei Ming'), look('Pembekal Utama Sdn Bhd')]);
}
export const put = (path: string, b: Buffer) => { writeFileSync(path, b); return path; };
