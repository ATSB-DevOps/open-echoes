import { useEffect, useState, type ReactNode } from 'react';
import { platformRole } from '../lib/access';
import { post } from '../lib/api';
import { ago, alertText, backupText, bytes, dateTime, num, percent, span } from '../lib/format';
import { useT } from '../lib/i18n';
import { byItself, invalidate, useGet, usePaged } from '../lib/query';
import { useSession } from '../lib/session';
import type { Alert, SystemHealth } from '../lib/types';
import { useDepartments } from '../ui/ai';
import { Icon } from '../ui/icons';
import { Button, Confirm, Load, More, Notice, PageHead, Section } from '../ui/kit';

export default function Monitoring() {
  const t = useT();
  const plat = !!platformRole(useSession().me);
  return <div className="page"><PageHead title={plat ? t('Monitoring', 'Pemantauan') : t('Alerts', 'Amaran')} /><Alerts />{plat && <Health />}</div>;
}
/** Alerts that somebody has to look into before they may go. */
const looked = (a: Alert) => a.kind === 'chain_broken' || a.kind === 'record_differs';
function Alerts() {
  const t = useT();
  const q = usePaged<Alert>('/alerts');
  const depts = useDepartments();
  const [ack, setAck] = useState<Alert | null>(null);
  /** An alert can say more by now, such as how many items were opened. */
  const live = (a: Alert) => q.items?.find((x) => x.id === a.id) ?? a;
  return (
    <Section title={t('Alerts', 'Amaran')}>
      <Load q={{ ...q, data: q.items }}>{(all) => {
        const open = all.filter((a) => !a.resolved_at), past = all.filter((a) => a.resolved_at);
        const row = (a: Alert) => (
          <li key={a.id} className={'alert ' + (a.resolved_at ? 'past' : a.severity)}><Icon name={a.resolved_at ? 'check' : 'warning'} />
            <div className="ledger-main"><p>{alertText(a)}</p><p className="muted small-text">{[a.severity === 'critical' ? t('Serious', 'Serius') : t('Warning', 'Amaran'), depts.data?.items.find((x) => x.id === a.department_id)?.name, dateTime(a.raised_at), a.resolved_at ? t('over since ', 'berakhir sejak ') + dateTime(a.resolved_at) : ''].filter(Boolean).join(', ')}</p>
              {a.acknowledged_by && <p className="small-text">{t('Seen by ', 'Dilihat oleh ')}{a.acknowledged_by.name}: {a.note}</p>}</div>
            {!a.acknowledged_at && !a.resolved_at && a.can_acknowledge && <Button small onClick={() => setAck(a)}>{looked(a) ? t('Say what was found', 'Nyatakan apa yang ditemui') : a.kind === 'restored' ? t('I know about this', 'Saya mengetahui perkara ini') : t('I am dealing with it', 'Saya menguruskannya')}</Button>}</li>
        );
        return <>{open.length ? <ul className="ledger">{open.map(row)}</ul> : <p className="row"><Icon name="check" />{t('Nothing needs attention.', 'Tiada yang memerlukan perhatian.')}</p>}{past.length > 0 && <details className="again"><summary>{t('Earlier alerts', 'Amaran terdahulu')} ({num(past.length)}{q.next && '+'})</summary><ul className="ledger">{past.map(row)}</ul></details>}<More next={q.next} busy={q.busy} load={q.loadMore} /></>;
      }}</Load>
      {ack && <Confirm to={alertText(live(ack))} title={ack.kind === 'chain_broken' ? t('The audit log failed its check', 'Log audit gagal semakan') : ack.kind === 'record_differs' ? t('Records contradict the audit log', 'Rekod bercanggah dengan log audit') : ack.kind === 'restored' ? t('I know about this', 'Saya mengetahui perkara ini') : t('I am dealing with it', 'Saya menguruskannya')} action={looked(ack) ? t('Save the note', 'Simpan catatan') : t('Save', 'Simpan')} onClose={() => setAck(null)}
        reason={looked(ack) ? { label: t('What was found, and what was done?', 'Apa yang ditemui, dan apa yang dilakukan?'), hint: t('Kept in the audit log with your name.', 'Disimpan dalam log audit bersama nama anda.'), min: 3 } : ack.kind === 'restored' ? { label: t('Who restored it, and why?', 'Siapa yang memulihkannya, dan mengapa?'), hint: t('Kept in the audit log with your name.', 'Disimpan dalam log audit bersama nama anda.'), min: 3 } : { label: t('What are you doing about it?', 'Apa yang anda lakukan mengenainya?'), min: 3 }} onDone={async (note) => { await post('/alerts/' + ack.id + '/acknowledge', { note }); invalidate('/alerts'); }}><p>{alertText(live(ack))}</p>{ack.kind === 'break_glass_opened' && <p>{t('The alert closes only after this note.', 'Amaran ini ditutup hanya selepas catatan ini.')}</p>}{ack.kind === 'record_differs' && <p>{t('Your note does not repair the records. A new alert comes if they are found to differ again.', 'Catatan anda tidak membaiki rekod itu. Amaran baharu akan muncul jika percanggahan ditemui lagi.')}</p>}{ack.kind === 'chain_broken' && <p>{t('The alert closes only after this note, and only once the check passes again. The failed check itself stays in the audit log.', 'Amaran ini ditutup hanya selepas catatan ini, dan hanya apabila semakan lulus semula. Semakan yang gagal itu kekal dalam log audit.')}</p>}</Confirm>}
    </Section>
  );
}
const TWO_DAYS = 48 * 3_600_000;
/** Two different troubles: nothing is saved outside, or what was saved outside does not match the logs here. */
function Heads({ heads }: { heads: SystemHealth['heads'] }) {
  const t = useT();
  const [now] = useState(() => Date.now());
  const unsaved = !heads.last_saved_at || now - Date.parse(heads.last_saved_at) > TWO_DAYS;
  if (!unsaved || heads.message?.includes('do not match')) return <>{t('The audit logs do not match the copies that were saved outside. Keep the system as it is and call your security team.', 'Log audit tidak sepadan dengan salinan yang disimpan di luar. Biarkan sistem seperti sedia ada dan hubungi pasukan keselamatan anda.')} {heads.message}</>;
  const why = t(' Without them, a log that was cut short on the server cannot be proved.', ' Tanpanya, log yang dipotong pada pelayan tidak dapat dibuktikan.');
  if (!heads.folder && !heads.mail) return <>{t('The daily copies of the signed ends of the audit logs do not leave this server.', 'Salinan harian hujung log audit yang ditandatangani tidak keluar dari pelayan ini.') + why + t(' Set ECHOES_HEADS_DIR to a folder on another machine, or AUDIT_HEADS_TO to an address.', ' Tetapkan ECHOES_HEADS_DIR kepada folder pada mesin lain, atau AUDIT_HEADS_TO kepada satu alamat.')}</>;
  return <>{t('The daily copies of the signed ends of the audit logs have not been saved for two days.', 'Salinan harian hujung log audit yang ditandatangani tidak disimpan selama dua hari.') + why} {heads.message}</>;
}
const SANDBOX = 'This worker still opens files without a network and within limits, but the system of this server cannot hide other files from the program that opens them. Processing works as usual. To complete it, run the worker on Linux kernel 5.13 or newer with Landlock switched on.';
function Health() {
  const t = useT();
  const q = useGet<SystemHealth>('/system/health');
  const { reload } = q;
  useEffect(() => { const i = setInterval(() => { if (!document.hidden) byItself(reload); }, 20_000); return () => clearInterval(i); }, [reload]);
  const part = (name: string, ok: boolean, text: ReactNode, message: string | null = null) => (
    <li key={name} className={'part' + (ok ? '' : ' bad')}><Icon name={ok ? 'check' : 'warning'} /><strong>{name}</strong><span className="sr">{ok ? t('working', 'berfungsi') : t('problem', 'masalah')}</span><span className="part-text">{!ok && message ? message : text}</span></li>
  );
  return (
    <Section title={t('Health of each part', 'Kesihatan setiap bahagian')} lead={t('Renewed every 20 seconds.', 'Dikemas kini setiap 20 saat.')}>
      <Load q={q}>{(h) => (
        <><ul className="parts">
          {part(t('Application', 'Aplikasi'), h.api.ok, t('Version ', 'Versi ') + h.api.version + t(', running for ', ', berjalan selama ') + span(h.api.uptime_s), h.api.message)}
          {part(t('Database', 'Pangkalan data'), h.database.ok, t('Answers', 'Menjawab'), h.database.message)}
          {part(t('Storage', 'Storan'), h.storage.ok, bytes(h.storage.free_bytes) + t(' free of ', ' kosong daripada ') + bytes(h.storage.total_bytes) + (h.storage.total_bytes ? ' (' + percent(h.storage.free_bytes / h.storage.total_bytes, 0) + ')' : ''), h.storage.message)}
          {part(t('Queue', 'Giliran'), h.queue.oldest_wait_s === null || h.queue.oldest_wait_s < 900, h.queue.depth ? num(h.queue.depth) + t(' waiting, somebody not served for ', ' menunggu, ada yang tidak dilayan selama ') + span(h.queue.oldest_wait_s) : t('Nothing is waiting', 'Tiada yang menunggu'))}
          {h.search && part(t('Search summaries', 'Ringkasan carian'), !h.search.failures && !h.search.damaged, num(h.search.missing) + t(' items without a summary. Since restart, ', ' item tanpa ringkasan. Sejak dimulakan semula, ') + num(h.search.failures) + t(' failures and ', ' kegagalan dan ') + num(h.search.damaged) + t(' damaged summaries read.', ' ringkasan rosak dibaca.'))}
          {h.workers.length ? h.workers.map((w) => part(t('Worker ', 'Pekerja ') + w.id, w.ok, t('Seen ', 'Dilihat ') + ago(w.last_seen_at) + (w.current_job ? t(', busy', ', sibuk') : t(', free', ', bebas')) + (w.sandbox ? (w.sandbox.complete ? t(', file sandbox complete', ', ruang terasing fail lengkap') : t(', file sandbox incomplete', ', ruang terasing fail tidak lengkap')) : ''), t('Last seen ', 'Terakhir dilihat ') + ago(w.last_seen_at))) : part(t('Workers', 'Pekerja'), false, t('No worker has connected. Nothing can be processed.', 'Tiada pekerja yang bersambung. Tiada apa-apa boleh diproses.'))}
          {h.pii !== undefined && part(t("Text protection","Perlindungan teks"),!!h.pii,h.pii ? num(h.pii.queue)+t(" waiting, last check ", " menunggu, semakan terakhir ")+num(h.pii.seconds,2)+" s" : t("Protected jobs will wait.","Kerja yang dilindungi akan menunggu."))}
          {h.endpoints?.map((e) => part(e.name, e.ok, e.last_call_at ? t('Last call ', 'Panggilan terakhir ') + ago(e.last_call_at) : t('Not used yet', 'Belum digunakan')))}
          {part('Google', h.google.ok, h.google.last_call_at ? t('Last answered ', 'Terakhir menjawab ') + ago(h.google.last_call_at) : t('Not used yet', 'Belum digunakan'), h.google.message)}
          {part(t('Backup', 'Sandaran'), h.backup.ok, h.backup.last_at ? t('Last made ', 'Terakhir dibuat ') + ago(h.backup.last_at) : t('None yet', 'Belum ada'), h.backup.message && backupText(h.backup.message))}
          {part(t('Audit logs', 'Log audit'), h.chain.ok, h.chain.last_verified_at ? t('Checked ', 'Disemak ') + ago(h.chain.last_verified_at) : t('Not checked yet', 'Belum disemak'), h.chain.message)}
          {part(t('Audit log copies', 'Salinan log audit'), h.heads.ok, h.heads.ok ? (h.heads.folder || h.heads.mail ? '' : t('No place is set. ', 'Tiada tempat ditetapkan. ')) + (h.heads.last_saved_at ? t('Last copy ', 'Salinan terakhir ') + ago(h.heads.last_saved_at) : t('None yet', 'Belum ada')) : <Heads heads={h.heads} />)}
        </ul>
        {h.untrusted_proxy && <Notice tone="warn" title={t('Visitors\' addresses are not known', 'Alamat pelawat tidak diketahui')}>{t('Requests arrive through ' + h.untrusted_proxy.address + ', which passes on the address of each visitor but is not on the trusted list, so Echoes ignores it. Everyone then seems to come from one address: sign-in limits hit all at once, and the audit log shows the wrong address. If this is your own tunnel or proxy, set ECHOES_TUNNEL_FROM to ' + h.untrusted_proxy.address + ' in the server configuration and restart.',
          'Permintaan tiba melalui ' + h.untrusted_proxy.address + ', yang menyampaikan alamat setiap pelawat tetapi tiada dalam senarai dipercayai, jadi Echoes mengabaikannya. Semua orang kelihatan datang dari satu alamat: had log masuk mengenai semua sekali gus, dan log audit menunjukkan alamat yang salah. Jika ini terowong atau proksi anda sendiri, tetapkan ECHOES_TUNNEL_FROM kepada ' + h.untrusted_proxy.address + ' dalam konfigurasi pelayan dan mulakan semula.')}</Notice>}
        {h.workers.filter((w) => w.sandbox && !w.sandbox.complete).map((w) => (
          <Notice key={w.id} title={t('The file sandbox of ' + w.id + ' is incomplete', 'Ruang terasing fail bagi ' + w.id + ' tidak lengkap')}>
            {t(w.sandbox!.message ?? SANDBOX, 'Pekerja ini masih membuka fail tanpa rangkaian dan dengan had, tetapi sistem pelayan ini tidak dapat menyembunyikan fail lain daripada program yang membukanya. Pemprosesan berjalan seperti biasa. Untuk melengkapkannya, jalankan pekerja pada kernel Linux 5.13 atau lebih baharu dengan Landlock dihidupkan.')}
          </Notice>
        ))}</>
      )}</Load>
    </Section>
  );
}
