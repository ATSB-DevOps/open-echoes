import { date } from '../lib/format';
import { useT } from '../lib/i18n';
import { useGet } from '../lib/query';
import type { SigningKey as Key } from '../lib/types';
import { Copy, Hash, Load } from './kit';

/** What an outsider needs to tell a pack of this Echoes from one that somebody else made. */
export function SigningKey() {
  const t = useT();
  const q = useGet<Key>('/signing-key');
  return <Load q={q}>{(k) => (
    <div className="panel stack" data-testid="signing-key">
      <p><Hash value={k.fingerprint} /></p>
      <div className="row"><Copy text={k.fingerprint} label={t('Copy the fingerprint', 'Salin cap jari digital')} /><span className="muted small-text">{t('In use since ', 'Digunakan sejak ') + date(k.since)}</span></div>
    </div>
  )}</Load>;
}
