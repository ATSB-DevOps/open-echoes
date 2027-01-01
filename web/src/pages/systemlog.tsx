import { qs } from '../lib/api';
import { exact } from '../lib/format';
import { useT } from '../lib/i18n';
import { usePaged } from '../lib/query';
import { useParam } from '../lib/router';
import type { SystemEvent } from '../lib/types';
import { Button, ErrorNote, Loading, More, PageHead, SelectField } from '../ui/kit';

export default function SystemLog() {
  const t = useT();
  const [level, setLevel] = useParam('level');
  const q = usePaged<SystemEvent>('/system/events' + qs({ level }));
  const names = { info: t('Information', 'Maklumat'), warn: t('Warning', 'Amaran'), error: t('Error', 'Ralat') };
  return (
    <div className="page">
      <PageHead title={t('System log', 'Log sistem')} lead={t('For technical staff. It never holds titles, names or anything that was said.', 'Untuk kakitangan teknikal. Ia tidak mengandungi tajuk, nama atau apa-apa yang dituturkan.')} actions={<Button busy={q.loading} onClick={q.reload}>{t('Refresh', 'Muat semula')}</Button>} />
      <div className="filters"><SelectField label={t('Level', 'Tahap')} value={level} onChange={(e) => setLevel(e.target.value)}><option value="">{t('All', 'Semua')}</option>{(['error', 'warn', 'info'] as const).map((l) => <option key={l} value={l}>{names[l]}</option>)}</SelectField></div>
      {q.error && <ErrorNote error={q.error} retry={q.reload} />}
      {!q.items ? !q.error && <Loading /> : q.items.length ? <><ul className="log flat">{q.items.map((e) => <li key={e.id}><span className="tnum log-time">{exact(e.at)}</span><span className="log-main"><span className={'tag ' + (e.level === 'error' ? 'bad' : e.level === 'warn' ? 'warn' : '')}>{names[e.level]}</span> <strong>{e.component}</strong> {e.message} <span className="muted small-text">{Object.entries(e.ids).map(([k, v]) => k + ' ' + v).join(', ')}</span></span></li>)}</ul><More next={q.next} busy={q.busy} load={q.loadMore} /></> : <p>{t('No entries.', 'Tiada catatan.')}</p>}
    </div>
  );
}
