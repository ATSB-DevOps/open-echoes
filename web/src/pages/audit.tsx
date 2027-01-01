import { useState } from 'react';
import { atLeast, platformRole } from '../lib/access';
import { actionName } from '../lib/actions';
import { BASE, get, post, qs } from '../lib/api';
import { actorText, dateTime, exact, num } from '../lib/format';
import { useT } from '../lib/i18n';
import { chainProblem } from '../lib/pack';
import { useAction, usePaged } from '../lib/query';
import { useParam } from '../lib/router';
import { useSession } from '../lib/session';
import type { AuditEntry, AuditVerify } from '../lib/types';
import { useDepartments } from '../ui/ai';
import { Button, Empty, ErrorNote, Facts, Hash, LinkButton, Loading, More, Notice, PageHead, SelectField, TextField, toast } from '../ui/kit';

export default function Audit() {
  const t = useT();
  const { me } = useSession();
  const depts = useDepartments();
  const [asked, setAsked] = useParam('department'), [action, setAction] = useParam('action'), [object, setObject] = useParam('object'), [actor, setActor] = useParam('actor'), [from, setFrom] = useParam('from'), [to, setTo] = useParam('to');
  const [typed, setTyped] = useState(action);
  const [check, setCheck] = useState<AuditVerify | null>(null);
  const plat = platformRole(me);
  const mine = (depts.data?.items ?? []).filter((d) => atLeast(d.my_role, 'admin'));
  const at = asked || (mine[0]?.id ?? 'platform');
  const where = at === 'platform' ? { platform: 'true' } : { department_id: at };
  const filter = { ...where, action, object_id: object, actor, from, to };
  const q = usePaged<AuditEntry>(depts.data && (plat || mine.length) ? '/audit' + qs(filter) : null);
  const verify = useAction(async () => setCheck(await get<AuditVerify>('/audit/verify' + qs(where))));
  const sign = useAction(async () => { await post('/audit/checkpoint', where); toast(t('Signed', 'Ditandatangani')); await verify.run(); });
  if (!depts.data) return <Loading />;
  // A platform role does not open the log of a department, and neither does a role below admin.
  if (at === 'platform' ? !plat : !mine.some((d) => d.id === at)) return <div className="page"><PageHead title={t('Audit log', 'Log audit')} /><Empty title={t('This audit log is not open to your role', 'Log audit ini tidak terbuka untuk peranan anda')}>{t('The log of a department is open to its admins.', 'Log jabatan terbuka kepada pentadbirnya.')}</Empty></div>;
  const admin = at === 'platform' ? atLeast(plat, 'admin') : atLeast(mine.find((d) => d.id === at)?.my_role, 'admin');
  return (
    <div className="page">
      <PageHead title={t('Audit log', 'Log audit')} lead={t('Who did what, and when. Nobody can change or remove an entry in Echoes. The regular check of the log is there to find it if somebody does so in the database.', 'Siapa melakukan apa, dan bila. Tiada sesiapa boleh mengubah atau membuang catatan dalam Echoes. Semakan berkala log bertujuan mengesannya jika seseorang berbuat demikian dalam pangkalan data.')}
        actions={<><Button icon="shield" busy={verify.busy} onClick={() => void verify.run()}>{t('Check that it is intact', 'Semak keutuhan log')}</Button><LinkButton icon="download" download href={BASE + '/audit/export' + qs({ ...filter, format: 'csv' })}>CSV</LinkButton><LinkButton icon="download" download href={BASE + '/audit/export' + qs({ ...filter, format: 'json' })}>JSON</LinkButton></>} />
      <ErrorNote error={verify.error ?? sign.error} />
      {check && (check.valid ? <Notice tone="good" live title={t('Intact', 'Utuh')} actions={admin && <Button small busy={sign.busy} onClick={() => void sign.run()}>{t('Sign it now', 'Tandatangan sekarang')}</Button>}>{!check.checkpoints ? t('All ' + num(check.entries) + ' entries fit together. The log has not been signed yet, so entries missing from the end would not show. That is normal for a new department or shortly after a restore; it is signed every 15 minutes', 'Semua ' + num(check.entries) + ' catatan sepadan. Log ini belum ditandatangani, jadi catatan yang hilang di hujung tidak akan dikesan. Ini biasa bagi jabatan baharu atau sejurus selepas pemulihan; ia ditandatangani setiap 15 minit') : t('All ' + num(check.entries) + ' entries are in place and unchanged. ' + num(check.checkpoints) + ' signed checkpoints', 'Semua ' + num(check.entries) + ' catatan lengkap dan tidak berubah. ' + num(check.checkpoints) + ' titik semak bertandatangan')}{check.last_checkpoint_at ? t(', the last on ', ', yang terakhir pada ') + dateTime(check.last_checkpoint_at) : ''}.</Notice>
        : <Notice tone="danger" live title={t('The log is not intact', 'Log tidak utuh')}>{chainProblem(check.problem, check.broken_at)} {t('Keep the system as it is and tell your security team.', 'Biarkan sistem seperti sedia ada dan maklumkan pasukan keselamatan anda.')}</Notice>)}
      <div className="row"><LinkButton small icon="download" download href={BASE + '/audit/heads' + qs(where)}>{t('Download the signed end of this log', 'Muat turun hujung log yang ditandatangani')}</LinkButton><span className="muted">{t('Keep copies away from this server: they show if entries were ever cut off the end.', 'Simpan salinan di luar pelayan ini: ia menunjukkan jika catatan pernah dipotong dari hujung log.')}</span></div>
      <form className="filters" onSubmit={(e) => { e.preventDefault(); setAction(typed.trim()); }}>
        {(plat ? 1 : 0) + mine.length > 1 && <SelectField label={t('Log', 'Log')} value={at} onChange={(e) => { setCheck(null); setAsked(e.target.value); }}>{mine.map((d) => <option key={d.id} value={d.id}>{d.name}</option>)}{plat && <option value="platform">{t('Whole system', 'Seluruh sistem')}</option>}</SelectField>}
        <TextField label={t('Action code', 'Kod tindakan')} type="search" placeholder="item.view" value={typed} onChange={(e) => { setTyped(e.target.value); if (!e.target.value) setAction(''); }} />
        <TextField label={t('From', 'Dari')} type="date" value={from} onChange={(e) => setFrom(e.target.value)} /><TextField label={t('To', 'Hingga')} type="date" value={to} onChange={(e) => setTo(e.target.value)} />
      </form>
      {(object || actor) && <div className="row">{object && <Button small icon="close" onClick={() => setObject('')}>{t('One object only: ', 'Satu objek sahaja: ') + object.slice(0, 8)}</Button>}{actor && <Button small icon="close" onClick={() => setActor('')}>{t('One person only', 'Seorang sahaja')}</Button>}</div>}
      {q.error && <ErrorNote error={q.error} retry={q.reload} />}
      {!q.items ? !q.error && <Loading /> : q.items.length ? (
        <><ul className="log">{q.items.map((e) => (
          <li key={e.seq}><details><summary><span className="tnum log-time">{exact(e.at)}</span><span className="log-main"><strong>{actionName(e.action)}</strong> <span className="muted">{actorText(e)}</span></span><span className="muted tnum">{t('Entry ', 'Catatan ') + num(e.seq)}</span></summary>
            <Facts rows={[
              [t('Action code', 'Kod tindakan'), e.action], [t('Object', 'Objek'), e.object_id ? (e.object_type ?? '') + ' ' + e.object_id : '-'],
              ...Object.entries(e.detail).map(([k, v]): [string, string] => (k === 'records' && v && typeof v === 'object' ? [t('Records sealed with this entry', 'Rekod yang dimeterai bersama catatan ini'), num(Object.keys(v).length)] : [k, typeof v === 'string' ? v : JSON.stringify(v)])),
              [t('Seal of this entry', 'Meterai catatan ini'), <Hash key="h" value={e.entry_hash} />], [t('Seal of the one before', 'Meterai catatan sebelumnya'), <Hash key="p" value={e.prev_hash} />], [t('Request', 'Permintaan'), e.request_id ?? '-']]} />
            <div className="row">{e.actor && <Button small onClick={() => setActor(e.actor!.id)}>{t('Only this person', 'Orang ini sahaja')}</Button>}{e.object_id && <Button small onClick={() => setObject(e.object_id!)}>{t('Only this object', 'Objek ini sahaja')}</Button>}</div>
          </details></li>
        ))}</ul><More next={q.next} busy={q.busy} load={q.loadMore} /></>
      ) : <p>{t('No entries match.', 'Tiada catatan yang sepadan.')}</p>}
    </div>
  );
}
