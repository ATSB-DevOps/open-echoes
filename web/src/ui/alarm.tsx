import { useEffect, useSyncExternalStore } from 'react';
import { moment } from '../lib/format';
import { END, endText, gapText } from '../lib/capture';
import { useT } from '../lib/i18n';
import { lastOwner } from '../lib/owner';
import { recorder } from '../lib/recorder';
import { navigate, useLocation } from '../lib/router';
import { clock } from '../lib/timing';
import { isGrave, troubles, type Trouble } from '../lib/trouble';
import { Icon } from './icons';

export const useRecorder = () => useSyncExternalStore(recorder.subscribe, recorder.get);

const MARK = '(!) ';
/**
 * Says on every page, over every dialog and over the sign-in page that sound is being lost or that a recording ended by itself.
 * Makes no noise: a witness is present, and the microphone would record it. A phone is made to tremble once.
 */
export function RecordingAlarm({ where = 'page' }: { where?: 'page' | 'dialog' | 'witness' }) {
  const t = useT();
  const r = useRecorder();
  const { path } = useLocation();
  const list = troubles(r), grave = list.filter(isGrave).join();
  const lead = where === 'page';
  useEffect(() => { if (lead && grave && navigator.userActivation?.hasBeenActive !== false) try { navigator.vibrate?.([200, 100, 200]); } catch { /* not every device can */ } }, [lead, grave]);
  useEffect(() => {
    if (!lead || !grave) return;
    // Pages set their own title when they open, so the mark is put back.
    const mark = () => { if (!document.title.startsWith(MARK)) document.title = MARK + document.title; };
    mark();
    const i = setInterval(mark, 1000);
    return () => { clearInterval(i); if (document.title.startsWith(MARK)) document.title = document.title.slice(MARK.length); };
  }, [lead, grave]);
  if (!list.length) return null;
  if (where === 'witness') return <div className="alarm calm" role="status"><Icon name="mic" /><span>{t('For the officer: the recording needs your attention.', 'Untuk pegawai: rakaman memerlukan perhatian anda.')}</span></div>;
  const owner = lastOwner();
  const again = () => { if (path !== '/add') navigate('/add?how=record'); if (owner) void recorder.again(owner); };
  const stopped = r.stopped;
  const text = (k: Trouble) => {
    switch (k) {
      case 'finish': return t('The recording could not be closed on this device. Try again, and do not close this page.', 'Rakaman tidak dapat ditutup pada peranti ini. Cuba lagi, dan jangan tutup halaman ini.');
      case 'storage': return t('This device does not store the sound. Free some space now, or stop. Until then it is only in the memory of this page.', 'Peranti ini tidak menyimpan bunyi. Kosongkan ruang sekarang, atau berhenti. Sehingga itu, bunyi hanya ada dalam ingatan halaman ini.');
      case 'stalled': return t('No sound is being stored since ' + moment(r.stalled!) + '. What is said now is lost. Stop and start again.', 'Tiada bunyi disimpan sejak ' + moment(r.stalled!) + '. Apa yang dituturkan sekarang hilang. Berhenti dan mula semula.');
      case 'muted': return t('The microphone has been switched off since ' + moment(r.muted!) + '. Only silence is being recorded. Switch it on, or end the call that is using it.', 'Mikrofon dimatikan sejak ' + moment(r.muted!) + '. Hanya kesunyian dirakam. Hidupkannya, atau tamatkan panggilan yang menggunakannya.');
      case 'quiet': return t('No sound is coming in. Check that the right microphone is chosen and not muted.', 'Tiada bunyi diterima. Pastikan mikrofon yang betul dipilih dan tidak disenyapkan.');
      case 'gap': return t('Part of the recording is missing. ', 'Sebahagian rakaman tiada. ') + gapText(r.gaps) + (r.state === 'recording' ? t(' Sound is being stored again.', ' Bunyi sedang disimpan semula.') : '');
      case 'stopped': return t('The recording stopped by itself at ' + moment(stopped!.at) + '. ', 'Rakaman terhenti sendiri pada ' + moment(stopped!.at) + '. ') + endText(END[stopped!.why]) + ' ' + t(clock(stopped!.kept_ms) + ' is kept on this device.', clock(stopped!.kept_ms) + ' disimpan pada peranti ini.');
    }
  };
  const live = ['starting', 'recording', 'paused', 'saving'].includes(r.state);
  return list.map((k) => (
    <div key={k} className={'alarm' + (isGrave(k) ? '' : ' mild')} role={isGrave(k) ? 'alert' : 'status'} data-testid={'alarm-' + k}>
      <Icon name={isGrave(k) ? 'warning' : 'mic'} /><span>{text(k)}</span>
      {k === 'stalled' && <button type="button" className="btn small" onClick={again}>{t('Stop and start again', 'Berhenti dan mula semula')}</button>}
      {k === 'finish' && <button type="button" className="btn small" onClick={() => recorder.retry()}>{t('Try saving again', 'Cuba simpan semula')}</button>}
      {k === 'stopped' && !live && where === 'page' && <button type="button" className="btn small" onClick={again}>{t('Continue with a new recording', 'Teruskan dengan rakaman baharu')}</button>}
      {(k === 'stopped' || k === 'gap') && <button type="button" className="btn small" onClick={() => void recorder.seen().then(() => { if (owner) return recorder.recall(owner); })}>{t('I have seen it', 'Saya sudah maklum')}</button>}
    </div>
  ));
}
