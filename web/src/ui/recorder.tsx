import { useEffect, useRef, useState } from 'react';
import { useT } from '../lib/i18n';
import { recorder } from '../lib/recorder';
import { clock } from '../lib/timing';
import { useRecorder } from './alarm';
import { Icon } from './icons';
import { Button, Notice, SelectField } from './kit';

export { useRecorder };

function Level({ dead }: { /** What comes in is not being stored, so it must not look well. */ dead: boolean }) {
  const bar = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (dead) { if (bar.current) bar.current.style.transform = 'scaleX(0)'; return; }
    let frame = 0, shown = 0;
    const draw = () => {
      shown = Math.max(recorder.level(), shown - 0.02);
      if (bar.current) bar.current.style.transform = 'scaleX(' + shown.toFixed(3) + ')';
      frame = requestAnimationFrame(draw);
    };
    draw();
    return () => cancelAnimationFrame(frame);
  }, [dead]);
  return <div className={'level' + (dead ? ' dead' : '')} aria-hidden="true"><div ref={bar} /></div>;
}

export function RecorderPanel({ owner }: { owner: string }) {
  const t = useT();
  const r = useRecorder();
  const [mics, setMics] = useState<MediaDeviceInfo[]>([]);
  const [mic, setMic] = useState('');
  useEffect(() => {
    const read = () => void navigator.mediaDevices?.enumerateDevices().then((d) => setMics(d.filter((x) => x.kind === 'audioinput' && x.label)), () => {});
    read();
    navigator.mediaDevices?.addEventListener('devicechange', read);
    return () => navigator.mediaDevices?.removeEventListener('devicechange', read);
  }, [r.state]);
  const problem = r.problem && {
    denied: t('Echoes may not use the microphone. Allow it in the browser: tap the icon beside the address, then Microphone.', 'Echoes tidak dibenarkan menggunakan mikrofon. Benarkan dalam pelayar: tekan ikon di sebelah alamat, kemudian Mikrofon.'),
    no_device: t('No microphone was found. Plug one in and try again.', 'Tiada mikrofon ditemui. Sambungkan mikrofon dan cuba lagi.'),
    busy: t('The microphone is in use by another program, or does not answer. Close calls and other programs that use it, then try again.', 'Mikrofon sedang digunakan oleh program lain, atau tidak bertindak balas. Tutup panggilan dan program lain yang menggunakannya, kemudian cuba lagi.'),
    gone: t('The microphone you chose is no longer there. Plug it in again, or choose another one below.', 'Mikrofon yang anda pilih tiada lagi. Sambungkannya semula, atau pilih yang lain di bawah.'),
    aborted: t('The microphone did not start, and the browser does not say why. Unplug it and plug it in again, or choose another one, then try again.', 'Mikrofon tidak dapat dimulakan, dan pelayar tidak menyatakan sebabnya. Cabut dan sambungkannya semula, atau pilih yang lain, kemudian cuba lagi.'),
    held: t('Recording did not start: this browser could not reserve it for this tab, so another tab might have changed it. Close other Echoes tabs and try again.', 'Rakaman tidak dimulakan: pelayar ini tidak dapat mengkhaskannya untuk tab ini, jadi tab lain mungkin mengubahnya. Tutup tab Echoes yang lain dan cuba lagi.'),
    storage: r.state === 'idle' ? t('This device is out of space or blocks storage, so recording did not start. Free some space and try again.', 'Peranti ini kehabisan ruang atau menyekat storan, jadi rakaman tidak dimulakan. Kosongkan ruang dan cuba lagi.')
      : t('This device is out of space or blocks storage. The last few seconds are only in memory. Free some space now, or stop and send.', 'Peranti ini kehabisan ruang atau menyekat storan. Beberapa saat terakhir hanya dalam ingatan. Kosongkan ruang sekarang, atau berhenti dan hantar.'),
    finish: t('The recording is on this device but could not be closed. Try again. If it does not help, reload this page: what is stored stays.', 'Rakaman ada pada peranti ini tetapi tidak dapat ditutup. Cuba lagi. Jika tidak berjaya, muat semula halaman ini: apa yang telah disimpan akan kekal.'),
    unsupported: t('This browser cannot record. Use a recent Chrome, Edge, Firefox or Safari, or record with another device and upload the file.', 'Pelayar ini tidak boleh merakam. Guna Chrome, Edge, Firefox atau Safari yang terkini, atau rakam dengan peranti lain dan muat naik fail.'),
    insecure: t('Browsers allow recording only over a secure address. Open Echoes with its https address, or upload a file.', 'Pelayar membenarkan rakaman hanya melalui alamat selamat. Buka Echoes dengan alamat https, atau muat naik fail.'),
  }[r.problem];
  // A chosen microphone that is gone is not asked for again.
  const picked = mics.some((m) => m.deviceId === mic) ? mic : '';
  const state = r.state === 'paused' ? t('Paused.', 'Dijeda.') : r.state === 'saving' ? t('Saving.', 'Menyimpan.') : r.stalled ? t('No sound is being stored.', 'Tiada bunyi disimpan.') : r.problem === 'storage' ? t('Recording, but this device does not store it.', 'Sedang merakam, tetapi peranti ini tidak menyimpannya.') : t('Recording.', 'Sedang merakam.');
  const lost = !!r.stalled || r.problem === 'storage';
  const live = r.state === 'recording' || r.state === 'paused';
  return (
    <div className={'recorder ' + r.state}>
      {problem && <Notice tone="danger" live actions={r.state === 'saving' && <Button small onClick={() => recorder.retry()}>{t('Try saving again', 'Cuba simpan semula')}</Button>}>{problem}</Notice>}
      {live || r.state === 'saving' ? (
        <>
          <p className="rec-time tnum" role="timer">{r.state === 'recording' && !lost && <span className="rec-dot" aria-hidden="true" />}{clock(r.saved_ms)}</p>
          <p className={lost ? 'rec-bad' : 'muted'}>{state} {t('This much sound is safely on this device.', 'Bunyi sebanyak ini selamat pada peranti ini.')}{r.channels > 1 ? ' ' + t('Two channels.', 'Dua saluran.') : ''}</p>
          {live && <Level dead={lost} />}
          {live && <div className="actions">{r.state === 'recording' ? <Button icon="pause" onClick={() => recorder.pause()}>{t('Pause', 'Jeda')}</Button> : <Button icon="mic" onClick={() => recorder.resume()}>{t('Carry on', 'Sambung')}</Button>}<Button kind="primary" icon="stop" onClick={() => recorder.stop()}>{t('Stop and save', 'Berhenti dan simpan')}</Button></div>}
        </>
      ) : (
        <>
          {mics.length > 1 && <SelectField label={t('Microphone', 'Mikrofon')} value={picked} disabled={r.state === 'starting'} onChange={(e) => setMic(e.target.value)}><option value="">{t('The one the browser uses', 'Yang digunakan pelayar')}</option>{mics.map((m) => <option key={m.deviceId} value={m.deviceId}>{m.label}</option>)}</SelectField>}
          <button type="button" className="rec-start" disabled={r.state === 'starting'} onClick={() => void recorder.start(owner, picked || undefined)}><Icon name="mic" size={30} /><span>{t('Start recording', 'Mula merakam')}</span></button>
          {r.state === 'starting' && <div className="stack rec-wait" role="status">
            <p><strong>{t('Waiting for the microphone', 'Menunggu mikrofon')}</strong></p>
            {r.slow && <><p>{t('It has not answered yet. Look for a question from the browser about the microphone and allow it. Check that the microphone is plugged in and that no call or other program is using it.', 'Ia belum bertindak balas. Cari soalan daripada pelayar tentang mikrofon dan benarkannya. Pastikan mikrofon disambungkan dan tiada panggilan atau program lain yang menggunakannya.')}</p>
              <div><Button onClick={() => recorder.cancel()}>{t('Cancel', 'Batal')}</Button></div></>}
          </div>}
          <p className="muted">{t('Saved on this device every second, so what was said is still here if the battery dies or the network drops. Until it is sent, anyone who can use this browser can reach it: send it before somebody else uses this device.', 'Disimpan pada peranti ini setiap saat, jadi apa yang dituturkan masih ada jika bateri habis atau rangkaian terputus. Sehingga dihantar, sesiapa yang boleh menggunakan pelayar ini boleh mencapainya: hantarkannya sebelum orang lain menggunakan peranti ini.')}</p>
        </>
      )}
    </div>
  );
}
