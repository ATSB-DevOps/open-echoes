import { useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { useT } from '../lib/i18n';
import { recorder } from '../lib/recorder';
import { holdPage } from '../lib/router';
import { clock } from '../lib/timing';
import { Button, Notice } from './kit';
import { useRecorder } from './recorder';

/**
 * Lies over the whole page while someone else may be looking at it. The page underneath stays as it was, but it is hidden,
 * silent and out of reach. It is a modal dialog that cannot be dismissed, so it also covers any dialog that was open.
 */
export function Cover({ children }: { children: ReactNode }) {
  const t = useT();
  const ref = useRef<HTMLDialogElement>(null);
  useLayoutEffect(() => {
    const d = ref.current!, before = document.activeElement, title = document.title;
    const show = () => { if (!d.open) d.showModal(); };
    const stay = (e: Event) => e.preventDefault();
    // Browsers let a second Escape close any dialog, whatever the page says. This tells them not to; the key itself is held back for those that do not know the word.
    d.setAttribute('closedby', 'none');
    const key = (e: KeyboardEvent) => { if (e.key === 'Escape') e.preventDefault(); };
    window.addEventListener('keydown', key, true);
    show(); holdPage(true);
    d.addEventListener('cancel', stay); d.addEventListener('close', show);
    // Silent, and it stays silent: a play key on a keyboard or a headset starts the sound again without asking the page.
    const hush = (e: Event) => { if (e.target instanceof HTMLMediaElement) e.target.pause(); };
    document.addEventListener('play', hush, true);
    document.querySelectorAll<HTMLMediaElement>('audio, video').forEach((m) => m.pause());
    return () => {
      document.removeEventListener('play', hush, true);
      window.removeEventListener('keydown', key, true); d.removeEventListener('cancel', stay); d.removeEventListener('close', show);
      d.close(); holdPage(false); document.title = title;
      // The page can take the focus again only once it is no longer hidden.
      requestAnimationFrame(() => { if (before instanceof HTMLElement && before.isConnected) before.focus(); });
    };
  }, []);
  return <dialog className="cover" ref={ref} aria-label={t('Echoes is closed to others', 'Echoes ditutup kepada orang lain')}>{children}</dialog>;
}

/** A recording outlives the session. It must never go on unseen. */
export function RecordingNote() {
  const t = useT();
  const r = useRecorder();
  const [seen] = useState(() => recorder.active);
  const [failed, setFailed] = useState(false);
  if (!seen) return null;
  if (!recorder.active) return r.stopped ? null : <Notice tone="good" live>{t('The recording is saved on this device. It can be sent after signing in.', 'Rakaman disimpan pada peranti ini. Ia boleh dihantar selepas log masuk.')}</Notice>;
  return (
    <Notice tone={failed ? 'danger' : 'warn'} live title={t('A recording is running', 'Rakaman sedang berjalan')} actions={<Button small kind="primary" icon="stop" busy={r.state === 'saving' && !failed} onClick={() => { setFailed(false); recorder.keep().catch(() => setFailed(true)); }}>{t('Stop and save', 'Berhenti dan simpan')}</Button>}>
      {failed ? t('The end of it could not be stored. Free some space on this device, then try again.', 'Bahagian akhirnya tidak dapat disimpan. Kosongkan ruang pada peranti ini, kemudian cuba lagi.') : <span className="tnum">{clock(r.saved_ms)}</span>}
    </Notice>
  );
}
