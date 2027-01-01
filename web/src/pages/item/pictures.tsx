import { useState } from 'react';
import { BASE, patch, post } from '../../lib/api';
import { atLeast } from '../../lib/access';
import { exact } from '../../lib/format';
import { useT } from '../../lib/i18n';
import { invalidate, useAction, useGet } from '../../lib/query';
import type { Item, Picture, PictureSet, Segment } from '../../lib/types';
import { AreaField, Button, Confirm, Dialog, ErrorNote, Form, Load, Notice, Progress, TextField } from '../../ui/kit';
import { pictureSource, pictureStatus, placeName } from './model';

const reasons: Record<string, [string, string]> = {
  ai_off: ['AI is off', 'AI dimatikan'], policy: ['AI policy refused this picture', 'Dasar AI menolak gambar ini'],
  decoration: ['Decoration', 'Hiasan'], text_only: ['Text only', 'Teks sahaja'], blank: ['One colour', 'Satu warna'],
  linked_only: ['Link only', 'Pautan sahaja'], repeated: ['Repeated logo', 'Logo berulang'],
  page_scan: ['Page scan with text', 'Imbasan halaman dengan teks'], failed: ['Description failed', 'Huraian gagal'],
  over_limit: ['Picture limit reached', 'Had gambar dicapai'], unreadable_format: ['Cannot open this picture', 'Gambar tidak dapat dibuka'],
};

export function PictureCount({ item }: { item: Item }) {
  const t = useT(), q = useGet<PictureSet>('/items/' + item.id + '/pictures');
  return <p>{t('This certificate excludes picture descriptions.', 'Sijil ini tidak meliputi huraian gambar.')} {pictureStatus(q.data, !!q.error)}</p>;
}

export function Pictures({ item, segments, open }: { item: Item; segments: readonly Segment[]; open: (ids: string[]) => void }) {
  const t = useT(), path = '/items/' + item.id, q = useGet<PictureSet>(path + '/pictures');
  const operator = atLeast(item.my_role, 'operator');
  const [again, setAgain] = useState(false);
  const reviews = q.data?.items.reduce((sum, p) => sum + Math.max(0, (p.revision ?? 1) - 1), 0) ?? 0;
  const [large, enlarge] = useState<Picture | null>(null);
  const [edit, setEdit] = useState<{ picture: Picture; state: 'corrected' | 'rejected' } | null>(null);
  const ask = useAction(async (url: string) => { await post(url); invalidate(path); });
  const save = useAction(async (p: Picture, state: string, fields?: FormData) => {
    await patch('/pictures/' + p.id, { state, expected_revision: p.revision, ...(fields ? Object.fromEntries(fields) : {}) });
    setEdit(null);
    invalidate(path);
  });
  const jobs = item.jobs.filter((j) => j.kind === 'describe_pictures');
  const job = jobs.find((j) => j.status === 'running') ?? jobs[0];
  const running = q.data?.running || job?.status === 'queued' || job?.status === 'running';
  const src = (p: Picture) => BASE + '/pictures/' + p.id + '/image';
  const number = (p: Picture) => p.places.map(placeName).join(', ');
  function card(p: Picture) {
    return <article className="picture" key={p.id}>
      {p.blob_id && <button type="button" onClick={() => enlarge(p)}><img loading="lazy" src={src(p)} alt={t('Enlarge picture ', 'Besarkan gambar ') + number(p)} /></button>}
      <div>
        {p.places.map((place, i) => {
          const segment = pictureSource(segments, place);
          return segment ? <Button key={i} small onClick={() => open([segment.id])}>{placeName(place)}</Button> : <p key={i}>{placeName(place)}</p>;
        })}
        {p.state ? <>
          <h2>{p.title}</h2><p>{p.description}</p>
          <strong>{p.state === 'unreviewed' ? t('AI description, not checked', 'Huraian AI, belum disemak') : p.state === 'rejected' ? t('Rejected by ', 'Ditolak oleh ') + p.by?.name : t('Checked by ', 'Disemak oleh ') + p.by?.name}</strong>
          {p.revisions.at(-1)?.reason && <p>{p.revisions.at(-1)?.reason}</p>}
          <details><summary>{t('Description history', 'Sejarah huraian')}</summary>
            <ol>{p.revisions.map((r, i) => <li key={i}>
              <b>{[t('Written by the machine', 'Ditulis oleh mesin'), t('Confirmed', 'Disahkan'), t('Corrected', 'Dibetulkan'), t('Rejected', 'Ditolak')][['unreviewed', 'confirmed', 'corrected', 'rejected'].indexOf(r.state)]}</b> {r.by?.name} · {exact(r.at)}
              <p>{r.title}</p><p>{r.description}</p>{r.reason && <p>{r.reason}</p>}
            </li>)}</ol>
          </details>
          {operator && <div className="form-actions">
            <Button busy={save.busy} onClick={() => void save.run(p, 'confirmed')}>{t('Confirm', 'Sahkan huraian')}</Button>
            <Button onClick={() => setEdit({ picture: p, state: 'corrected' })}>{t('Correct', 'Betulkan')}</Button>
            <Button onClick={() => setEdit({ picture: p, state: 'rejected' })}>{t('Reject', 'Tolak')}</Button>
          </div>}
        </> : <>
          <p>{t(...(reasons[p.reason ?? p.outcome] ?? reasons.failed!))}</p>
          {operator && (p.blob_id || p.reason === 'page_scan' || p.reason === 'over_limit') && <Button disabled={running} busy={ask.busy} onClick={() => void ask.run('/pictures/' + p.id + '/describe')}>{t('Describe this picture', 'Huraikan gambar ini')}</Button>}
        </>}
      </div>
    </article>;
  }
  return <Load q={q}>{(set) => <>
    <Notice>{t('Descriptions are separate from the transcript and its certificate.', 'Huraian berasingan daripada transkrip dan sijilnya.')}</Notice>
    {!set.enabled && <p>{t('Automatic descriptions are off.', 'Huraian automatik dimatikan.')}</p>}
    {running ? <Progress label={t('Describing pictures', 'Menghuraikan gambar')} value={job?.progress ?? null} /> : <>
      {job?.status === 'failed' && <Notice tone="danger">{t('The last run failed.', 'Proses terakhir gagal.')}</Notice>}
      {!set.items.length && <p>{set.set_id ? t('No pictures found.', 'Tiada gambar ditemui.') : t('Pictures have not been described.', 'Gambar belum dihuraikan.')}</p>}
      {operator && <Button busy={ask.busy} onClick={() => reviews ? setAgain(true) : void ask.run(path + '/describe-pictures')}>{t('Describe pictures', 'Huraikan gambar')}</Button>}
    </>}
    <ErrorNote error={ask.error} />{!edit && <ErrorNote error={save.error} />}
    {set.items.filter((p) => p.state).map(card)}
    <details className="other-pictures"><summary>{t('Other pictures', 'Gambar lain')} ({set.items.filter((p) => !p.state).length})</summary>{set.items.filter((p) => !p.state).map(card)}</details>
    <p>{t('Too small to read', 'Terlalu kecil untuk dibaca')} ({set.tiny})</p>
    {again && <Confirm title={t('Start a new set of reviews?', 'Mulakan set semakan baharu?')} action={t('Describe pictures', 'Huraikan gambar')} to={JSON.stringify([set.set_id, reviews])} onClose={() => setAgain(false)} onDone={async () => { await post(path + '/describe-pictures'); invalidate(path); }}>
      <p>{t('A full run starts over. Reviews kept only in the previous set', 'Proses penuh bermula semula. Semakan hanya disimpan dalam set terdahulu')} ({reviews})</p>
    </Confirm>}
    {large && <Dialog wide title={number(large)} onClose={() => enlarge(null)}><img className="picture-large" src={src(large)} alt={number(large)} /></Dialog>}
    {edit && <Dialog title={edit.state === 'corrected' ? t('Correct', 'Betulkan') : t('Reject', 'Tolak')} onClose={() => setEdit(null)}>
      <Form className="form" busy={save.busy} onSubmit={(e) => { e.preventDefault(); void save.run(edit.picture, edit.state, new FormData(e.currentTarget)); }}>
        {edit.state === 'corrected' && <>
          <TextField label={t('Title', 'Tajuk')} name="title" defaultValue={edit.picture.title} required maxLength={120} />
          <AreaField label={t('Description', 'Huraian')} name="description" defaultValue={edit.picture.description} required maxLength={1500} />
        </>}
        <AreaField label={t('Reason', 'Sebab')} name="reason" required={edit.state === 'rejected'} maxLength={1500} />
        <ErrorNote error={save.error} /><Button type="submit" busy={save.busy}>{t('Save', 'Simpan')}</Button>
      </Form>
    </Dialog>}
  </>}</Load>;
}
