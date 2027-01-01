import { useCallback, useEffect, useState } from 'react';
import { bytes, dateTime, errorText, exact } from '../lib/format';
import { useT } from '../lib/i18n';
import { recorder } from '../lib/recorder';
import { clock } from '../lib/timing';
import { hold, whenFree } from '../lib/held';
import { dropPending, resumeFile, resumeRecordings, tidyPending, useUploads } from '../lib/uploads';
import { isAnother } from '../lib/owner';
import { canKeep, listPending, listRecordings, readRecording, recover, removeRecording, type Kept, type Pending } from '../lib/vault';
import { ApiError } from '../lib/api';
import { END, endText, missingIn, missingText, placed } from '../lib/capture';
import { Button, Confirm, LinkButton, Notice, Section } from './kit';

const MANY = 6;
/** What is wrong with a recording that is still here: it ended by itself, or a stretch is missing or silent. */
export function Flaws({ r }: { r: Pick<Kept, 'gaps' | 'mutes' | 'duration_ms' | 'stopped'> }) {
  const t = useT();
  const list = placed(missingIn(r));
  if (!r.stopped && !list.length) return null;
  return <div className="flaws">{r.stopped && <p>{t('Stopped by itself: ', 'Terhenti sendiri: ') + exact(r.stopped.at) + '. '}{endText(END[r.stopped.why])}</p>}{list.slice(0, MANY).map((m, n) => <p key={m.start_ms}>{missingText(m, false, list.slice(0, n))}</p>)}{list.length > MANY && <p>{t('And ' + (list.length - MANY) + ' more places.', 'Dan ' + (list.length - MANY) + ' tempat lagi.')}</p>}</div>;
}

/**
 * Recordings and half-sent files that are still only on this device. Nothing shows when there are none. What another tab is
 * recording or sending is named and left alone. Without a server nobody is signed in, so only dates and lengths show.
 */
export function OnThisDevice({ owner, online = true }: { owner: string; online?: boolean }) {
  const t = useT();
  const ups = useUploads();
  const [state, setState] = useState<{ mine: Kept[]; others: number; pending: Pending[] } | null>(null);
  const [error, setError] = useState<unknown>(null);
  const [drop, setDrop] = useState<Kept | null>(null);
  const read = useCallback(async () => {
    if (!canKeep()) return;
    try {
      const live = recorder.active ? recorder.get().id : null;
      const mine = (await recover(owner)).filter((r) => r.id !== live && (r.held || r.chunks > 0));
      if (mine.some((r) => r.stopped && !r.stopped.seen)) void recorder.recall(owner);
      const [{ others }, pending] = [await listRecordings(owner), await listPending(owner)];
      setState({ mine, others, pending: online ? await tidyPending(owner, pending) : pending });
      setError(null);
      if (online && !isAnother(owner)) resumeRecordings(owner, mine.filter((r) => !r.held));
    } catch (e) { setError(e); }
  }, [owner, online]);
  const settled = ups.map((u) => u.phase === 'done' || u.phase === 'failed').join();
  useEffect(() => { void read(); }, [read, ups.length, settled]);
  useEffect(() => {
    const look = () => { if (document.visibilityState === 'visible') void read(); };
    document.addEventListener('visibilitychange', look);
    return () => document.removeEventListener('visibilitychange', look);
  }, [read]);
  const busy = (state?.mine ?? []).filter((r) => r.held).map((r) => r.id).join();
  useEffect(() => {
    const stops = busy ? busy.split(',').map((id) => whenFree(id, () => void read())) : [];
    return () => stops.forEach((f) => f());
  }, [busy, read]);
  if (error) return <Notice tone="danger" actions={<Button small onClick={() => { setError(null); void read(); }}>{t('Try again', 'Cuba lagi')}</Button>}>{t('Recordings kept on this device cannot be read. ', 'Rakaman pada peranti ini tidak dapat dibaca. ')}{errorText(error)}</Notice>;
  if (!state) return null;
  const sending = new Set(ups.map((u) => u.recordingId));
  const mine = state.mine.filter((r) => !sending.has(r.id));
  const pending = state.pending.filter((p) => !ups.some((u) => u.name === p.name && u.phase !== 'failed'));
  if (!mine.length && !pending.length && !state.others) return null;
  const save = async (r: Kept) => {
    const url = URL.createObjectURL(await readRecording(owner, r.id));
    const a = document.createElement('a');
    a.href = url; a.download = 'echoes-recording' + (r.mime.includes('mp4') ? '.m4a' : '.webm'); a.click();
    setTimeout(() => URL.revokeObjectURL(url), 60_000);
  };
  const remove = async (id: string) => {
    const h = await hold(id);
    if (!h) throw new ApiError(400, 'held_elsewhere', '');
    try { await removeRecording(owner, id); } finally { h.release(); }
    await read();
  };
  const elsewhere = (r: Kept) => (r.state === 'recording' ? t('Being recorded in another tab', 'Sedang dirakam di tab lain') : t('Being sent in another tab', 'Sedang dihantar di tab lain'));
  return (
    <Section title={t('Not sent yet', 'Belum dihantar')} {...(mine.length || state.others ? { lead: t('Until they are sent, recordings exist only on this device, and anyone who can use this browser can reach them. Send them before somebody else uses this device, and do not clear the browser.', 'Sehingga dihantar, rakaman hanya ada pada peranti ini, dan sesiapa yang boleh menggunakan pelayar ini boleh mencapainya. Hantar sebelum orang lain menggunakan peranti ini, dan jangan kosongkan data pelayar.') } : {})}>
      {(mine.length > 0 || pending.length > 0) && <ul className="ledger">
        {mine.map((r) => (
          <li key={r.id}>
            <div className="ledger-main"><p>{(online && r.destination?.title) || t('Recording of ', 'Rakaman pada ') + dateTime(r.created_at)}</p><p className="muted small-text">{r.held ? elsewhere(r) : clock(r.duration_ms) + ', ' + bytes(r.bytes)}</p>{!r.held && <Flaws r={r} />}</div>
            {online && !r.held && <div className="actions"><LinkButton small kind="primary" href={'/add?how=record&recording=' + r.id}>{t('Send it', 'Hantar')}</LinkButton><Button small icon="download" onClick={() => void save(r).catch(setError)}>{t('Save a copy', 'Simpan salinan')}</Button><Button small kind="quiet" icon="trash" aria-label={t('Delete this recording', 'Padam rakaman ini')} onClick={() => setDrop(r)} /></div>}
          </li>
        ))}
        {online && pending.map((p) => (
          <li key={p.id}>
            <div className="ledger-main"><p>{p.name}</p><p className="muted small-text">{t('Sending stopped part-way. Choose the same file again and it carries on from there.', 'Penghantaran terhenti separuh jalan. Pilih fail yang sama dan ia akan bersambung dari situ.')}</p></div>
            <div className="actions"><label className="btn small primary file-btn"><span>{t('Choose the file', 'Pilih fail')}</span><input type="file" className="sr" onChange={(e) => { const f = e.target.files?.[0]; if (f) resumeFile(owner, p, f); }} /></label><Button small kind="quiet" onClick={() => void dropPending(owner, p).then(read, setError)}>{t('Cancel it', 'Batalkan')}</Button></div>
          </li>
        ))}
      </ul>}
      {!online && mine.length > 0 && <p className="muted">{t('Sign in to send, save or delete them.', 'Log masuk untuk menghantar, menyimpan atau memadamnya.')}</p>}
      {state.others > 0 && <p className="muted">{t(state.others + (state.others === 1 ? ' recording on this device belongs to someone else. They need to sign in here to send it.' : ' recordings on this device belong to someone else. They need to sign in here to send them.'), state.others + ' rakaman pada peranti ini milik orang lain. Mereka perlu log masuk di sini untuk menghantarnya.')}</p>}
      {drop && <Confirm title={t('Delete this recording', 'Padam rakaman ini')} action={t('Delete for good', 'Padam selamanya')} danger onClose={() => setDrop(null)} onDone={() => remove(drop.id)}><p>{t('It has not been sent. There is no other copy.', 'Ia belum dihantar. Tiada salinan lain.')}</p></Confirm>}
    </Section>
  );
}
