import { useState, type ReactNode } from 'react';
import { useT } from '../lib/i18n';
import { recorder } from '../lib/recorder';
import { hasUnsaved } from '../lib/router';
import { isSendingBatch } from '../lib/batch';
import { isSending, sendingNow } from '../lib/uploads';
import { canKeep, listRecordings } from '../lib/vault';
import { Button, Dialog, ErrorNote, Notice } from './kit';

/** Before something is made again that a person has typed in and not saved. The words are kept in any case; children say where. */
export function ReplaceDialog({ action, go, onClose, children }: { action: string; go: () => void; onClose: () => void; children: ReactNode }) {
  const t = useT();
  return (
    <Dialog title={t('What you typed is not saved', 'Apa yang anda taip belum disimpan')} onClose={onClose}>
      <p>{children}</p>
      <div className="dialog-actions"><Button onClick={() => { onClose(); go(); }}>{action}</Button><Button kind="primary" onClick={onClose}>{t('Go back and save it', 'Kembali dan simpan')}</Button></div>
    </Dialog>
  );
}
/** The same, inside a dialog that asks for the action anyway. */
export function NotSaved({ on, children }: { on: boolean; children: ReactNode }) {
  const t = useT();
  return on ? <div data-testid="not-saved"><Notice tone="warn" title={t('What you typed is not saved', 'Apa yang anda taip belum disimpan')}>{children}</Notice></div> : null;
}

/** What would be cut short by signing out now. */
export const beforeLeaving = () => ({ recording: recorder.active, unsaved: hasUnsaved(), sending: isSending() || isSendingBatch() });
export type Unfinished = ReturnType<typeof beforeLeaving> & { /** A recording stopped by itself and nobody has said that they have seen it. */ stopped: boolean; /** Recordings that are only on this device. Null when the device does not say. */ kept: number | null };
/** The same, with what stays behind on this device. */
export async function unfinished(owner: string): Promise<Unfinished> {
  const now = beforeLeaving(), snap = recorder.get(), busy = sendingNow();
  const mine = canKeep() ? await listRecordings(owner).then((x) => x.mine, () => null) : [];
  return { ...now, stopped: !!snap.stopped, kept: mine && mine.filter((r) => r.state === 'ready' && r.chunks > 0 && !busy.has(r.id)).length };
}

/** Asks before work is cut short, and says plainly when signing out did not work. */
export function SignOutDialog({ why, failed, leave, onClose }: { why: Unfinished; failed: unknown; leave: () => Promise<void>; onClose: () => void }) {
  const t = useT();
  const [error, setError] = useState<unknown>(failed);
  const [busy, setBusy] = useState(false);
  const [stored, setStored] = useState(true);
  const go = async () => {
    setBusy(true); setError(null); setStored(true);
    try { await recorder.keep(); } catch { setStored(false); setBusy(false); return; }
    try { await leave(); } catch (e) { setError(e); setBusy(false); }
  };
  const recording = why.recording && recorder.active;
  return (
    <Dialog title={error ? t('You are still signed in', 'Anda masih log masuk') : t('Before you sign out', 'Sebelum anda log keluar')} onClose={onClose}>
      {error ? <><p>{t('Echoes could not end your session. Until it does, anyone who uses this browser can carry on as you. Try again, or lock this device.', 'Echoes tidak dapat menamatkan sesi anda. Selagi belum, sesiapa yang menggunakan pelayar ini boleh terus sebagai anda. Cuba lagi, atau kunci peranti ini.')}</p><ErrorNote error={error} /></> : (
        <ul className="plain-list">
          {why.recording && <li><strong>{t('A recording is running', 'Rakaman sedang berjalan')}</strong><p>{t('It is stopped and kept on this device. You can send it after you sign in again.', 'Ia dihentikan dan disimpan pada peranti ini. Anda boleh menghantarnya selepas log masuk semula.')}</p></li>}
          {why.stopped && <li><strong>{t('A recording stopped by itself', 'Rakaman terhenti sendiri')}</strong><p>{t('You have not said yet that you have seen it. It is announced again when you sign in on this device.', 'Anda belum menyatakan bahawa anda sudah maklum. Ia diumumkan sekali lagi apabila anda log masuk pada peranti ini.')}</p></li>}
          {why.kept === null && <li><strong>{t('It is not known whether recordings are left on this device', 'Tidak diketahui sama ada masih ada rakaman pada peranti ini')}</strong><p>{t('This browser does not let Echoes look now. If you recorded something here, make sure that it was sent.', 'Pelayar ini tidak membenarkan Echoes menyemaknya sekarang. Jika anda pernah merakam di sini, pastikan ia telah dihantar.')}</p></li>}
          {why.kept !== null && why.kept > 0 && <li><strong>{why.kept === 1 ? t('A recording has not been sent', 'Satu rakaman belum dihantar') : t(why.kept + ' recordings have not been sent', why.kept + ' rakaman belum dihantar')}</strong><p>{t('There is no other copy than the one on this device, and only you can send it, after signing in here again. Send it now if somebody else is going to use this device.', 'Tiada salinan lain selain pada peranti ini, dan hanya anda boleh menghantarnya, selepas log masuk semula di sini. Hantar sekarang jika orang lain akan menggunakan peranti ini.')}</p></li>}
          {why.unsaved && <li><strong>{t('Something on this page is not saved', 'Ada sesuatu pada halaman ini yang belum disimpan')}</strong><p>{t('It is lost when you sign out.', 'Ia akan hilang apabila anda log keluar.')}</p></li>}
          {why.sending && <li><strong>{t('A file is still being sent', 'Fail masih sedang dihantar')}</strong><p>{t('Sending stops. After you sign in again it carries on from where it was.', 'Penghantaran berhenti. Selepas anda log masuk semula, ia bersambung dari tempat ia terhenti.')}</p></li>}
        </ul>
      )}
      {!stored && <p className="field-error" role="alert">{t('The end of the recording could not be stored. Free some space on this device, then try again.', 'Bahagian akhir rakaman tidak dapat disimpan. Kosongkan ruang pada peranti ini, kemudian cuba lagi.')}</p>}
      <div className="dialog-actions"><Button onClick={onClose}>{t('Stay signed in', 'Kekal log masuk')}</Button><Button kind="primary" busy={busy} onClick={() => void go()}>{error ? t('Try again', 'Cuba lagi') : recording ? t('Stop, keep it and sign out', 'Berhenti, simpan dan log keluar') : t('Sign out', 'Log keluar')}</Button></div>
    </Dialog>
  );
}
