import { useWindowVirtualizer } from '@tanstack/react-virtual';
import { memo, useCallback, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent, type MouseEvent, type ReactNode } from 'react';
import { isOutdated, patch, post } from '../../lib/api';
import { putBack } from '../../lib/compare';
import { textState, written } from '../../lib/editing';
import { markedTokens } from '../../lib/findMarks';
import { useT } from '../../lib/i18n';
import { usePlayer, type Player } from '../../lib/player';
import { invalidate, setCached, useAction } from '../../lib/query';
import { speakerRoleName } from '../../lib/format';
import { clock, segmentAt, splitTime, tokenAt, type Place, type Token } from '../../lib/timing';
import type { Reading } from '../../lib/readings';
import { left } from '../../lib/typed';
import type { Item, Rendition, Segment, Speaker } from '../../lib/types';
import { Button, DropDialog, ErrorNote, Notice, Rule, toast } from '../../ui/kit';
import { placeName, readingsOf, speakerName, speakerSlot, tokensOf, whoSpoke, flagNotes } from './model';
import { marksFor } from '../../lib/capture';
import { Signs } from '../../ui/signs';
import { Highlight, Highlights, useTranscriptFind } from './find';
import { NamingCosts } from '../../ui/trace';
import { DeviceMarks } from './capture';
import { ReadingPanel, type Checking } from './reading';

const EMPTY: string[] = [];
export type SetDraft = (d: Draft | null | ((now: Draft | null) => Draft | null)) => void;
export interface Draft { id: string; /** The text it began with. */ from: string; text: string; speaker: string | null; revision: number; theirs: string | null; /** The speaker who was chosen for it here, as he was called then. Without one it follows what others say of the speaker. */ as?: Speaker | undefined }

/** Tells the page what this person changed, so that it does not count as somebody else's change. */
export type Own = (ids: readonly string[], by: readonly Segment[]) => void;
/** One line of the second column: the translation of a segment, or the box to correct it. */
export type Beside = (seg: Segment) => ReactNode;

type Spoken = { tokens: readonly Token[]; places: readonly Reading[]; mark: number };
/** A word with something to look at is a button: it opens the other reading. */
function Words({ tokens, places, on, mark }: Spoken & { on: number }) {
  const marked = markedTokens(tokens, useContext(Highlights));
  const t = useT();
  return tokens.map((k, i) => {
    const r = places.find((p) => i >= p.from && i < p.to);
    const name = 'w' + (k.d ? ' d' : r ? ' r' : '') + (i === on ? ' on' : '') + (i === mark || (r && mark >= r.from && mark < r.to) ? ' mark' : '');
    const label = marked?.[i] ? <mark><Signs text={k.text} /></mark> : <Signs text={k.text} />;
    return <span key={i}>{k.gap}{r && i === r.from ? <span data-i={i} className={name} role="button" tabIndex={0} title={r.disputed ? t('Word to check', 'Perkataan untuk disemak') : t('Another reading', 'Bacaan lain')}>{label}</span> : <span data-i={i} className={name}>{label}</span>}</span>;
  });
}
function LiveWords({ tokens, places, mark, player }: Spoken & { player: Player }) {
  const on = usePlayer(player, useCallback((s) => tokenAt(tokens, s.time), [tokens]));
  return <Words tokens={tokens} places={places} on={on} mark={mark} />;
}

const KNOWN: ReadonlySet<string> = new Set(['disagreement', 'no_timing', 'new_speaker_label', 'low_audio', 'second_request', 'text_layer_only', 'second_model_only', 'hidden_in_file', 'compare_with_original']);
interface RowProps {
  seg: Segment; item: Item; index: number; active: boolean; mark: number; place: Place | null; check: Checking; player: Player | null; hours: boolean; canEdit: boolean; beside: Beside | null; traced: boolean; certified: boolean;
  onEdit: (seg: Segment) => void; onTrace: (seg: Segment) => void; onAccept: (seg: Segment) => Promise<void>;
}
const Row = memo(function Row({ seg, item, index, active, mark, place, check, player, hours, canEdit, beside, traced, certified, onEdit, onTrace, onAccept }: RowProps) {
  const t = useT();
  const tokens = tokensOf(seg);
  const state = textState(seg.edited, certified);
  const places = readingsOf(seg), open = places.find((p) => mark >= p.from && mark < p.to);
  const doubts = tokens.filter((k) => k.d).length;
  const accept = useAction(() => onAccept(seg));
  const click = (e: MouseEvent) => {
    if (window.getSelection()?.toString()) return;
    const i = (e.target as Element).closest('[data-i]')?.getAttribute('data-i');
    const chosen = i ? places.find((p) => Number(i) >= p.from && Number(i) < p.to) : undefined;
    if (chosen) { check.choose(index, chosen); return; }
    if (!player) return;
    const at = i ? tokens[Number(i)]?.s ?? seg.start_ms : null;
    if (at !== null) player.playFrom(at);
  };
  const press = (e: KeyboardEvent) => {
    const chosen = e.key === 'Enter' || e.key === ' ' ? places.find((p) => String(p.from) === (e.target as Element).getAttribute('data-i')) : undefined;
    if (chosen) { e.preventDefault(); check.choose(index, chosen); }
  };
  const odd = seg.flags.filter((f) => !KNOWN.has(f));
  const who = whoSpoke(item, seg.speaker);
  return (
    <article className={'seg ' + state + (active ? ' active' : '') + (traced ? ' traced' : '') + (beside ? ' two' : '')} aria-current={active || undefined}>
      <div className="seg-margin">
        {who && <p className="seg-who"><span className={'who-dot s' + speakerSlot(item, seg.speaker)} aria-hidden="true" />{who}</p>}
        {player && seg.start_ms !== null
          ? <button type="button" className="seg-time tnum" onClick={() => player.playFrom(seg.start_ms!)} aria-label={t('Play from ', 'Main dari ') + clock(seg.start_ms, hours)}>{clock(seg.start_ms, hours)}</button>
          : <span className="seg-place tnum">{seg.start_ms !== null ? clock(seg.start_ms, hours) : placeName(seg.locator)}</span>}
      </div>
      <Rule state={state} />
      <div className="seg-body">
        <p className={'seg-text' + (player ? ' playable' : '')} lang={seg.language ?? undefined} onClick={click} onKeyDown={press}>
          {active && player ? <LiveWords tokens={tokens} places={places} mark={mark} player={player} /> : <Words tokens={tokens} places={places} on={-1} mark={mark} />}
          {tokens.length === 0 && (seg.text ? <Highlight text={seg.text} /> : <em className="muted">{t('The words were taken out.', 'Perkataan telah dikeluarkan.')}</em>)}
        </p>
        {open && place && <ReadingPanel key={open.from} seg={seg} r={open} place={place} canEdit={canEdit} check={check} />}
        <div className="seg-foot">
          {doubts > 0 && <span className="seg-doubt">{doubts === 1 ? t('1 word to check', '1 perkataan untuk disemak') : t(doubts + ' words to check', doubts + ' perkataan untuk disemak')}
            {canEdit && <Button small kind="quiet" icon="check" busy={accept.busy} onClick={() => void accept.run()}>{t('Text is right', 'Teks betul')}</Button>}</span>}
          {flagNotes(seg.flags).map((note) => <span key={note} className="seg-note">{note}</span>)}
          {odd.length > 0 && <span className="seg-note">{t('There is a remark on this passage that this version cannot explain: ', 'Ada catatan pada petikan ini yang tidak dapat diterangkan oleh versi ini: ') + odd.join(', ')}</span>}
          {seg.flags.includes('no_timing') && seg.start_ms !== null && active && <span className="seg-note">{t('Word times are not available for this language.', 'Masa bagi setiap perkataan tiada untuk bahasa ini.')}</span>}
          {accept.error ? <ErrorNote error={accept.error} /> : null}
        </div>
      </div>
      {beside && <div className="seg-beside">{beside(seg)}</div>}
      <div className="seg-tools">
        {canEdit && !beside && <Button small kind="quiet" icon="edit" aria-label={t('Edit this passage', 'Sunting petikan ini')} title={t('Edit', 'Sunting')} onClick={() => onEdit(seg)} />}
        <Button small kind="quiet" icon="trace" aria-label={t('Where did this come from?', 'Dari mana datangnya ini?')} title={t('Where did this come from?', 'Dari mana datangnya ini?')} aria-expanded={traced} onClick={() => onTrace(seg)} />
      </div>
    </article>
  );
});

function EditRow({ seg, next, item, draft, setDraft, player, hours, own, onDone }: { own: Own; seg: Segment; next: Segment | undefined; item: Item; draft: Draft; setDraft: SetDraft; player: Player | null; hours: boolean; onDone: () => void }) {
  const t = useT();
  const area = useRef<HTMLTextAreaElement>(null);
  const path = '/items/' + item.id + '/segments';
  useEffect(() => { const a = area.current; if (a) { a.focus({ preventScroll: true }); a.setSelectionRange(a.value.length, a.value.length); } }, []);
  const became = (ids: readonly string[], by: readonly Segment[]) => { own(ids, by); setCached<{ items: readonly Segment[] }>(path, (d) => ({ ...d, items: putBack(d.items, ids, by) })); invalidate('/items/' + item.id, '/segments/' + seg.id, '/renditions/'); };
  const guard = (f: () => Promise<unknown>) => async () => {
    try { await f(); } catch (e) {
      if (isOutdated(e)) invalidate(path, '/items/' + item.id);
      throw e;
    }
  };
  // The newest text arrives by itself, however often it changes; it is shown beside the draft, which is saved on top of it only when asked again.
  const mine = (d: Draft) => d.id === seg.id;
  const type = (c: Partial<Draft>) => setDraft((d) => (d && mine(d) ? { ...d, ...c } : d));
  const newer = seg.revision > draft.revision;
  useEffect(() => { if (newer) setDraft((d) => (d && d.id === seg.id && seg.revision > d.revision ? { ...d, revision: seg.revision, theirs: seg.text, speaker: d.as ? d.speaker : seg.speaker } : d)); }, [newer, seg, setDraft]);
  const text = written(draft.text, seg.text, draft.from);
  const changedSpeaker = draft.speaker !== seg.speaker;
  // The speaker chosen here was given another name or role since: is it still the right one?
  const chosen = changedSpeaker ? draft.as : undefined, called = chosen && item.speakers.find((s) => s.label === chosen.label), renamed = !!called && called.revision !== chosen.revision;
  const named = (s: Speaker) => speakerName({ speakers: [s] }, s.label) + (s.role ? ' (' + speakerRoleName(s.role).toLocaleLowerCase() + ')' : '');
  const save = useAction(guard(async () => {
    if (text === seg.text && !changedSpeaker) { onDone(); return; }
    const sent = draft;
    const saved = await patch<Segment>('/segments/' + seg.id, { ...(text !== seg.text ? { text } : {}), ...(changedSpeaker ? { speaker: draft.speaker, expected_speaker_revision: chosen?.revision } : {}), expected_revision: draft.revision });
    // Before the passage itself changes, so that its new wording is not taken for somebody else's.
    setDraft((d) => left(d, sent, ['text', 'speaker', 'as'], { from: saved.text, speaker: saved.speaker, as: undefined, revision: saved.revision, theirs: null }, mine));
    own([saved.id], [saved]);
    setCached<{ items: Segment[] }>(path, (d) => ({ ...d, items: d.items.map((s) => (s.id === saved.id ? saved : s)) }));
    invalidate('/items/' + item.id, '/segments/' + seg.id, ...(changedSpeaker ? ['/statements/'] : []));
    toast(t('Passage saved', 'Petikan disimpan'));
  }));
  const clean = text === seg.text && !changedSpeaker;
  const split = useAction(guard(async () => {
    const at = area.current?.selectionStart ?? 0;
    if (at <= 0 || at >= draft.text.length) { toast(t('Put the cursor where the second part should start.', 'Letakkan kursor di tempat bahagian kedua bermula.')); area.current?.focus(); return; }
    const { items } = await post<{ items: Segment[] }>('/segments/' + seg.id + '/split', { at_char: at, at_ms: splitTime(tokensOf(seg), at, seg.start_ms, seg.end_ms), expected_revision: draft.revision });
    became([seg.id], items); onDone();
  }));
  const merge = useAction(guard(async () => { const one = await post<Segment>('/segments/' + seg.id + '/merge-next', { expected_revision: draft.revision, next_id: next!.id, expected_next_revision: next!.revision }); became([seg.id, next!.id], [one]); onDone(); }));
  // The answer to a save was lost, but the passage now says what was sent: it is saved.
  const arrived = clean && !!save.error && !newer && draft.theirs !== null;
  useEffect(() => { if (arrived) { own([seg.id], [seg]); toast(t('Passage saved', 'Petikan disimpan')); onDone(); } }, [arrived, own, seg, onDone, t]);
  const busy = save.busy || split.busy || merge.busy;
  const [ask, setAsk] = useState(false);
  return (
    <article className="seg editing">
      <div className="seg-margin">
        {item.speakers.length > 0 && <label className="seg-speaker"><span className="sr">{t('Speaker', 'Penutur')}</span>
          <select value={draft.speaker ?? ''} disabled={split.busy || merge.busy} onChange={(e) => type({ speaker: e.target.value || null, as: item.speakers.find((s) => s.label === e.target.value) })}>
            {!seg.speaker && <option value="">{t('Not known', 'Tidak diketahui')}</option>}
            {item.speakers.map((s) => <option key={s.label} value={s.label}>{speakerName(item, s.label)}</option>)}
          </select></label>}
        {player && seg.start_ms !== null && <button type="button" className="seg-time tnum" onClick={() => player.playFrom(seg.start_ms!)} aria-label={t('Play from ', 'Main dari ') + clock(seg.start_ms, hours)}>{clock(seg.start_ms, hours)}</button>}
      </div>
      <Rule state="edited" />
      <div className="seg-body">
        {item.speakers.length > 0 && (!seg.speaker || changedSpeaker) && <NamingCosts item={item} seg={seg} />}
        {renamed && <div data-testid="speaker-moved"><Notice tone="warn" live title={t('The speaker you chose has another name or role now', 'Penutur yang anda pilih kini mempunyai nama atau peranan lain')} actions={<Button small onClick={() => { save.clear(); type({ as: called }); }}>{t('I have looked again', 'Saya telah menyemak semula')}</Button>}><del>{named(chosen)}</del> <ins>{named(called)}</ins></Notice></div>}
        {draft.theirs !== null && <div className="theirs"><p className="notice-title">{t('The passage as it is now:', 'Petikan seperti sekarang:')}</p>{item.speakers.length > 0 && <p data-testid="theirs-speaker">{t('Speaker: ', 'Penutur: ')}{speakerName(item, seg.speaker) ?? t('not known', 'tidak diketahui')}{changedSpeaker && t('. You chose: ', '. Anda memilih: ') + (speakerName(item, draft.speaker) ?? '')}</p>}<p>{draft.theirs}</p></div>}
        <textarea ref={area} className="seg-area" aria-label={t('Text of this passage', 'Teks petikan ini')} lang={seg.language ?? undefined} value={draft.text} rows={Math.max(2, Math.ceil(draft.text.length / 60))}
          readOnly={split.busy || merge.busy} onChange={(e) => type({ text: e.target.value })}
          onKeyDown={(e) => {
            if ((e.key === 'Enter' && (e.ctrlKey || e.metaKey)) || (e.key.toLowerCase() === 's' && (e.ctrlKey || e.metaKey))) { e.preventDefault(); if (text && !renamed) void save.run(); }
            else if (e.key === 'Escape') { e.preventDefault(); if (clean) onDone(); else setAsk(true); }
          }} />
        {ask && <DropDialog drop={onDone} onClose={() => setAsk(false)} />}
        <ErrorNote error={save.error ?? split.error ?? merge.error} />
        <div className="row">
          <Button small kind="primary" busy={save.busy} disabled={busy || !text || renamed} onClick={() => void save.run()}>{draft.theirs !== null ? t('Save mine over it', 'Simpan teks saya') : t('Save passage', 'Simpan petikan')}</Button>
          <Button small onClick={() => { if (clean) onDone(); else setAsk(true); }} disabled={busy}>{t('Cancel', 'Batal')}</Button>
          <span className="spacer" />
          <Button small kind="quiet" icon="split" busy={split.busy} disabled={busy || !clean} title={clean ? undefined : t('Save your changes first', 'Simpan perubahan dahulu')} onClick={() => void split.run()}>{t('Split at cursor', 'Pisah di kursor')}</Button>
          {next && <Button small kind="quiet" icon="merge" busy={merge.busy} disabled={busy || !clean} title={clean ? undefined : t('Save your changes first', 'Simpan perubahan dahulu')} onClick={() => void merge.run()}>{t('Join with next', 'Cantum dengan seterusnya')}</Button>}
        </div>
      </div>
      <div className="seg-tools" />
    </article>
  );
}

export interface TranscriptHandle { goTo: (index: number) => void; edit: (seg: Segment) => void }

export function Transcript({ item, segments, player, mark, check, beside, translated, traced, onTrace, handle, draft, setDraft, dirty, own }: {
  draft: Draft | null; setDraft: SetDraft; dirty: boolean; own: Own;
  translated: Rendition['segments'];
  item: Item; segments: readonly Segment[]; player: Player | null; mark: Place | null; check: Checking; beside: Beside | null; traced: string | null; onTrace: (s: Segment) => void; handle: React.RefObject<TranscriptHandle | null>;
}) {
  const t = useT();
  const list = useRef<HTMLDivElement>(null);
  const [top, setTop] = useState(0);
  const [follow, setFollow] = useState(true);
  const certified = item.status === 'certified';
  const canEdit = item.status === 'needs_review' && item.my_role !== 'viewer';
  const hours = (item.duration_ms ?? 0) >= 3_600_000;
  const marks = useMemo(() => marksFor(item.capture, segments, hours), [item.capture, segments, hours]);
  const unsaved = useRef(false);
  useEffect(() => { unsaved.current = dirty; }, [dirty]);

  useLayoutEffect(() => {
    const measure = () => { const el = list.current; if (el) setTop(Math.round(el.getBoundingClientRect().top + window.scrollY)); };
    measure();
    const o = new ResizeObserver(measure);
    o.observe(document.body);
    return () => o.disconnect();
  }, []);
  const v = useWindowVirtualizer({ count: segments.length, estimateSize: () => 92, overscan: 6, scrollMargin: top, getItemKey: (i) => segments[i]!.id });

  const noPlayer = useMemo(() => ({ subscribe: () => () => {}, get: () => ({ time: -1, playing: false }) }), []);
  const source = (player ?? noPlayer) as Player;
  const active = usePlayer(source, useCallback((s) => (s.time > 0 || s.playing ? segmentAt(segments, s.time) : -1), [segments]));
  const playing = usePlayer(source, (s) => s.playing);

  const show = useCallback((i: number) => {
    const el = list.current?.querySelector('[data-index="' + i + '"]');
    const calm = matchMedia('(prefers-reduced-motion: reduce)').matches;
    if (el) el.scrollIntoView({ block: 'center', behavior: calm ? 'auto' : 'smooth' }); else v.scrollToIndex(i, { align: 'center' });
  }, [v]);
  useEffect(() => {
    if (!playing || !follow || active < 0 || draft) return;
    const r = list.current?.querySelector('[data-index="' + active + '"]')?.getBoundingClientRect();
    if (!r || r.top < 260 || r.bottom > window.innerHeight - 170) show(active);
  }, [active, playing, follow, draft, show]);
  useEffect(() => {
    if (!playing) return;
    const away = () => setFollow(false);
    window.addEventListener('wheel', away, { passive: true });
    window.addEventListener('touchmove', away, { passive: true });
    return () => { window.removeEventListener('wheel', away); window.removeEventListener('touchmove', away); };
  }, [playing]);

  const edit = useCallback((seg: Segment) => {
    if (unsaved.current) { toast(t('Save or cancel the passage you are editing first.', 'Simpan atau batalkan petikan yang sedang disunting dahulu.')); return; }
    setDraft({ id: seg.id, from: seg.text, text: seg.text, speaker: seg.speaker, revision: seg.revision, theirs: null });
  }, [t, setDraft]);
  const done = useCallback(() => setDraft(null), [setDraft]);
  const accept = useCallback(async (seg: Segment) => {
    const path = '/items/' + item.id + '/segments';
    try {
      const saved = await patch<Segment>('/segments/' + seg.id, { accept_words: true, expected_revision: seg.revision });
      own([saved.id], [saved]);
      setCached<{ items: Segment[] }>(path, (d) => ({ ...d, items: d.items.map((s) => (s.id === saved.id ? saved : s)) }));
      invalidate('/items/' + item.id, '/segments/' + seg.id);
    } catch (e) { if (isOutdated(e)) invalidate(path); throw e; }
  }, [item.id, own]);
  useEffect(() => { handle.current = { goTo: show, edit: (s) => { if (canEdit) edit(s); } }; return () => { handle.current = null; }; }, [handle, show, edit, canEdit]);

  const find = useTranscriptFind(segments, beside ? translated : undefined, (i) => { setFollow(false); show(i); });
  return (
    <>
      {find.controls}
      <div className="transcript" ref={list} style={{ height: v.getTotalSize() }} data-testid="transcript">
        {v.getVirtualItems().map((r) => {
          const seg = segments[r.index]!, before = r.index === 0 ? marks.get(0) : undefined, after = marks.get(r.index + 1);
          return (
            <div key={r.key} data-index={r.index} ref={v.measureElement} className={find.selected === r.index ? 'slot found' : 'slot'} style={{ transform: 'translateY(' + (r.start - top) + 'px)' }}>
              {before && <DeviceMarks list={before} player={player} />}
              {draft?.id === seg.id && !beside
                ? <EditRow own={own} seg={seg} next={segments[r.index + 1]} item={item} draft={draft} setDraft={setDraft} player={player} hours={hours} onDone={done} />
                : <Highlights.Provider value={find.marks.get(r.index) ?? EMPTY}><Row seg={seg} item={item} index={r.index} active={player ? r.index === active : mark?.segment === r.index} mark={mark?.segment === r.index ? mark.token : -1} place={mark?.segment === r.index ? mark : null} check={check} player={player} hours={hours} canEdit={canEdit} certified={certified} beside={beside} traced={traced === seg.id} onEdit={edit} onTrace={onTrace} onAccept={accept} /></Highlights.Provider>}
              {after && <DeviceMarks list={after} player={player} />}
            </div>
          );
        })}
      </div>
      {playing && !follow && <div className="follow"><Button kind="primary" small onClick={() => { setFollow(true); if (active >= 0) show(active); }}>{t('Follow the voice', 'Ikut suara')}</Button></div>}
    </>
  );
}
