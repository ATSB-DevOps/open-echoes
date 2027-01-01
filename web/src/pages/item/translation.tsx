import { Highlight } from './find';
import { useCallback, useEffect, useMemo, useState } from 'react';
import { isOutdated, BASE, patch, post } from '../../lib/api';
import { atLeast } from '../../lib/access';
import { errorText, exact, jobStage, languageName, MAIN_TARGETS, num, OTHER_TARGETS, otherTargets, targetAdvice, workStatusName } from '../../lib/format';
import { useT } from '../../lib/i18n';
import { whyOld } from '../../lib/older';
import { invalidate, outrun, setCached, useAction, useFollows, useGet } from '../../lib/query';
import { useParam } from '../../lib/router';
import { left } from '../../lib/typed';
import type { Item, LineRevision, Rendition, RenditionSummary, Segment } from '../../lib/types';
import { spots, type Spot } from '../../lib/warnings';
import { AiNotice, blocked, useVerdict } from '../../ui/ai';
import { Diff } from '../../ui/changes';
import { Button, DropDialog, ErrorNote, Form, LinkButton, Load, LeaveButton, Notice, Progress, Rule, SelectField } from '../../ui/kit';
import { StopJob } from '../../ui/export';
import { ReplaceDialog } from '../../ui/leave';
import { Moved } from '../../ui/moved';
import { Earlier, NotNewest, Older, useAgeNow, useDiffers, Versions } from '../../ui/older';
import { Signs } from '../../ui/signs';
import { lineKey, newest, results, type LineDraft, type LineDrafts } from './lines';
import type { Beside } from './transcript';
import { OpenWarnings, SettledWarnings } from './warnings';

export const working = (r: { status: string } | undefined) => r?.status === 'queued' || r?.status === 'running';

const direction = (code: string) => code === 'ar' || code === 'ur' ? 'rtl' : 'ltr';

type Change = LineDraft | null | ((now: LineDraft | null) => LineDraft | null);
type SetDraft = (key: string, d: Change) => void;

export interface TranslationState { /** It is not the newest one: to be read only. */ past: boolean; setVersion: (id: string) => void; language: string; setLanguage: (l: string) => void; current: RenditionSummary | undefined; data: Rendition | undefined; error: unknown; beside: Beside | null; /** It belongs to an earlier transcript, so its lines do not stand beside the text. */ gone: Rendition | null; languages: string[]; /** Which passages, counted from 1, have other numbers than the original. */ odd: number[]; /** Which lost the correction of a person, because the original has changed since. */ left: number[] }

export function useTranslation(item: Item, on: boolean, segments: readonly Segment[], drafts: LineDrafts, setDraft: SetDraft): TranslationState {
  const languages = useMemo(() => [...new Set(item.renditions.filter((r) => r.kind === 'translation' && r.status !== 'cancelled').map((r) => r.language))], [item.renditions]);
  const [wanted, setWanted] = useParam('lang', languages[0] ?? ''), [version, setVersion] = useParam('version');
  /** The one that the address names. Without one, or for another language, it is the newest. */
  const named = results(item, 'translation').find((r) => r.id === version), language = named?.language ?? wanted;
  const last = language ? newest(item, 'translation', language) : undefined, current = named ?? last, past = !!named && named.id !== last?.id;
  const setLanguage = (l: string) => { setVersion(''); setWanted(l); };
  const path = on && current?.status === 'done' ? '/renditions/' + current.id : null, q = useGet<Rendition>(path);
  useFollows(path, item.transcript_version);
  const canEdit = item.status === 'needs_review' && atLeast(item.my_role, 'operator');
  const lines = useMemo(() => new Map((q.data?.segments ?? []).map((s) => [s.segment_id, s])), [q.data]);
  const rid = current?.id, gone = !!current?.earlier || past;
  // From the translation itself, and from the file that was made of it while both speak of the same text.
  const made = language ? newest(item, 'translated_file', language) : undefined;
  const odd = useMemo(() => new Set([...(q.data?.numbers_differ ?? []), ...(made?.status === 'done' && !made.stale ? (made.warnings ?? []).filter((w) => w.code === 'numbers_differ').flatMap((w) => spots(w)).flatMap((s) => ('line' in s && segments[s.line - 1] ? [segments[s.line - 1]!.id] : [])) : [])]), [q.data, made, segments]);
  const lost = useMemo(() => new Set(q.data?.corrections_left ?? []), [q.data]);
  const beside = useCallback<Beside>((seg: Segment) => {
    const line = lines.get(seg.id);
    const id = lineKey(rid!, seg.id);
    return <Line key={seg.id} rid={rid!} seg={seg} item={item} draft={drafts[id] ?? null} setDraft={(d) => setDraft(id, d)} revision={line?.revision ?? 0} old={!!line?.stale} odd={odd.has(seg.id) && !line?.edited} left={lost.has(seg.id) && !line?.edited} text={line?.text ?? null} edited={line?.edited ?? false} canEdit={canEdit} lang={language} certified={item.status === 'certified'} />;
  }, [lines, odd, lost, rid, canEdit, language, item, drafts, setDraft]);
  /** The places of these passages, in a translation that stands by itself its own ones. What a person has corrected since is settled. */
  const own = gone ? (q.data?.segments ?? []).map((s) => s.segment_id) : segments.map((s) => s.id);
  const at = (ids: string[] | undefined) => { const open = new Set(ids); return own.flatMap((id, i) => (open.has(id) && !lines.get(id)?.edited ? [i + 1] : [])); };
  return { past, setVersion: (id) => { setWanted(language); setVersion(id); }, language, setLanguage, current, data: q.data, error: q.error, beside: on && q.data && !gone ? beside : null, gone: on && gone ? q.data ?? null : null, languages, odd: at(q.data?.numbers_differ), left: at(q.data?.corrections_left) };
}

/** What somebody has to look at in one line, whichever version it is in. */
function LineNotes({ old, odd, left: lost }: { old: boolean; odd: boolean; left: boolean }) {
  const t = useT();
  return (
    <>
      {old && <p className="seg-note" data-testid="old-line">{t('The original has changed since this was translated: its words, who is speaking, a settled word or how it is divided. Compare them.', 'Teks asal telah berubah sejak ini diterjemah: perkataannya, siapa yang bercakap, perkataan yang diputuskan atau pembahagiannya. Bandingkan kedua-duanya.')}</p>}
      {odd && <p className="seg-note" data-testid="odd-numbers">{t('The numbers here are not those of the original. Compare them.', 'Angka di sini tidak sama dengan teks asal. Bandingkan kedua-duanya.')}</p>}
      {lost && <p className="seg-note" data-testid="left-line">{t('A person had corrected this before the original changed. Read it again.', 'Seseorang telah membetulkan baris ini sebelum teks asal berubah. Baca semula.')}</p>}
    </>
  );
}

function Line({ rid, seg, item, draft, setDraft, revision, old, odd, left: lost, text, edited, canEdit, lang, certified }: { rid: string; seg: Segment; item: Item; draft: LineDraft | null; setDraft: (d: Change) => void; revision: number; old: boolean; odd: boolean; left: boolean; text: string | null; edited: boolean; canEdit: boolean; lang: string; certified: boolean }) {
  const t = useT(), segmentId = seg.id;
  // Someone changed the original beside it meanwhile: a correction is about what the person has compared it with.
  const moved = !!draft && draft.source.revision !== seg.revision;
  // Someone corrected this line meanwhile: show their wording beside mine, and save over it only when asked again.
  const newer = !!draft && text !== null && revision > draft.revision;
  useEffect(() => { if (newer) setDraft((d) => (d && revision > d.revision ? { ...d, revision, theirs: text } : d)); });
  const [past, setPast] = useState(false);
  const [ask, setAsk] = useState(false);
  const save = useAction(async () => {
    const sent = draft!, next = sent.text.trim(), made = sent.revision + 1;
    try { await patch('/renditions/' + rid + '/segments/' + segmentId, { text: next, expected_revision: sent.revision, expected_source_revision: sent.source.revision }); } catch (e) {
      if (isOutdated(e)) invalidate('/renditions/' + rid, '/items/' + item.id + '/segments');
      throw e;
    }
    // What was typed since the save began stays open, on top of what is stored now.
    setDraft((d) => left(d, sent, ['text'], { from: next, revision: made, theirs: null }));
    setCached<Rendition>('/renditions/' + rid, (r) => ({ ...r, segments: (r.segments ?? []).map((s) => (s.segment_id === segmentId ? { ...s, text: next, edited: true, revision: made, stale: false } : s)) }));
    outrun('/renditions/' + rid);
    // Whether the whole translation is still out of date, and which files are older now, is for the server to say.
    invalidate('/items');
    invalidate('/renditions/' + rid + '/segments/' + segmentId + '/history');
  });
  // The answer to a save was lost, but the line now says what was sent: it is saved.
  const arrived = !!draft && !!save.error && draft.theirs !== null && draft.theirs === draft.text.trim();
  useEffect(() => { if (arrived) setDraft(null); });
  if (draft) {
    return (
      <div className="line-edit">
        {draft.theirs !== null && <div className="theirs"><p className="notice-title">{t('The line as it is now:', 'Baris seperti sekarang:')}</p><p dir={direction(lang)} lang={lang}>{draft.theirs}</p></div>}
        <textarea dir={direction(lang)} lang={lang} aria-label={t('Translation of this passage', 'Terjemahan petikan ini')} value={draft.text} rows={Math.max(2, Math.ceil(draft.text.length / 45))} autoFocus={draft.text === text} onChange={(e) => { const text = e.target.value; setDraft((d) => ({ ...(d ?? draft), text })); }}
          onKeyDown={(e) => { if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) { e.preventDefault(); if (!moved && draft.text.trim()) void save.run(); } else if (e.key === 'Escape') { e.preventDefault(); if (draft.text === text) setDraft(null); else setAsk(true); } }} />
        {ask && <DropDialog drop={() => setDraft(null)} onClose={() => setAsk(false)} />}
        {moved && <Moved item={item} list={[{ key: seg.id, was: draft.source, now: seg }]} title={t('The original changed while you were writing', 'Teks asal berubah semasa anda menulis')} onSeen={() => { save.clear(); setDraft((d) => d && { ...d, source: seg }); }}>{t('Your text is still here. Compare it with the original as it is now before you save it.', 'Teks anda masih di sini. Bandingkan dengan teks asal seperti sekarang sebelum menyimpannya.')}</Moved>}
        <ErrorNote error={save.error} />
        <div className="row"><Button small kind="primary" busy={save.busy} disabled={moved || !draft.text.trim()} onClick={() => void save.run()}>{draft.theirs !== null ? t('Save mine over it', 'Simpan teks saya') : t('Save translation', 'Simpan terjemahan')}</Button><Button small disabled={save.busy} onClick={() => { if (draft.text === text) setDraft(null); else setAsk(true); }}>{t('Cancel', 'Batal')}</Button></div>
      </div>
    );
  }
  return (
    <div className="line">
      <Rule state={certified ? 'certified' : edited ? 'edited' : 'machine'} />
      {text === null ? <p className="muted">{t('Not translated: this passage was added later.', 'Belum diterjemah: petikan ini ditambah kemudian.')}</p> : <p dir={direction(lang)} lang={lang} className="seg-text"><Highlight text={text} /></p>}
      {text !== null && <LineNotes old={old} odd={odd} left={lost} />}
      {canEdit && text !== null && <Button small kind="quiet" icon="edit" aria-label={t('Correct this translation', 'Betulkan terjemahan ini')} onClick={() => setDraft({ from: text, text, revision, theirs: null, lang, source: seg })} />}
      {edited && text !== null && <Button small kind="quiet" icon="clock" aria-expanded={past} aria-label={t('Changes to this translation', 'Perubahan pada terjemahan ini')} onClick={() => setPast(!past)} />}
      {past && <Past rid={rid} segmentId={segmentId} lang={lang} />}
    </div>
  );
}

/** Every wording this line has had, the machine's first. */
function Past({ rid, segmentId, lang }: { rid: string; segmentId: string; lang: string }) {
  const t = useT();
  const q = useGet<{ items: LineRevision[] }>('/renditions/' + rid + '/segments/' + segmentId + '/history');
  return (
    <div className="line-past"><Load q={q}>{(d) => <ol>{d.items.map((r, i) => (
      <li key={r.rev}><Rule state={r.source === 'human' ? 'edited' : 'machine'} /><div className="stack-s"><p className="muted small-text">{(r.source === 'human' ? t('Changed by ', 'Diubah oleh ') + (r.author?.name ?? '') : t('Written by the machine', 'Ditulis oleh mesin')) + ', ' + exact(r.at)}</p>
        {i ? <div dir={direction(lang)}><Diff before={d.items[i - 1]!.text} after={r.text} /></div> : <p className="quote" dir={direction(lang)} lang={lang}><Signs text={r.text} /></p>}</div></li>
    ))}</ol>}</Load></div>
  );
}

/** Passages of the text as places to go to. */
function Places({ at, open }: { at: number[]; open: (s: Spot) => (() => void) | null }) {
  const t = useT();
  return <p className="spots">{at.slice(0, 12).map((n) => <button type="button" key={n} className="source" onClick={open({ line: n }) ?? undefined}>{t('Passage ', 'Petikan ') + n}</button>)}{at.length > 12 && <span className="muted">{t('and ' + num(at.length - 12) + ' more, marked in the text', 'dan ' + num(at.length - 12) + ' lagi, bertanda dalam teks')}</span>}</p>;
}
/** Its places lead to its own lines: the passages of this page may be others. */
const toEarlier = (s: Spot) => ('line' in s ? () => { const e = document.getElementById('earlier-' + s.line); e?.scrollIntoView({ block: 'center' }); e?.focus({ preventScroll: true }); } : null);
/** A translation of an earlier transcript, or one that is not the newest, by itself: the text it was made from may not be the one on this page. */
export function EarlierLines({ r }: { r: Rendition }) {
  const odd = new Set(r.numbers_differ), lost = new Set(r.corrections_left);
  return <ol className="earlier-lines" data-testid="earlier-lines">{(r.segments ?? []).map((s, i) => <li key={s.segment_id} id={'earlier-' + (i + 1)} tabIndex={-1}><Rule state={s.edited ? 'edited' : 'machine'} /><p dir={direction(r.language)} lang={r.language} className="seg-text"><Signs text={s.text} /></p><LineNotes old={!!s.stale} odd={odd.has(s.segment_id) && !s.edited} left={lost.has(s.segment_id) && !s.edited} /></li>)}</ol>;
}
export function TranslationBar({ item, tr, open, typed }: { item: Item; tr: TranslationState; open: (s: Spot) => (() => void) | null; /** A correction of this translation is not saved. */ typed: boolean }) {
  const t = useT(), differs = useDiffers(), places = tr.gone ? toEarlier : open;
  const verdict = useVerdict(item.department_id, item.classification, 'translate');
  useAgeNow(item.id);
  const operator = atLeast(item.my_role, 'operator');
  const [want, setWant] = useState('');
  const [adding, setAdding] = useState(false), [ask, setAsk] = useState(false);
  const doc = item.kind === 'document';
  const file = tr.language && !tr.past ? newest(item, 'translated_file', tr.language) : undefined;
  // The file made of it says the same of its lines: one notice is enough, as long as it is open and names them.
  const told = new Set(file?.status === 'done' && !file.stale ? (file.warnings ?? []).filter((w) => w.code === 'numbers_differ' && !w.acknowledged_at).flatMap((w) => spots(w)).map((s) => ('line' in s ? s.line : 0)) : []), unsaid = tr.odd.some((n) => !told.has(n));
  const make = useAction(async (kind: 'translation' | 'translated_file', language: string) => {
    await post('/items/' + item.id + '/renditions', { kind, language });
    invalidate('/items/' + item.id);
    if (kind === 'translation') { tr.setLanguage(language); setAdding(false); }
  });
  const job = item.jobs.find((j) => (j.kind === 'translate' || j.kind === 'translate_file') && (j.status === 'running' || j.status === 'queued'));
  const available = (c: string) => !tr.languages.includes(c) && !(c === 'tl' && tr.languages.includes('fil')) &&
    !(item.languages_detected.length === 1 && (item.languages_detected[0] === c || (c === 'tl' && item.languages_detected[0] === 'fil')));
  const option = (l: string) => <option key={l} value={l}>{languageName(l)}</option>;
  const first = tr.languages.length === 0;
  const again = operator && tr.language !== 'yue' && <Button small busy={make.busy} onClick={() => { if (typed) setAsk(true); else void make.run('translation', tr.language); }}>{t('Translate again', 'Terjemah semula')}</Button>;
  return (
    <div className="stack">
      {!first && (
        <div className="row bar">
          <SelectField className="inline" label={t('Translation in', 'Terjemahan dalam')} value={tr.language} onChange={(e) => tr.setLanguage(e.target.value)}>{tr.languages.map((l) => <option key={l} value={l}>{languageName(l)}</option>)}</SelectField>
          {operator && !adding && <Button small icon="plus" onClick={() => setAdding(true)}>{t('Another language', 'Bahasa lain')}</Button>}
          <Versions list={results(item, 'translation', tr.language)} newest={newest(item, 'translation', tr.language)} value={tr.current?.id ?? ''} onChange={tr.setVersion} />
          {doc && !tr.past && tr.current?.status === 'done' && !tr.current.earlier && (file?.status === 'done' && !file.stale ? <LinkButton small icon="download" download href={BASE + '/renditions/' + file.id + '/file'}>{t('Download translated file', 'Muat turun fail terjemahan')}</LinkButton>
            : operator && tr.language !== 'yue' && <Button small icon="download" busy={make.busy || working(file)} onClick={() => void make.run('translated_file', tr.language)}>{working(file) ? t('Making the translated file', 'Menyediakan fail terjemahan') : file?.stale ? t('Make translated file again', 'Buat semula fail terjemahan') : t('Make translated file', 'Buat fail terjemahan')}</Button>)}
        </div>
      )}
      {(first || adding) && (operator ? (
        <Form busy={make.busy} className="panel form" onSubmit={(e) => { e.preventDefault(); if (want) void make.run('translation', want); }}>
          {first && <h2>{t('Translate this', 'Terjemahkan ini')}</h2>}
          <SelectField label={t('Into', 'Ke dalam')} value={want} required onChange={(e) => setWant(e.target.value)}><option value="">{t('Choose a language', 'Pilih bahasa')}</option>{MAIN_TARGETS.filter(available).map(option)}
            <optgroup label={t('Other', 'Lain-lain')}>{otherTargets().filter(available).map(option)}</optgroup>
          </SelectField>
          {OTHER_TARGETS.includes(want) && <p className="hint">{targetAdvice()}</p>}
          <AiNotice verdict={verdict} c={item.classification} what={t('The text', 'Teks ini')} />
          <ErrorNote error={make.error} />
          <div className="form-actions"><Button type="submit" kind="primary" busy={make.busy} disabled={!want || blocked(verdict)}>{t('Translate', 'Terjemah')}</Button>{adding && <LeaveButton onClick={() => setAdding(false)}>{t('Cancel', 'Batal')}</LeaveButton>}</div>
        </Form>
      ) : <p className="muted">{t('No translation has been made yet.', 'Belum ada terjemahan.')}</p>)}
      {!adding && !first && <ErrorNote error={make.error} />}
      {working(tr.current) && <Progress value={job?.progress ?? null} label={job?.waits_until ? jobStage(job) : t('Translating into ', 'Menterjemah ke bahasa ') + languageName(tr.language)} />}
      {(working(tr.current) || working(file)) && <StopJob item={item} is={(k) => k === 'translate' || k === 'translate_file'} />}
      {tr.current?.status === 'failed' && <Notice tone="danger" actions={operator && tr.language !== 'yue' && <Button small onClick={() => void make.run('translation', tr.language)}>{t('Try again', 'Cuba lagi')}</Button>}>{workStatusName('failed')}. {t('No translation was made.', 'Tiada terjemahan dibuat.')}</Notice>}
      {tr.past && tr.current && <NotNewest r={tr.current} toNewest={() => tr.setVersion('')} />}
      {!tr.past && tr.current?.stale && tr.current.status === 'done' && (tr.current.earlier ? <Earlier actions={again} /> : <Notice tone="warn" actions={again}>{whyOld(t, tr.current.differs)}</Notice>)}
      {ask && <ReplaceDialog action={t('Translate again now', 'Terjemah semula sekarang')} go={() => void make.run('translation', tr.language)} onClose={() => setAsk(false)}>{t('A correction that is saved first is taken over into the new translation. If you go on now, yours stays open, and you can save it beside the new line when the translation is ready.', 'Pembetulan yang disimpan dahulu dibawa ke terjemahan baharu. Jika anda meneruskan sekarang, pembetulan anda kekal terbuka, dan anda boleh menyimpannya di sebelah baris baharu apabila terjemahan siap.')}</ReplaceDialog>}
      {tr.data && unsaid && <div data-testid="odd-list"><Notice tone="warn" title={t(tr.odd.length === 1 ? 'In 1 passage the numbers are not those of the original' : 'In ' + num(tr.odd.length) + ' passages the numbers are not those of the original', 'Dalam ' + num(tr.odd.length) + ' petikan, angkanya tidak sama dengan teks asal')}><p>{t('Compare amounts, dates and numbers before you use the translation.', 'Bandingkan jumlah, tarikh dan nombor sebelum menggunakan terjemahan ini.')}{!tr.gone && t(' Once you have corrected a line, its mark is gone.', ' Setelah anda membetulkan sesuatu baris, tandanya hilang.')}</p>
        <Places at={tr.odd} open={places} /></Notice></div>}
      {tr.data && tr.left.length > 0 && <div data-testid="left-list"><Notice tone="warn" title={t(tr.left.length === 1 ? 'The correction of 1 passage was not taken over' : 'The corrections of ' + num(tr.left.length) + ' passages were not taken over', 'Pembetulan bagi ' + num(tr.left.length) + ' petikan tidak dibawa ke terjemahan ini')}><p>{t('Somebody had corrected the earlier translation there, but the original has changed since. What stands there now was written by the machine.', 'Seseorang telah membetulkan terjemahan terdahulu di situ, tetapi teks asal telah berubah sejak itu. Yang ada di situ sekarang ditulis oleh mesin.')}{tr.gone ? t(' Read it with care.', ' Baca dengan teliti.') : t(' Read it, and correct it again where needed.', ' Baca, dan betulkan semula jika perlu.')}</p>
        <Places at={tr.left} open={places} /></Notice></div>}
      {doc && file?.status === 'done' && file.earlier && !tr.current?.earlier && <div data-testid="earlier-file"><Notice tone="warn" title={t('The translated file belongs to an earlier transcript', 'Fail terjemahan ini milik transkrip terdahulu')}>{t('It is not given out any more. Make the file again.', 'Ia tidak lagi diberikan. Buat semula fail itu.')}</Notice></div>}
      {doc && file?.status === 'done' && file.stale && !file.earlier && <div data-testid="old-file"><Notice tone="warn" title={t('The translated file is out of date', 'Fail terjemahan ini lapuk')}>{!!file.differs?.length && t('Changed since it was made: ', 'Berubah selepas ia dibuat: ') + differs(file.differs) + '. '}{tr.current?.stale ? t('Translate again first, then make the file again.', 'Terjemahkan semula dahulu, kemudian buat semula fail itu.') : t('Make the file again.', 'Buat semula fail itu.')} <a href={BASE + '/renditions/' + file.id + '/file?allow_stale=true'} download>{t('Download the out-of-date file all the same', 'Muat turun juga fail yang lapuk')}</a>{t('. Its name says that it is out of date.', '. Nama fail itu menyatakan bahawa ia lapuk.')}</Notice></div>}
      {doc && file?.status === 'done' && !file.stale && <Older mark={file} busy={make.busy} again={operator && tr.language !== 'yue' ? () => void make.run('translated_file', tr.language) : undefined} />}
      {file?.status === 'done' && !file.earlier && file.warnings && file.warnings.length > 0 && <><OpenWarnings item={item} list={file.warnings} open={file.stale ? () => null : open} /><SettledWarnings list={file.warnings} /></>}
      {tr.error ? <Notice tone="danger">{errorText(tr.error)}</Notice> : null}
    </div>
  );
}
