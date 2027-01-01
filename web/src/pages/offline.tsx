import { useEffect } from 'react';
import { useT } from '../lib/i18n';
import { lastOwner } from '../lib/owner';
import { Mark } from '../ui/icons';
import { Button, Notice, PageHead } from '../ui/kit';
import { OnThisDevice } from '../ui/device';
import { RecordingAlarm } from '../ui/alarm';
import { RecorderPanel, useRecorder } from '../ui/recorder';
import { LanguageSwitch } from '../ui/shell';

/** No server in reach. The last person to sign in here can still record; it is sent once they are signed in again. */
export function OfflinePage({ retry }: { retry: (own?: 'by itself') => Promise<void> }) {
  const t = useT();
  const owner = lastOwner();
  const r = useRecorder();
  const busy = ['starting', 'recording', 'paused', 'saving'].includes(r.state);
  useEffect(() => {
    if (busy) return;
    const go = () => void retry('by itself');
    window.addEventListener('online', go);
    const i = setInterval(go, 15_000);
    return () => { window.removeEventListener('online', go); clearInterval(i); };
  }, [retry, busy]);
  return (
    <div className="shell bare">
      <header className="topbar"><span className="wordmark"><Mark size={26} />Echoes</span><span className="spacer" /><LanguageSwitch /></header>
      <div className="alarm-bar"><RecordingAlarm /></div>
      <main className="main page narrow">
        <PageHead title={t('Echoes is out of reach', 'Echoes tidak dapat dihubungi')} lead={t('There is no network, or the server is down. This page tries again by itself.', 'Tiada rangkaian, atau pelayan tidak berfungsi. Halaman ini mencuba semula dengan sendirinya.')} />
        {!busy && <div><Button onClick={() => void retry()}>{t('Try now', 'Cuba sekarang')}</Button></div>}
        {owner ? <><RecorderPanel owner={owner} />{r.state === 'done' && !r.stopped && <Notice tone="good">{t('Saved on this device. When Echoes is back, sign in and send it from My work.', 'Disimpan pada peranti ini. Apabila Echoes pulih, log masuk dan hantar dari Kerja saya.')}</Notice>}<OnThisDevice key={r.state} owner={owner} online={false} /></>
          : <p>{t('Nobody has signed in on this device yet, so recording without the network is not available here.', 'Belum ada sesiapa log masuk pada peranti ini, jadi rakaman tanpa rangkaian tidak tersedia di sini.')}</p>}
      </main>
    </div>
  );
}
