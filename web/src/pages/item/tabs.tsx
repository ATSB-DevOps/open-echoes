import { useEffect, useRef, useState, type ReactNode } from 'react';
import { post } from '../../lib/api';
import { atLeast } from '../../lib/access';
import { dateTime, jobStage, languageName, num, statementState } from '../../lib/format';
import { useT, useLang } from '../../lib/i18n';
import { invalidate, useAction, useFollows, useGet, type Query } from '../../lib/query';
import { Link, navigate, useParam } from '../../lib/router';
import type { Item, Page, Rendition, RenditionKind, Segment, SegmentList, Statement, Template } from '../../lib/types';
import { alike, unlinked } from '../../lib/hints';
import { flagNotes, placeName, whoSpoke } from './model';
import { clock } from '../../lib/timing';
import { AiNotice, blocked, useVerdict } from '../../ui/ai';
import { Button, Check, Empty, ErrorNote, Form, Load, Notice, Progress, Rule, Section, SelectField } from '../../ui/kit';
import { whyOld } from '../../lib/older';
import { Earlier, NotNewest, Versions } from '../../ui/older';
import { StopJob } from '../../ui/export';
import { Source } from '../../ui/source';
import { newest, results } from './lines';
import { working } from './translation';
import { Signs } from '../../ui/signs';

type SourceProps = { item: Item; byId: ReadonlyMap<string, Segment>; openSource: (ids: readonly string[]) => void };

/** A summary and a fact list are made and shown in the same way: ask once, wait, read, make again when out of date. */
function Made({ item, lines, kind, title, text, action, children }: { item: Item; lines: Query<SegmentList>; kind: Extract<RenditionKind, 'summary' | 'extraction'>; title: string; text: string; action: string; children: (r: Rendition, /** The lines of the transcript, only while this is known to say what they say now. */ now: readonly Segment[] | null) => ReactNode }) {
  const t = useT();
  const { lang } = useLang();
  const verdict = useVerdict(item.department_id, item.classification, kind === 'extraction' ? 'extract' : 'summary');
  const [language, setLanguage] = useState<string>(lang);
  const [version, setVersion] = useParam('version');
  const last = newest(item, kind), list = results(item, kind), named = list.find((r) => r.id === version), current = named ?? last, past = !!named && named.id !== last?.id;
  const choice = <Versions list={list} newest={last} value={current?.id ?? ''} onChange={setVersion} languages={new Set(list.map((r) => r.language)).size > 1} />;
  const path = current?.status === 'done' ? '/renditions/' + current.id : null, q = useGet<Rendition>(path);
  // The same request as the page's own, so that no aid is shown while the item is being asked for again.
  const whole = useGet<Item>('/items/' + item.id);
  useFollows(path, item.transcript_version);
  const make = useAction(async () => { await post('/items/' + item.id + '/renditions', { kind, language }); setVersion(''); invalidate('/items/' + item.id); });
  const operator = atLeast(item.my_role, 'operator');
  const job = item.jobs.find((j) => j.kind === kind && (j.status === 'running' || j.status === 'queued'));
  if (working(current)) return <div className="stack">{choice}<Progress value={job?.progress ?? null} label={jobStage(job)} /><StopJob item={item} is={(k) => k === kind} /></div>;
  const form = operator && (
    <Form busy={make.busy} className="form" onSubmit={(e) => { e.preventDefault(); void make.run(); }}>
      <SelectField label={t('Write it in', 'Tulis dalam')} value={language} onChange={(e) => setLanguage(e.target.value)}>{['en', 'ms', 'zh', 'ta'].map((l) => <option key={l} value={l}>{languageName(l)}</option>)}</SelectField>
      <AiNotice verdict={verdict} c={item.classification} what={t('The text', 'Teks ini')} />
      <ErrorNote error={make.error} />
      <div className="form-actions"><Button type="submit" kind={current?.status === 'done' ? 'plain' : 'primary'} busy={make.busy} disabled={blocked(verdict)}>{current?.status === 'done' ? t('Make it again', 'Buat semula') : action}</Button></div>
    </Form>
  );
  if (!current || current.status !== 'done') {
    return <>{choice}<Empty title={title} action={form || undefined}>{current?.status === 'failed' ? <Notice tone="danger">{t('The last try did not work.', 'Percubaan terakhir tidak berjaya.')}</Notice> : text}</Empty></>;
  }
  return (
    <div className="stack">{choice}<Load q={q}>{(r) => (
      <div className="stack-l">
        {past ? <NotNewest r={current} toNewest={() => setVersion('')} /> : current.earlier ? <Earlier>{operator && t('Make a new one below.', 'Buat yang baharu di bawah.')}</Earlier> : current.stale && <Notice tone="warn">{whyOld(t, current.differs)} {t('Make it again to include the changes.', 'Buat semula untuk memasukkan perubahan.')}</Notice>}
        <p className="machine-note"><Rule state="machine" />{t('Written by a machine on ', 'Ditulis oleh mesin pada ') + dateTime(r.created_at)}. {t('It is an aid, not part of the record. Check it against the source.', 'Ia bantuan sahaja, bukan sebahagian daripada rekod. Semak dengan sumbernya.')}</p>
        {!!r.discarded && <Notice tone="warn">{r.discarded === 1 ? t('1 entry was left out, because the machine did not name a place in the source for it.', '1 perkara ditinggalkan, kerana mesin tidak menamakan tempatnya dalam sumber.') : t(num(r.discarded) + ' entries were left out, because the machine did not name a place in the source for them.', num(r.discarded) + ' perkara ditinggalkan, kerana mesin tidak menamakan tempatnya dalam sumber.')}</Notice>}
        {!!r.invented && <Notice tone="warn">{t(r.invented === 1 ? 'The machine named 1 place that does not exist. It was taken out. Check each entry against its source.' : 'The machine named ' + num(r.invented) + ' places that do not exist. They were taken out. Check each entry against its source.', 'Mesin menamakan ' + num(r.invented) + ' tempat yang tidak wujud. Ia telah dibuang. Semak setiap perkara dengan sumbernya.')}</Notice>}
        {/* The item is loaded again with a new pass, this may still be what was loaded before it. */}
        {children({ ...r, earlier: current.earlier }, !whole.loading && !whole.error && !q.loading && !q.error && !lines.loading && !lines.error && lines.data && Number.isInteger(item.transcript_version) && lines.data.transcript_version === item.transcript_version
          && r.id === current.id && r.kind === kind && r.status === 'done' && !current.earlier && !current.stale && !current.outdated && !r.earlier && !r.stale && !r.outdated ? lines.data.items : null)}
        {operator && !past && <details className="again"><summary>{t('Make it again', 'Buat semula')}</summary>{form}</details>}
      </div>
    )}</Load></div>
  );
}

const BATCH = 200;
function Unlinked({ item, lines, points, openSource }: { item: Item; lines: readonly Segment[]; points: NonNullable<Rendition['points']>; openSource: SourceProps['openSource'] }) {
  const t = useT();
  const [open, setOpen] = useState(false), [shown, setShown] = useState(BATCH);
  const rows = useRef<HTMLUListElement>(null);
  // The button that added rows stands behind them, so the first of them takes the focus.
  useEffect(() => { if (shown > BATCH) rows.current?.children[shown - BATCH]?.querySelector('button')?.focus(); }, [shown]);
  const found = unlinked(lines, points);
  if (!found?.total) return null;
  const { list, total } = found, n = num(list.length);
  const number = new Map(lines.map((s, i) => [s.id, i + 1]));
  return (
    <div className="unlinked">
      <p><strong>{list.length === 1 ? t('1 of ' + num(total) + ' lines is not linked from any point.', '1 daripada ' + num(total) + ' baris tidak dipautkan daripada mana-mana isi.') : t(n + ' of ' + num(total) + ' lines are not linked from any point.', n + ' daripada ' + num(total) + ' baris tidak dipautkan daripada mana-mana isi.')}</strong> <span className="muted">{t('A linked line can still be only partly reflected. Check the source.', 'Baris yang dipautkan pun mungkin hanya sebahagiannya dicerminkan. Semak sumbernya.')}</span></p>
      {list.length > 0 && <details onToggle={(e) => setOpen(e.currentTarget.open)}><summary>{t('Show them', 'Tunjukkan')}</summary>
        {open && <ul ref={rows}>{list.slice(0, shown).map((s) => {
          const line = t('Line ', 'Baris ') + number.get(s.id), at = s.start_ms !== null ? clock(s.start_ms, s.start_ms >= 3_600_000) : placeName(s.locator) || line;
          return (
            <li key={s.id}><button type="button" className="source tnum" aria-label={at === line ? line : line + ', ' + at} onClick={() => openSource([s.id])}>{at}</button>
              <span className="muted">{whoSpoke(item, s.speaker)}</span><p><Signs text={s.text} /></p>{flagNotes(s.flags).map((note) => <span key={note} className="seg-note">{note}</span>)}</li>
          );
        })}</ul>}
        {open && list.length > shown && <Button onClick={() => setShown(shown + BATCH)}>{t('Show more', 'Tunjukkan lagi')}</Button>}
      </details>}
    </div>
  );
}

export function Summary({ item, byId, openSource, lines }: SourceProps & { lines: Query<SegmentList> }) {
  const t = useT();
  return (
    <Made item={item} lines={lines} kind="summary" title={t('No summary yet', 'Belum ada ringkasan')} text={t('A short list of the main points. Each one links to the place it came from.', 'Senarai pendek isi utama. Setiap satu dipautkan ke tempat asalnya.')} action={t('Summarise', 'Ringkaskan')}>
      {(r, now) => <>
        {now && Array.isArray(r.points) && <Unlinked key={r.id} item={item} lines={now} points={r.points} openSource={openSource} />}
        {!r.points?.length ? <p>{t('Nothing was found that belongs in a summary.', 'Tiada apa-apa ditemui untuk diringkaskan.')}</p> : <ol className="points">{r.points.map((p, i) => <li key={i}><p lang={r.language}><Signs text={p.text} /></p><Source earlier={r.earlier} ids={p.segment_ids} byId={byId} open={openSource} /></li>)}</ol>}
      </>}
    </Made>
  );
}

export function Facts({ item, byId, openSource, lines }: SourceProps & { lines: Query<SegmentList> }) {
  const t = useT();
  const names: Record<string, string> = {
    person: t('People', 'Orang'), date: t('Dates and times', 'Tarikh dan masa'), time: t('Dates and times', 'Tarikh dan masa'), place: t('Places', 'Tempat'), location: t('Places', 'Tempat'), organisation: t('Organisations', 'Organisasi'), organization: t('Organisations', 'Organisasi'),
    amount: t('Amounts', 'Jumlah'), money: t('Amounts', 'Jumlah'), event: t('Events', 'Peristiwa'), id_number: t('Identity and plate numbers', 'Nombor pengenalan dan plat'), identifier: t('Identity and plate numbers', 'Nombor pengenalan dan plat'), phone: t('Phone numbers', 'Nombor telefon'), object: t('Things', 'Benda'),
  };
  return (
    <Made item={item} lines={lines} kind="extraction" title={t('No facts listed yet', 'Belum ada senarai fakta')} text={t('Names, dates, places and amounts that were mentioned, and questions that were left unanswered.', 'Nama, tarikh, tempat dan jumlah yang disebut, serta soalan yang belum terjawab.')} action={t('List the facts', 'Senaraikan fakta')}>
      {(r, now) => {
        // Only between names whose places can both be opened.
        const here = new Set(now?.map((s) => s.id)), hints = alike((r.entities ?? []).filter((e) => e.segment_ids.length > 0 && e.segment_ids.every((id) => here.has(id))));
        const groups = new Map<string, NonNullable<Rendition['entities']>>();
        for (const e of r.entities ?? []) { const k = names[e.type.toLowerCase()] ?? e.type; groups.set(k, [...(groups.get(k) ?? []), e]); }
        return (
          <>
            {(r.gaps ?? []).length > 0 && <Section title={t('Still to ask', 'Masih perlu ditanya')}><ul className="gaps">{r.gaps!.map((g, i) => <li key={i}><p className="gap-q">{g.question}</p><p className="muted">{g.why}</p></li>)}</ul></Section>}
            <div className="fact-groups">{[...groups].map(([k, list]) => <section key={k}><h3>{k}</h3><ul>{list.map((e, i) => { const hint = hints.get(e); return <li key={i}><span><Signs text={e.text} /></span><Source earlier={r.earlier} ids={e.segment_ids} byId={byId} open={openSource} />
              {hint && <div className="alike"><span>{hint.any ? t('Could be any of:', 'Mungkin salah satu daripada:') : t('May be the same as:', 'Mungkin sama dengan:')}</span>{hint.others.slice(0, 5).map((o, n) => <span key={n} className="alike-one"><Signs text={o.text} /> <Source earlier={r.earlier} ids={o.segment_ids} byId={byId} open={openSource} /></span>)}{hint.others.length > 5 && <span>{t('and ' + num(hint.others.length - 5) + ' more', 'dan ' + num(hint.others.length - 5) + ' lagi')}</span>}</div>}
            </li>; })}</ul></section>)}</div>
            {hints.size > 0 && <p className="muted">{t('Name hints follow fixed rules and may be wrong. Listen or look before relying on one. Not every match is shown.', 'Petunjuk nama mengikut peraturan tetap dan mungkin salah. Dengar atau lihat dahulu sebelum bergantung padanya. Tidak semua padanan ditunjukkan.')}</p>}
            {!groups.size && <p>{t('No names, dates or places were found.', 'Tiada nama, tarikh atau tempat ditemui.')}</p>}
          </>
        );
      }}
    </Made>
  );
}

export function StatementsTab({ item }: { item: Item }) {
  const t = useT();
  const [adding, setAdding] = useState(false);
  const operator = atLeast(item.my_role, 'operator');
  if (adding || (!item.statements.length && operator)) return <NewStatement item={item} onCancel={item.statements.length ? () => setAdding(false) : null} />;
  if (!item.statements.length) return <Empty title={t('No statement yet', 'Belum ada pernyataan')}>{t('An operator of this case can prepare one from this recording.', 'Pengendali kes ini boleh menyediakannya daripada rakaman ini.')}</Empty>;
  return (
    <div className="stack">
      <ul className="ledger">{item.statements.map((s) => (
        <li key={s.id}><Link href={'/statements/' + s.id} className="ledger-main">{s.template_name}</Link><span>{languageName(s.language)}</span><span className={s.status === 'locked' ? 'tag good' : 'tag'}>{statementState(s)}</span>{!!s.sent_back && <span className="muted">{s.sent_back === 1 ? t('Sent back once', 'Dikembalikan sekali') : t('Sent back ' + s.sent_back + ' times', 'Dikembalikan ' + s.sent_back + ' kali')}</span>}{s.supplementary_to && <span className="muted">{t('Adds to an earlier statement', 'Tambahan kepada pernyataan terdahulu')}</span>}<span className="muted">{dateTime(s.created_at)}</span></li>
      ))}</ul>
      {operator && <div><Button icon="plus" onClick={() => setAdding(true)}>{t('Prepare another statement', 'Sediakan pernyataan lain')}</Button></div>}
    </div>
  );
}
function NewStatement({ item, onCancel }: { item: Item; onCancel: (() => void) | null }) {
  const t = useT();
  const { lang } = useLang();
  const q = useGet<Page<Template>>('/templates');
  const verdict = useVerdict(item.department_id, item.classification, 'statement_draft');
  const [language, setLanguage] = useState<string>(lang);
  const [template, setTemplate] = useState('');
  const [draft, setDraft] = useState(true);
  const all = (q.data?.items ?? []).filter((x) => x.built_in || x.department_id === item.department_id);
  const shown = all.filter((x) => x.language === language);
  const chosen = shown.find((x) => x.id === template) ?? shown[0];
  const ai = draft && !blocked(verdict);
  const make = useAction(async () => {
    const s = await post<Statement>('/items/' + item.id + '/statements', { template_id: chosen!.id, language, ai_draft: ai });
    invalidate('/items/' + item.id);
    navigate('/statements/' + s.id);
  });
  return (
    <Load q={q}>{() => (
      <Form busy={make.busy} className="panel form" onSubmit={(e) => { e.preventDefault(); void make.run(); }}>
        <h2>{t('Prepare a statement', 'Sediakan pernyataan')}</h2>
        <div className="form-row">
          <SelectField label={t('Language of the statement', 'Bahasa pernyataan')} value={language} onChange={(e) => { setLanguage(e.target.value); setTemplate(''); }}>{[...new Set(['en', 'ms', ...all.map((x) => x.language)])].map((l) => <option key={l} value={l}>{languageName(l)}</option>)}</SelectField>
          <SelectField label={t('Form', 'Borang')} value={chosen?.id ?? ''} onChange={(e) => setTemplate(e.target.value)}>{shown.map((x) => <option key={x.id} value={x.id}>{x.name}</option>)}</SelectField>
        </div>
        <Check label={t('Write a first draft from the recording', 'Tulis draf pertama daripada rakaman')} hint={t('Each answer is linked to the place in the recording it came from. You check and change everything before anyone signs.', 'Setiap jawapan dipautkan ke tempat asalnya dalam rakaman. Anda menyemak dan mengubah semuanya sebelum sesiapa menandatangani.')} checked={ai} disabled={blocked(verdict)} onChange={(e) => setDraft(e.target.checked)} />
        {(draft || blocked(verdict)) && <AiNotice verdict={verdict} c={item.classification} what={t('The transcript', 'Transkrip ini')} />}
        <ErrorNote error={make.error} />
        <div className="form-actions"><Button type="submit" kind="primary" busy={make.busy} disabled={!chosen}>{ai ? t('Write the draft', 'Tulis draf') : t('Start with an empty form', 'Mula dengan borang kosong')}</Button>{onCancel && <Button onClick={onCancel}>{t('Cancel', 'Batal')}</Button>}</div>
      </Form>
    )}</Load>
  );
}
