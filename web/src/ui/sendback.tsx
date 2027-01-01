import { useState } from 'react';
import { doubtful, signersOf } from '../lib/access';
import { ApiError, post } from '../lib/api';
import { dateTime, languageName, sentBackText, speakerRoleName } from '../lib/format';
import { useT } from '../lib/i18n';
import { invalidate } from '../lib/query';
import { aboutSigner, type Item, type Readback, type SendBackCode, type SentBack, type Signature, type SignerRole, type Statement } from '../lib/types';
import { Icon } from './icons';
import { AreaField, Button, Dialog, Choice, Confirm, Hash, Notice, Section } from './kit';
import { Picture } from './pad';

export function useReadingText() {
  const t = useT();
  return (r: Readback) => ({ officer_read: t('Read aloud by the officer', 'Dibacakan oleh pegawai'), interpreter: t('Read through the interpreter ', 'Dibacakan melalui jurubahasa ') + (r.interpreter_name ?? ''), self_read: t('Read by the witness', 'Dibaca oleh saksi') }[r.method] + t(' in ', ' dalam bahasa ') + languageName(r.language) + ', ' + dateTime(r.at) + ', ' + r.by.name + '.');
}
/** The text and its signature say who signed; this says whether the officer had let go of the device. */
function Handed({ x }: { x: Signature }) {
  const t = useT();
  if (x.signer_role === 'officer') return null;
  return doubtful(x) ? <span className="handed doubt" data-testid="handed"><Icon name="warning" size={16} />{x.handed_over === false ? t('The device was not handed over for this signature.', 'Peranti tidak diserahkan untuk tandatangan ini.') : t('Not known whether the device was handed over.', 'Tidak diketahui sama ada peranti diserahkan.')}</span>
    : <span className="handed" data-testid="handed"><Icon name="check" size={16} />{t('Signed on a device that was handed over.', 'Ditandatangani pada peranti yang diserahkan.')}</span>;
}
export function Signatures({ list }: { list: readonly Signature[] }) {
  const t = useT();
  return <div className="signatures">{list.map((x) => <figure key={x.id}><Picture png={x.image_png_base64} alt={x.method === 'drawn' ? t('Signature of ', 'Tandatangan ') + x.signer_name : t('Thumbprint of ', 'Cap ibu jari ') + x.signer_name} /><figcaption><strong><bdi>{x.signer_name}</bdi></strong><br />{speakerRoleName(x.signer_role)}, {dateTime(x.signed_at)}<Handed x={x} /></figcaption></figure>)}</div>;
}

const LEAST = 3, MOST = 1000;
/** Sends back a statement that was read back or signed. What it costs is said first, and it holds only for the version that was on the screen. */
export function SendBack({ s, item, first, who: about = '', stale, onDone, onClose }: { s: Statement; item: Item; first: SendBackCode | ''; who?: SignerRole | ''; /** Somebody has changed it since. */ stale: boolean; onDone: (n: Statement) => void; onClose: () => void }) {
  const t = useT();
  const [seen] = useState(s);
  const [code, setCode] = useState<SendBackCode | ''>(first);
  const [signer, setSigner] = useState<SignerRole | ''>(about);
  const [reason, setReason] = useState('');
  const moved = stale || s.version !== seen.version || s.signatures.length !== seen.signatures.length;
  const who = code !== '' && aboutSigner(code), text = reason.trim(), needed = code === 'other';
  const ready = !moved && code !== '' && (!who || signer !== '') && (text ? text.length >= LEAST && text.length <= MOST : !needed);
  const send = async () => {
    try { onDone(await post<Statement>('/statements/' + seen.id + '/return', { code, ...(who ? { signer } : {}), ...(text ? { reason: text } : {}), expected_version: seen.version, expected_signatures: seen.signatures.length })); } catch (e) {
      if (!(e instanceof ApiError)) throw e;
      if (e.code === 'version_conflict' || e.code === 'seen_changed' || e.code === 'statement_locked') invalidate('/statements/' + seen.id);
      // Never sent again by itself: somebody may have signed meanwhile.
      throw e.code === 'version_conflict' || e.code === 'seen_changed' ? new ApiError(409, 'return_again', '') : e;
    }
  };
  const label: Record<SendBackCode, string> = {
    signer_refused: t('Somebody does not want to sign, or takes the signature back', 'Seseorang enggan menandatangani, atau menarik balik tandatangannya'),
    signer_unavailable: t('Somebody who has to sign has left or cannot be reached', 'Seseorang yang perlu menandatangani telah pergi atau tidak dapat dihubungi'),
    signature_invalid: t('A signature is not valid: the wrong person, or a picture that cannot be used', 'Tandatangan tidak sah: orang yang salah, atau gambar yang tidak boleh digunakan'),
    text_wrong: t('The text is wrong', 'Teksnya salah'), speaker_unclear: t('It is not clear who said something', 'Tidak jelas siapa yang menuturkan sesuatu'), other: t('Another reason', 'Sebab lain'),
  };
  return (
    <Confirm title={t('Send back for changes', 'Kembalikan untuk pembetulan')} action={t('Send back', 'Kembalikan')} ready={ready} onDone={send} onClose={onClose}>
      <div className="stack">
        {moved && <Notice tone="warn" live title={t('The statement changed meanwhile', 'Pernyataan telah berubah sementara itu')}>{t('Close this, look at it, and send it back again if it is still needed.', 'Tutup ini, lihat pernyataan itu, dan kembalikan semula jika masih perlu.')}</Notice>}
        <Choice<SendBackCode> label={t('Why?', 'Mengapa?')} value={code} onChange={setCode} options={(Object.keys(label) as SendBackCode[]).map((value) => ({ value, label: label[value] }))} />
        {who && <Choice<SignerRole> label={t('Who is it about?', 'Tentang siapa?')} value={signer} onChange={setSigner} options={signersOf(seen).map((r) => ({ value: r, label: speakerRoleName(r) }))} />}
        <AreaField label={needed ? t('What is the reason?', 'Apakah sebabnya?') : t('More about it (optional)', 'Keterangan lanjut (pilihan)')} hint={t('At least 3 characters. It stays with the statement for good.', 'Sekurang-kurangnya 3 aksara. Ia kekal bersama pernyataan ini.')} maxLength={MOST} required={needed} value={reason} onChange={(e) => setReason(e.target.value)} />
        <p>{t('A new version with the same text begins as a draft. It must be sent to review, read back and signed by everybody again.', 'Versi baharu dengan teks yang sama bermula sebagai draf. Ia perlu dihantar untuk semakan, dibacakan semula dan ditandatangani semula oleh semua.')}{seen.signatures.length > 0 && ' ' + t('The signatures given so far stay on record but no longer count.', 'Tandatangan yang telah diberikan kekal dalam rekod tetapi tidak lagi dikira.')}</p>
        {!item.allow_self_certify && <p><strong>{s.worked_on_by_me ? t('You have worked on this statement, so somebody else has to lock it.', 'Anda telah mengerjakan pernyataan ini, jadi orang lain perlu menguncinya.') : t('If you send it back, you cannot lock this statement. Somebody else has to.', 'Jika anda mengembalikannya, anda tidak boleh mengunci pernyataan ini. Orang lain perlu melakukannya.')}</strong></p>}
      </div>
    </Confirm>
  );
}

type What = 'refused' | 'later' | 'gone' | 'text' | 'other';
const AS_CODE: Record<Exclude<What, 'later'>, SendBackCode> = { refused: 'signer_refused', gone: 'signer_unavailable', text: 'text_wrong', other: 'other' };
/** The device came back and nobody had signed. Whoever refuses has no button for it, so the officer is asked while it is fresh. */
export function NotSigned({ role, onLater, onBack, onClose }: { role: SignerRole; onLater: () => void; onBack: (code: SendBackCode) => void; onClose: () => void }) {
  const t = useT();
  const [what, setWhat] = useState<What | ''>('');
  const who = role === 'interpreter' ? t('The interpreter', 'Jurubahasa') : t('The witness', 'Saksi');
  return (
    <Dialog title={who + t(' did not sign', ' tidak menandatangani')} onClose={onClose}>
      <form className="stack" onSubmit={(e) => { e.preventDefault(); if (what === 'later') onLater(); else if (what) onBack(AS_CODE[what]); }}>
        <p>{t('The device came back without a signature. A refusal has to be put on record.', 'Peranti dikembalikan tanpa tandatangan. Keengganan perlu direkodkan.')}</p>
        <Choice<What> label={t('What happened?', 'Apa yang berlaku?')} value={what} onChange={setWhat} options={[
          { value: 'refused', label: who + t(' does not want to sign', ' enggan menandatangani') },
          { value: 'later', label: who + t(' signs later', ' akan menandatangani kemudian') },
          { value: 'gone', label: who + t(' has left and cannot sign', ' telah pergi dan tidak dapat menandatangani') },
          { value: 'text', label: t('Something in the text is wrong', 'Ada yang salah dalam teks') },
          { value: 'other', label: t('Something else', 'Perkara lain') }]} />
        {what && <p className="muted">{what === 'later' ? t('The statement stays as it is and waits for the signature.', 'Pernyataan kekal seperti sekarang dan menunggu tandatangan.') : t('Next you see what sending it back means, and confirm it.', 'Seterusnya anda melihat apa maksud mengembalikannya, dan mengesahkannya.')}</p>}
        <div className="dialog-actions"><Button onClick={onClose}>{t('Answer later', 'Jawab kemudian')}</Button><Button type="submit" kind="primary" disabled={!what}>{t('Continue', 'Teruskan')}</Button></div>
      </form>
    </Dialog>
  );
}

/** Versions that were sent back, apart from the statement itself: nothing here counts any more. */
export function SentBackVersions({ list }: { list: readonly SentBack[] }) {
  const t = useT(), reading = useReadingText();
  return (
    <Section title={t('Earlier versions that were sent back', 'Versi terdahulu yang dikembalikan')} lead={t('They stay on record. Their signatures no longer count.', 'Semuanya kekal dalam rekod. Tandatangannya tidak lagi dikira.')}>
      <ol className="sent-back" data-testid="sent-back">{list.map((x) => (
        <li key={x.version}>
          <h3>{t('Version ', 'Versi ')}{x.version} <span className="tag bad">{t('No longer counts', 'Tidak lagi dikira')}</span></h3>
          <p><strong>{sentBackText(x)}</strong></p>
          {x.reason && <blockquote className="quoted">{x.reason}</blockquote>}
          <p className="muted small-text">{t('Sent back by ', 'Dikembalikan oleh ')}{x.by.name}, {dateTime(x.at)}</p>
          {x.readback && <p className="small-text">{reading(x.readback)}</p>}
          {x.signatures.length ? <><p className="small-text">{t('Had signed this version:', 'Telah menandatangani versi ini:')}</p><Signatures list={x.signatures} /></> : <p className="small-text">{t('Nobody had signed this version.', 'Tiada sesiapa telah menandatangani versi ini.')}</p>}
          <p className="muted small-text">{t('Fingerprint of its text (SHA-256): ', 'Cap jari digital teksnya (SHA-256): ')}<Hash value={x.content_sha256} /></p>
        </li>
      ))}</ol>
    </Section>
  );
}
