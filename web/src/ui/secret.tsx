import type { ReactNode } from 'react';
import { useT } from '../lib/i18n';
import { Button, Copy, Dialog } from './kit';

/** A link or key that the server shows one time only. Closing needs a deliberate press. */
export function OnceOnly({ title, value, copy, children, onClose }: { title: string; value: string; copy: string; children: ReactNode; onClose: () => void }) {
  const t = useT();
  return (
    <Dialog title={title} onClose={onClose}>
      {children}
      <div className="secret"><code>{value}</code><Copy text={value} label={copy} /></div>
      <p>{t('It is shown only now. If it is lost, make a new one.', 'Ia dipaparkan sekali sahaja. Jika hilang, buat yang baharu.')}</p>
      <div className="dialog-actions"><Button kind="primary" onClick={onClose}>{t('I have it', 'Saya sudah menyimpannya')}</Button></div>
    </Dialog>
  );
}
