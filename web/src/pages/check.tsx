import { useState } from 'react';
import { post } from '../lib/api';
import { bytes, dateTime } from '../lib/format';
import { hashFile } from '../lib/hash';
import { useT } from '../lib/i18n';
import { useAction } from '../lib/query';
import { Link } from '../lib/router';
import type { FileCheck } from '../lib/types';
import { Icon } from '../ui/icons';
import { CheckersHint } from '../ui/export';
import { SigningKey } from '../ui/signingkey';
import { Cut, ErrorNote, Hash, Notice, PageHead, Progress, Section } from '../ui/kit';

/** Only that nothing was found. Which of the reasons it is, nobody can tell from here. */
function NoMatch({ name, result }: { name: string; result: FileCheck }) {
  const t = useT();
  return (
    <div data-testid="no-match"><Notice tone="warn" live title={t('No match among the files you may open', 'Tiada padanan antara fail yang boleh anda buka')}>
      <p><strong>{name}</strong> ({bytes(result.size)}) {t('was not found. That alone does not show that it is false or was changed. It may be that:', 'tidak ditemui. Itu sahaja tidak menunjukkan bahawa ia palsu atau telah diubah. Kemungkinannya:')}</p>
      <ul className="bullets">
        <li>{t('it was changed, or saved again, after it was downloaded', 'ia diubah, atau disimpan semula, selepas dimuat turun')}</li>
        <li>{t('it belongs to something that you may not open', 'ia milik sesuatu yang tidak boleh anda buka')}</li>
        <li>{t('it was removed here, for example because the item was disposed of', 'ia telah dibuang di sini, contohnya kerana item itu dilupuskan')}</li>
        <li>{result.searched?.includes('reports') ? t('it is a kind of file that Echoes does not keep, such as an audit log, or a CSV or JSON report that somebody else has run', 'ia sejenis fail yang tidak disimpan oleh Echoes, contohnya log audit, atau laporan CSV atau JSON yang dijalankan oleh orang lain')
          : t('it is a report or an audit log, which are not looked through here', 'ia laporan atau log audit, yang tidak diteliti di sini')}</li>
        <li>{t('it comes from elsewhere', 'ia datang dari tempat lain')}</li>
      </ul>
      <Hash value={result.sha256} /></Notice></div>
  );
}
export default function CheckFile() {
  const t = useT();
  const [part, setPart] = useState<number | null>(null);
  const [name, setName] = useState('');
  const [result, setResult] = useState<FileCheck | null>(null);
  const act = useAction(async (f: File) => {
    setName(f.name); setResult(null); setPart(0);
    try { const sha256 = await hashFile(f, setPart); setPart(null); setResult(await post<FileCheck>('/verify-file', { sha256, size: f.size })); } finally { setPart(null); }
  });
  return (
    <div className="page narrow">
      <PageHead title={t('Check a file', 'Semak fail')} lead={t('Find out whether a file is exactly the one Echoes holds. One changed letter or second gives a different answer.', 'Ketahui sama ada fail sama tepat dengan yang disimpan dalam Echoes. Satu huruf atau saat yang berubah memberi jawapan berbeza.')} />
      <div className="drop" onDragOver={(e) => e.preventDefault()} onDrop={(e) => { e.preventDefault(); const f = e.dataTransfer.files[0]; if (f) void act.run(f); }}>
        <label className="btn primary file-btn"><Icon name="filecheck" /><span>{t('Choose a file', 'Pilih fail')}</span><input type="file" className="sr" onChange={(e) => { const f = e.target.files?.[0]; if (f) void act.run(f); e.target.value = ''; }} /></label>
        <p className="muted">{t('The file stays on this device. Its fingerprint and its exact size in bytes are sent.', 'Fail kekal pada peranti ini. Cap jari digitalnya dan saiz tepatnya dalam bait dihantar.')}</p>
      </div>
      {part !== null && <Progress value={part} label={t('Taking the fingerprint of ', 'Mengira cap jari digital ') + name} />}
      <ErrorNote error={act.error} />
      {result && (result.matches.length ? (
        <Notice tone="good" live title={t('It matches', 'Ia sepadan')}>
          <p><strong>{name}</strong> {t('is identical to:', 'sama tepat dengan:')}</p>
          <ul className="matches">{result.matches.map((m, i) => <li key={i}>{m.item_id ? <Link href={'/items/' + m.item_id}>{m.title}</Link> : m.title} <span className="muted">({m.type === 'item' ? t('original file', 'fail asal') : m.type === 'report' ? t('report', 'laporan') : m.type === 'export' ? t('exported file', 'fail eksport') : t('translated file', 'fail terjemahan')} {m.name}, {dateTime(m.at)})</span></li>)}</ul>
          <Cut shown={result.matches.length} total={result.total} />
          <Hash value={result.sha256} />
        </Notice>
      ) : (
        <NoMatch name={name} result={result} />
      ))}
      <Section title={t('Checking an evidence pack', 'Menyemak pakej bukti')} lead={t('Each pack holds a page, VERIFY.html, that checks the pack without Echoes and without a network. It gives one of seven answers.', 'Setiap pakej mengandungi halaman VERIFY.html, yang menyemak pakej itu tanpa Echoes dan tanpa rangkaian. Ia memberi satu daripada tujuh jawapan, dalam bahasa Inggeris.')}>
        <dl className="verdicts" data-testid="verdicts">
          <div><dt lang="en">Changed or damaged</dt><dd>{t('Something in the pack is not as it was signed, or cannot be read. The page says what. Do not rely on it, and ask for the pack again.', 'Ada sesuatu dalam pakej yang tidak sama seperti semasa ditandatangani, atau tidak dapat dibaca. Halaman itu menyatakan apa. Jangan bergantung kepadanya, dan minta pakej semula.')}</dd></div>
          <div><dt lang="en">Unchanged since it was signed, but NOT confirmed: the audit log that it comes from failed its check</dt><dd>{t('Nothing changed after it was signed, but when the pack was made the log behind it had been damaged or could not be checked. Do not rely on it, and ask whoever gave you the pack what was found.', 'Tiada yang berubah selepas ditandatangani, tetapi semasa pakej dibuat, log di sebaliknya telah rosak atau tidak dapat disemak. Jangan bergantung kepadanya, dan tanya pemberi pakej itu apa yang ditemui.')}</dd></div>
          <div><dt lang="en">Unchanged since it was signed, but NOT confirmed: its records contradict the audit log</dt><dd>{t('Nothing changed after it was signed, but the records in it are not what the log says. Somebody may have changed them outside Echoes. The page names each one.', 'Tiada yang berubah selepas ditandatangani, tetapi rekod di dalamnya tidak sama seperti yang dinyatakan dalam log. Seseorang mungkin telah mengubahnya di luar Echoes. Halaman itu menamakan setiap satunya.')}</dd></div>
          <div><dt lang="en">Not signed by this Echoes. The contents match the signature, but the signature was made with another key.</dt><dd>{t('Nothing changed after it was signed, but the signer is not the one whose fingerprint was entered. Check that the fingerprint was typed correctly. If it was, the pack does not come from here: do not rely on it.', 'Tiada yang berubah selepas ditandatangani, tetapi penandatangannya bukan pemilik cap jari digital yang dimasukkan. Pastikan cap jari digital itu ditaip dengan betul. Jika betul, pakej itu bukan dari sini: jangan bergantung kepadanya.')}</dd></div>
          <div><dt lang="en">Complete and unchanged since it was signed, but the signer is NOT confirmed</dt><dd>{t('Nothing changed after it was signed, but anyone can sign a pack. Enter the fingerprint shown below on that page to find out who did.', 'Tiada yang berubah selepas ditandatangani, tetapi sesiapa sahaja boleh menandatangani pakej. Masukkan cap jari digital yang ditunjukkan di bawah pada halaman itu untuk mengetahui siapa.')}</dd></div>
          <div><dt lang="en">Genuine, but not fully checked: unchanged and signed by this Echoes, but the audit log does not say enough about some of its records</dt><dd>{t('The pack comes from here and nothing changed after it was signed. For some records the log holds too little to compare them with, for example because they were made with an earlier version of Echoes. The page names them. Nothing speaks against them, but it is not shown that nobody changed them before the pack was signed.', 'Pakej ini datang dari sini dan tiada yang berubah selepas ditandatangani. Bagi sebahagian rekod, log tidak mempunyai maklumat yang cukup untuk dibandingkan, contohnya kerana rekod itu dibuat dengan versi Echoes yang terdahulu. Halaman itu menamakannya. Tiada apa-apa yang menyangkalnya, tetapi tiada bukti bahawa tiada sesiapa mengubahnya sebelum pakej ditandatangani.')}</dd></div>
          <div><dt lang="en">Complete, unchanged and signed by this Echoes</dt><dd>{t('The fingerprint that was entered is the one that signed the pack. The page also says whether the text is certified, by whom, and with which warnings.', 'Cap jari digital yang dimasukkan sama dengan yang menandatangani pakej. Halaman itu juga menyatakan sama ada teks disahkan, oleh siapa, dan dengan amaran apa.')}</dd></div>
        </dl>
        <h3>{t('Fingerprint of this Echoes', 'Cap jari digital Echoes ini')}</h3>
        <SigningKey />
        <CheckersHint />
      </Section>
    </div>
  );
}
