import { encode } from 'uqr';
import { useT } from '../lib/i18n';
import type { Enrolment } from '../lib/types';
import { Copy } from './kit';

export function Qr({ text }: { text: string }) {
  const t = useT();
  const { data, size } = encode(text, { border: 0 });
  const d = data.flatMap((row, y) => row.map((on, x) => (on ? 'M' + x + ' ' + y + 'h1v1h-1z' : ''))).join('');
  return <svg className="qr" viewBox={'0 0 ' + size + ' ' + size} role="img" aria-label={t('QR code for your authenticator app', 'Kod QR untuk aplikasi pengesah anda')} shapeRendering="crispEdges"><path d={d} /></svg>;
}
export function EnrolHelp({ enrol }: { enrol: Enrolment }) {
  const t = useT();
  return (
    <>
      <p>{t('Scan this with an authenticator app such as Google Authenticator, Microsoft Authenticator or 2FAS. You will need the app each time you sign in.', 'Imbas ini dengan aplikasi pengesah seperti Google Authenticator, Microsoft Authenticator atau 2FAS. Anda memerlukan aplikasi itu setiap kali log masuk.')}</p>
      <Qr text={enrol.totp_uri} />
      <div className="stack"><p>{t('No camera? Type this key into the app:', 'Tiada kamera? Taip kunci ini ke dalam aplikasi:')}</p><p className="hash">{enrol.totp_secret.replace(/(.{4})/g, '$1 ').trim()}</p><Copy text={enrol.totp_secret} label={t('Copy key', 'Salin kunci')} /></div>
    </>
  );
}
