import { useState } from 'react';
import { BASE } from '../../lib/api';
import { bytes, dateTime, exact, languageName, num, problemText, purposeName, usd, workStatusName } from '../../lib/format';
import { useT } from '../../lib/i18n';
import { whyOld } from '../../lib/older';
import { useGet } from '../../lib/query';
import { atLeast, departmentRole } from '../../lib/access';
import { Link } from '../../lib/router';
import { useSession } from '../../lib/session';
import type { ExportFormat, Item, ModelCall, Page } from '../../lib/types';
import { Agree, Button, ErrorNote, Facts, Hash, LinkButton, Load, Notice, Section, SelectField, Table, useAgreed } from '../../ui/kit';
import { Earlier, Older, useAgeNow } from '../../ui/older';
import { resultOf } from '../../lib/pack';
import { CheckersHint, ExportJob, PackWarning, useExport } from '../../ui/export';
import { isMedia } from './model';

export function Evidence({ item }: { item: Item }) {
  const t = useT();
  const { me } = useSession();
  useAgeNow(item.id);
  const pack = useExport(item.id), section90a = useExport(item.id);
  const may = atLeast(item.my_role, 'operator'), chief = atLeast(departmentRole(me, item.department_id), 'admin'), follows = atLeast(item.my_role, 'admin');
  const [rendition, setRendition] = useState('');
  const translations = item.renditions.filter((r) => r.kind === 'translation' && r.status === 'done');
  const chosen = translations.find((r) => r.id === rendition), gone = !!chosen?.earlier, old = !!chosen?.stale && !gone;
  /** The translation is asked for although the transcript has changed since. That holds for this translation and this transcript. */
  const anyway = useAgreed(JSON.stringify([chosen?.id, chosen?.created_at, chosen?.stale, item.transcript_version]));
  const file = useExport(item.id, chosen ? { rendition_id: chosen.id, ...(old && anyway.yes ? { allow_stale: true } : {}) } : {}, ({ allow_stale, ...x }) => {
    void allow_stale;
    const r = translations.find((y) => y.id === x.rendition_id);
    if (!x.rendition_id || (r && !r.stale)) return x;
    return r && !r.earlier && r.id === chosen?.id && anyway.yes ? { ...x, allow_stale: true } : null;
  });
  const calls = useGet<Page<ModelCall>>(follows ? '/model-calls?item_id=' + item.id : null);
  const formats: [ExportFormat, string][] = [['docx', 'Word'], ['pdf', 'PDF'], ['txt', t('Plain text', 'Teks biasa')]];
  if (isMedia(item)) formats.push(['srt', t('Subtitles (SRT)', 'Sari kata (SRT)')], ['vtt', t('Subtitles (VTT)', 'Sari kata (VTT)')]);
  formats.push(['json', t('Data (JSON)', 'Data (JSON)')]);
  const earlier = item.jobs.filter((j) => j.kind === 'export' && j.result && j.status === 'done' && (may || !j.result.name.endsWith('.zip')) && ![pack.jobId, file.jobId, section90a.jobId].includes(j.id));
  /** The server refused a file because the records do not fit. It stands here until one was made after all; a pack is made in any case, so it counts only when its records agree. */
  const refused = item.jobs.filter((j) => j.status === 'failed' && (j.error?.code === 'record_differs' || j.error?.code === 'lock_invalid')).sort((a, b) => b.created_at.localeCompare(a.created_at))[0];
  const held = refused && refused.id !== pack.jobId && !item.jobs.some((j) => j.kind === 'export' && j.status === 'done' && j.created_at > refused.created_at && (resultOf(j)?.records.is ?? 'agree') === 'agree') ? refused : null;
  /** Only the newest work comes with the item. An older file may be missing here, and nobody should think that it was never made. */
  const cut = (item.jobs_total ?? 0) > item.jobs.length;
  return (
    <div className="stack-l">
      {held && <div data-testid="pack-refused"><Notice tone="danger" title={t('A file was refused, ', 'Satu fail ditolak, ') + dateTime(held.created_at)}>{problemText(held.error)}</Notice></div>}
      <Section title={t('Evidence pack', 'Pakej bukti')} lead={t('One signed ZIP: the original file, the text, every change ever made to it, statements, AI calls and the audit trail, with a page that checks the pack without any network.', 'Satu ZIP bertandatangan: fail asal, teks, setiap perubahan padanya, pernyataan, panggilan AI dan jejak audit, dengan halaman yang menyemak pakej tanpa rangkaian.')}>
        {may && item.status !== 'certified' && <p>{t('This item is not certified yet. The pack will say so.', 'Item ini belum disahkan. Pakej akan menyatakannya.')}</p>}
        {!may ? <p>{t('Someone who may edit this case can make it for you.', 'Seseorang yang boleh menyunting kes ini boleh membuatnya untuk anda.')}</p> : pack.jobId ? <ExportJob id={pack.jobId} again={pack.again} busy={pack.make.busy} /> : <div><Button kind="primary" icon="download" busy={pack.make.busy} onClick={() => void pack.make.run('evidence_pack')}>{t('Make the evidence pack', 'Buat pakej bukti')}</Button></div>}
        <ErrorNote error={pack.make.error} />
        <CheckersHint />
      </Section>
      {may && <Section title={t('Section 90A sheet', 'Helaian Seksyen 90A')} lead={t('The facts a Section 90A certificate needs, already filled in. The declaration is left blank for the person responsible to read, complete and sign.', 'Fakta yang diperlukan untuk perakuan Seksyen 90A, sudah diisi. Perisytiharan dibiarkan kosong untuk dibaca, dilengkapkan dan ditandatangani oleh orang yang bertanggungjawab.')}>
        {section90a.jobId ? <ExportJob id={section90a.jobId} again={section90a.again} busy={section90a.make.busy} /> : <div><Button icon="download" busy={section90a.make.busy} onClick={() => void section90a.make.run('section90a_pdf')}>{t('Make the sheet', 'Buat helaian')}</Button></div>}
        <ErrorNote error={section90a.make.error} />
      </Section>}
      {(may || earlier.length > 0 || cut) && <Section title={t('Other files', 'Fail lain')}>
        {may && translations.length > 0 && <SelectField label={t('What to include', 'Apa yang dimasukkan')} value={rendition} onChange={(e) => setRendition(e.target.value)}><option value="">{t('Original text only', 'Teks asal sahaja')}</option>{translations.map((r) => <option key={r.id} value={r.id}>{t('With translation into ', 'Dengan terjemahan ke bahasa ') + languageName(r.language) + ', ' + exact(r.created_at) + (r.earlier ? t(' (earlier transcript)', ' (transkrip terdahulu)') : r.stale ? t(' (out of date)', ' (lapuk)') : '')}</option>)}</SelectField>}
        {may && chosen && gone && <Earlier actions={<LinkButton small href={'/items/' + item.id + '?tab=translation&version=' + chosen.id}>{t('Go to the translation', 'Pergi ke terjemahan')}</LinkButton>}>{t('Translate it again first.', 'Terjemahkan semula dahulu.')}</Earlier>}
        {may && chosen && old && <div className="stack" data-testid="out-of-date"><Notice tone="warn" title={t('This translation is out of date', 'Terjemahan ini lapuk')} actions={<LinkButton small href={'/items/' + item.id + '?tab=translation&version=' + chosen.id}>{t('Go to the translation', 'Pergi ke terjemahan')}</LinkButton>}>{whyOld(t, chosen.differs)} {t('Translate it again, or correct the marked lines, before you make a file with it.', 'Terjemahkan semula, atau betulkan baris yang ditanda, sebelum anda membuat fail dengannya.')}</Notice>
          <Agree name="old-translation" label={t('Make the file with the out-of-date translation all the same', 'Buat juga fail dengan terjemahan yang lapuk')} hint={t('The file says that it is out of date, and so does the audit log.', 'Fail itu menyatakan bahawa ia lapuk, dan begitu juga log audit.')} agreed={anyway} /></div>}
        {may && <div className="actions">{formats.map(([f, n]) => <Button key={f} small disabled={file.make.busy || gone || (old && !anyway.yes)} onClick={() => void file.make.run(f)}>{n}</Button>)}</div>}
        {file.jobId && <ExportJob id={file.jobId} again={file.again} busy={file.make.busy} />}
        <ErrorNote error={file.make.error} />
        {earlier.length > 0 && <Table caption={t('Files made earlier', 'Fail yang dibuat dahulu')} rows={earlier} rowKey={(j) => j.id} columns={[
          { head: t('File', 'Fail'), main: true, cell: (j) => <><a href={BASE + '/exports/' + j.id + '/file'} download>{j.result!.name}</a><PackWarning job={j} /><Older mark={j} small /></> }, { head: t('Made', 'Dibuat'), cell: (j) => dateTime(j.created_at) }, { head: t('Size', 'Saiz'), num: true, cell: (j) => bytes(j.result!.size) }]} />}
        {earlier.some((j) => j.outdated) && <p className="muted" data-testid="older-hint">{t('A file marked as older does not follow by itself. Make a new one above, or on the page of the statement it belongs to.', 'Fail yang ditanda lebih lama tidak dikemas kini sendiri. Buat yang baharu di atas, atau pada halaman pernyataan berkenaan.')}</p>}
        {cut && <p className="muted" data-testid="cut">{t('Only the newest ' + num(item.jobs.length) + ' of ' + num(item.jobs_total!) + ' pieces of work on this item are looked through here. A file made earlier may be missing from the list; it can be made again.', 'Hanya ' + num(item.jobs.length) + ' kerja terbaharu daripada ' + num(item.jobs_total!) + ' bagi item ini diteliti di sini. Fail yang dibuat lebih awal mungkin tiada dalam senarai; ia boleh dibuat semula.')}</p>}
      </Section>}
      <Section title={t('The original', 'Yang asal')} actions={<LinkButton small icon="download" download href={BASE + '/items/' + item.id + '/original'}>{t('Download original', 'Muat turun fail asal')}</LinkButton>}>
        <div className="panel"><Facts rows={[[t('File', 'Fail'), item.filename], [t('Size', 'Saiz'), bytes(item.size)], [t('Received', 'Diterima'), dateTime(item.created_at) + ', ' + item.created_by.name], [t('Fingerprint (SHA-256)', 'Cap jari digital (SHA-256)'), <Hash key="h" value={item.sha256} />]]} /></div>
        <p className="muted">{t('To prove that a copy is the same as this one, use ', 'Untuk membuktikan bahawa salinan sama dengan yang ini, guna ')}<Link href="/check">{t('Check a file', 'Semak fail')}</Link>.</p>
      </Section>
      {follows && <Section title={t('AI calls for this item', 'Panggilan AI untuk item ini')} actions={chief && <LinkButton small href={'/audit?department=' + item.department_id + '&object=' + item.id}>{t('See its audit trail', 'Lihat jejak auditnya')}</LinkButton>}>
        <Load q={calls}>{(d) => (d.items.length ? <Table caption={t('AI calls', 'Panggilan AI')} rows={d.items} rowKey={(c) => c.id} columns={[
          { head: t('For', 'Untuk'), main: true, cell: (c) => purposeName(c.purpose) }, { head: t('When', 'Bila'), cell: (c) => <span className="nowrap">{dateTime(c.at)}</span> }, { head: t('Model', 'Model'), cell: (c) => c.model }, { head: t('Sent to', 'Dihantar ke'), cell: (c) => (c.status === 'refused' ? t('Not sent', 'Tidak dihantar') : c.host) },
          { head: t('Result', 'Hasil'), cell: (c) => (c.status === 'ok' ? workStatusName('done') : c.status === 'refused' ? c.policy_reason ?? t('Refused', 'Ditolak') : c.status === 'sent' ? t('Outcome unknown', 'Hasil tidak diketahui') : workStatusName('failed')) }, { head: t('Cost', 'Kos'), num: true, cell: (c) => (c.cost_usd === null ? '' : usd(c.cost_usd)) }]} />
          : <p>{t('No AI has processed this item.', 'Tiada AI memproses item ini.')}</p>)}</Load>
      </Section>}
    </div>
  );
}
