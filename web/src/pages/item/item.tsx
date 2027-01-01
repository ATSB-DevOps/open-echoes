import { Pictures, PictureCount } from './pictures';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { ApiError, BASE, get, post } from '../../lib/api';
import { atLeast } from '../../lib/access';
import { compareText, putBack, type Change, type TextSeen } from '../../lib/compare';
import { written } from '../../lib/editing';
import { dateTime, itemStatusName, jobStage, kindName, languageName, length, problemText, stageName } from '../../lib/format';
import { setAside, spotNow } from '../../lib/aside';
import { say, useT } from '../../lib/i18n';
import { Player } from '../../lib/player';
import { invalidate, setCached, useAction, useGet } from '../../lib/query';
import { mayLeave, useParam, useUnsaved } from '../../lib/router';
import { countFlagged, nextFlagged, segmentAt, type Place } from '../../lib/timing';
import type { Item, Segment, SegmentList, Speaker, Waveform, Workspace, Page } from '../../lib/types';
import { isAt, type Spot } from '../../lib/warnings';
import { Agree, Button, ClassBadge, Confirm, Empty, ItemState, Load, Loading, Notice, PageHead, Progress, Rule, Tabs, toast, useAgreed } from '../../ui/kit';
import { ChangedDialog, ChangedNotice } from '../../ui/changes';
import { StopJob } from '../../ui/export';
import { Kept } from '../../ui/kept';
import { NotSaved } from '../../ui/leave';
import { Details } from './details';
import { Evidence } from './evidence';
import { LineagePanel } from './lineage';
import { hasPlace, isTyped, moveOn, type LineDraft, type LineDrafts } from './lines';
import { canPlay, isMedia, readingsOf } from './model';
import { PlayerBar } from './playerbar';
import { useChecking, type Checking } from './reading';
import { Speakers } from './speakers';
import { Facts, StatementsTab, Summary } from './tabs';
import { Transcript, type Draft, type TranscriptHandle } from './transcript';
import { EarlierLines, TranslationBar, useTranslation } from './translation';
import { Noted, OpenWarnings, SettledWarnings } from './warnings';
import { Certifiers } from '../../ui/certifiers';

export default function ItemPage({ params }: { params: Record<string, string> }) {
  const q = useGet<Item>('/items/' + params.id);
  return <Load page q={q}>{(item) => <ItemView key={item.id} item={item} />}</Load>;
}

const KEYS = 'echoes.keys';
const NONE: readonly Segment[] = [];

/** The text this person has in front of them, with the version it belongs to. Their own changes are part of it. */
interface Seen extends TextSeen { version: number }
/**
 * Compares what the person has read with what is there now. Only somebody else's change of the words, the speakers or the
 * names counts; until it has been read, nothing can be certified.
 */
function useSeen(item: Item, live: SegmentList | undefined) {
  const [seen, setSeen] = useState<Seen | null>(null);
  const now = useMemo<Seen | null>(() => (live ? { version: live.transcript_version, segments: live.items, speakers: item.speakers } : null), [live, item.speakers]);
  const changes = useMemo(() => (seen && now && (seen.version !== now.version || seen.speakers !== now.speakers) ? compareText(seen, now) : []), [seen, now]);
  if (now && (!seen || (!changes.length && (seen.version !== now.version || seen.speakers !== now.speakers || seen.segments !== now.segments)))) setSeen(now);
  if (!now && seen && item.status === 'processing') setSeen(null);
  const own = useCallback((ids: readonly string[], by: readonly Segment[]) => setSeen((s) => s && { ...s, segments: putBack(s.segments, ids, by) }), []);
  const ownNames = useCallback((speakers: readonly Speaker[]) => setSeen((s) => s && { ...s, speakers }), []);
  const read = () => setSeen(now);
  return { seen, changes, own, ownNames, read };
}
/** Who made these changes. A passage that is gone names nobody, so then it is whoever changed the item last. */
function authorsOf(item: Item, seen: Seen | null, now: readonly Segment[], changes: readonly Change[]): string[] {
  const was = new Map((seen?.segments ?? []).map((s) => [s.id, s.revision]));
  const names = changes.flatMap((c) => { const s = c.segment === undefined ? undefined : now[c.segment]; return s?.last_edit && s.revision > (was.get(s.id) ?? 0) ? [s.last_edit.by.name] : []; });
  return names.length || !changes.length ? [...new Set(names)] : item.last_edited_by ? [item.last_edited_by.name] : [];
}

function ItemView({ item }: { item: Item }) {
  const t = useT();
  const media = isMedia(item), plays = canPlay(item);
  const readable = item.status === 'needs_review' || item.status === 'certified';
  const [tab, setTabNow] = useParam('tab', 'transcript');
  /** From anywhere on this page. A form that stands in the present tab goes away with it, and asks first. */
  const setTab = useCallback((id: string) => { if (id === tab || mayLeave(true)) setTabNow(id); }, [tab, setTabNow]);
  const [at] = useParam('at');
  const [player] = useState(() => new Player(item.duration_ms ?? 0));
  const segs = useGet<SegmentList>(readable ? '/items/' + item.id + '/segments' : null);
  const wave = useGet<Waveform>(readable && plays ? '/items/' + item.id + '/waveform' : null);
  const spaces = useGet<Page<Workspace>>('/workspaces');
  const segments = segs.data?.items ?? NONE;
  const [mark, setMark] = useState<Place | null>(null);
  const [traced, setTraced] = useState<string | null>(null);
  const handle = useRef<TranscriptHandle | null>(null);
  const [keys, setKeysState] = useState(() => { try { return localStorage.getItem(KEYS) !== 'off'; } catch { return true; } });
  const setKeys = (on: boolean) => { setKeysState(on); try { localStorage.setItem(KEYS, on ? 'on' : 'off'); } catch { /* lasts for this visit */ } };
  const flagged = useMemo(() => countFlagged(segments), [segments]);
  const byId = useMemo(() => new Map(segments.map((s) => [s.id, s])), [segments]);
  const reading = tab === 'transcript' || tab === 'translation';
  const { seen, changes, own, ownNames, read } = useSeen(item, segs.data);
  const by = useMemo(() => authorsOf(item, seen, segments, changes), [item, seen, segments, changes]);
  const [see, setSee] = useState<'asked' | 'refused' | null>(null);
  // What is being typed belongs to the page: a passage leaves the screen when it is scrolled away or another tab is opened.
  const [draft, setDraft] = useState<Draft | null>(null);
  const [lines, setLines] = useState<LineDrafts>({});
  const setLine = useCallback((key: string, c: LineDraft | null | ((now: LineDraft | null) => LineDraft | null)) => setLines((l) => { const n = { ...l }, d = typeof c === 'function' ? c(l[key] ?? null) : c; if (d) n[key] = d; else delete n[key]; return n; }), []);
  const from = draft ? byId.get(draft.id) : undefined;
  const dirty = !!draft && (from ? written(draft.text, from.text, draft.from) !== from.text || draft.speaker !== from.speaker : draft.text.trim() !== draft.from.trim());
  const typed = Object.entries(lines).filter(([, d]) => isTyped(d));
  useUnsaved(dirty || typed.length > 0);
  const translation = useTranslation(item, tab === 'translation', segments, lines, setLine);
  // The text or the translation may be replaced under what is being typed: made again, joined, sent back, destroyed. Until the new text is loaded nobody knows.
  const known = !readable || !!segs.data, placed = typed.filter(([key, d]) => !known || (readable && hasPlace(item, key, d, byId)));
  const lost = !known ? [] : [
    ...(dirty && draft && !(readable && from) ? [{ key: 'draft', label: t('Your change of a passage', 'Perubahan anda pada satu petikan'), text: draft.text, drop: () => setDraft(null) }] : []),
    ...typed.filter((x) => !placed.includes(x)).map(([key, d]) => ({ key, label: t('Your translation of a passage, ', 'Terjemahan anda bagi satu petikan, ') + languageName(d.lang), text: d.text, drop: () => setLine(key, null) })),
  ];
  const unsaved = placed.length > 0 || (dirty && !lost.some((x) => x.key === 'draft'));
  useEffect(() => {
    const next = readable && segs.data ? moveOn(item, lines, byId) : null;
    if (!next) return;
    if (Object.keys(next).some((k) => !lines[k])) toast(say('Your correction is still open, beside the new translation', 'Pembetulan anda masih terbuka, di sebelah terjemahan baharu'));
    setLines(next);
  }, [item, lines, readable, segs.data, byId]);
  // For good: the passage does not come back. Its words must not keep the person from changing another one.
  const [spot] = useState(spotNow), homeless = dirty && !!draft && readable && !!segs.data && !from;
  useEffect(() => {
    if (!homeless || !draft) return;
    setAside(spot, say('Your change of a passage', 'Perubahan anda pada satu petikan'), [{ label: say('it is no longer there', 'petikan itu sudah tiada'), text: draft.text }]);
    setDraft(null);
  }, [homeless, draft, spot]);
  const apart = placed.find(([, d]) => tab !== 'translation' || d.lang !== translation.language || translation.past);
  const backTo = () => {
    if (dirty && from && tab !== 'transcript') { setTab('transcript'); goTo(segments.indexOf(from)); return; }
    if (!apart) return;
    setTab('translation'); translation.setLanguage(apart[1].lang); goTo(segments.findIndex((s) => s.id === apart[0].split(' ')[1]));
  };

  const goTo = useCallback((i: number) => {
    // The list may only just be appearing, when the page was on another tab.
    requestAnimationFrame(() => requestAnimationFrame(() => handle.current?.goTo(i)));
  }, []);
  const hearRef = useRef<Checking['hear']>(null);
  const toFlag = useCallback((list: readonly Segment[], from: Place | null) => {
    const p = nextFlagged(list, from);
    if (!p) return false;
    setMark(p);
    const seg = list[p.segment]!, r = readingsOf(seg).find((x) => x.from === p.token);
    if (r) hearRef.current?.(seg, r);
    goTo(p.segment);
    return true;
  }, [goTo]);
  const gone = !!translation.gone;
  const nextFlag = useCallback(() => { if (toFlag(segments, mark) && (!reading || gone)) setTab('transcript'); }, [toFlag, segments, mark, reading, gone, setTab]);
  /** After one place is settled the next one opens by itself; after the last, the focus goes to what comes next. */
  const settled = useCallback((list: readonly Segment[], from: Place) => {
    if (toFlag(list, from)) return;
    setMark(null); player.pause();
    toast(t('Every marked word is settled', 'Semua perkataan bertanda telah diputuskan'));
    document.getElementById('next-step')?.focus({ preventScroll: true });
  }, [toFlag, player, t]);
  const check = useChecking(item, segments, plays ? player : null, own, keys, setMark, settled);
  useEffect(() => { hearRef.current = check.hear; }, [check]);
  /** From a summary, fact, statement or search result to the passage behind it. */
  const openSource = useCallback((ids: readonly string[]) => {
    const i = segments.findIndex((s) => ids.includes(s.id));
    if (i < 0) return;
    setTab('transcript');
    const seg = segments[i]!;
    if (plays && seg.start_ms !== null) player.playFrom(seg.start_ms);
    setMark({ segment: i, token: -1 });
    goTo(i);
  }, [segments, plays, player, setTab, goTo]);

  /** From a warning to the time or the page it is about; null when the text has no such place. */
  const openSpot = useCallback((s: Spot) => {
    if ('ms' in s && !media) return null;
    // A line of the translation is looked at beside its original, where the person is.
    if ('line' in s) return segments[s.line - 1] ? () => { const at = segments[s.line - 1]!.start_ms; /* In a recording the passage where the player stands is the marked one. */ if (plays && at !== null) player.seek(Math.max(1, at)); setMark({ segment: s.line - 1, token: -1 }); goTo(s.line - 1); } : null;
    // Without a copy for playing, the passage just before the time is as near as one can get.
    const i = !('ms' in s) ? segments.findIndex((x) => isAt(s, x.locator)) : plays ? segmentAt(segments, s.ms) : Math.max(0, segments.findLastIndex((x) => x.start_ms !== null && x.start_ms <= s.ms));
    if (i < 0 && !('ms' in s)) return null;
    return () => {
      setTab('transcript');
      if ('ms' in s && plays) player.playFrom(Math.max(0, s.ms - 2000));
      if (i >= 0) { setMark({ segment: i, token: -1 }); goTo(i); }
    };
  }, [segments, media, plays, player, setTab, goTo]);

  const arrived = useRef(false);
  useEffect(() => {
    if (arrived.current || !at || !segments.length) return;
    arrived.current = true;
    const i = segments.findIndex((s) => s.id === at);
    if (i < 0) return;
    // Not quite 0, which is where nobody has gone anywhere yet and no passage is lit.
    if (plays && segments[i]!.start_ms !== null) player.seek(Math.max(1, segments[i]!.start_ms));
    goTo(i);
  }, [at, segments, plays, player, goTo]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.defaultPrevented || e.ctrlKey || e.metaKey || document.querySelector('dialog[open]')) return;
      const el = e.target as HTMLElement;
      const typing = /^(INPUT|TEXTAREA|SELECT)$/.test(el.tagName) || el.isContentEditable;
      if (e.altKey ? false : typing || !keys) return;
      if (e.code === 'Space' && !e.altKey && /^(BUTTON|A|SUMMARY)$/.test(el.tagName)) return;
      const run = { Space: player.toggle, KeyK: player.toggle, KeyJ: () => player.back(), BracketLeft: () => player.stepRate(-1), BracketRight: () => player.stepRate(1), KeyN: nextFlag,
        ...(check.decide.current ? { KeyY: () => check.decide.current?.('keep'), KeyU: () => check.decide.current?.('use'), KeyR: () => check.decide.current?.('hear') } : {}),
        KeyE: () => { const s = segments[mark && !player.get().playing ? mark.segment : Math.max(0, segmentAt(segments, player.get().time))]; if (s) handle.current?.edit(s); } }[e.code];
      if (!run || (e.altKey && (e.code === 'Space' || e.code === 'KeyE'))) return;
      if (!plays && !['KeyN', 'KeyE', 'KeyY', 'KeyU'].includes(e.code)) return;
      e.preventDefault();
      // A key that is held down must not settle one word after another.
      if (e.repeat && /^Key[YUN]$/.test(e.code)) return;
      run();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [keys, player, nextFlag, segments, mark, plays, check]);

  const space = spaces.data?.items.find((s) => s.id === item.workspace_id);
  const tracedSeg = traced ? byId.get(traced) : undefined;
  const count = (k: string) => item.renditions.filter((r) => r.kind === k).length;
  const tabs = [
    { id: 'transcript', label: media ? t('Transcript', 'Transkrip') : t('Text', 'Teks') },
    ...(!media ? [{ id: 'pictures', label: t('Pictures', 'Gambar') }] : []),
    { id: 'translation', label: t('Translation', 'Terjemahan'), count: count('translation') + count('translated_file') },
    { id: 'summary', label: t('Summary', 'Ringkasan') }, { id: 'facts', label: t('Facts', 'Fakta') }, { id: 'statements', label: t('Statements', 'Pernyataan'), count: item.statements.length },
    { id: 'evidence', label: t('Evidence', 'Bukti') }, { id: 'details', label: t('Details', 'Butiran') },
  ];
  const facts = [kindName(item.kind), item.duration_ms ? length(item.duration_ms) : '', item.languages_detected.map(languageName).join(', '), t('added ', 'ditambah ') + dateTime(item.created_at) + t(' by ', ' oleh ') + item.created_by.name].filter(Boolean).join(', ');

  return (
    <div className="page item">
      <PageHead title={item.title} tab={t('Item', 'Item')} back={{ href: '/workspaces/' + item.workspace_id, label: space?.name ?? t('Case or project', 'Kes atau projek') }}>
        <div className="item-facts"><ClassBadge c={item.classification} /><ItemState status={item.status} />{item.legal_hold && <span className="tag warn">{t('Legal hold', 'Pegangan undang-undang')}</span>}{item.restricted && <span className="tag">{t('Named people only', 'Orang yang dinamakan sahaja')}</span>}</div>
        <p className="muted">{facts}</p>
      </PageHead>
      {readable && <OpenWarnings item={item} list={item.warnings} open={openSpot} />}
      {readable && <Noted item={item} list={item.warnings} />}
      {changes.length > 0 && <ChangedNotice by={by} onOpen={() => setSee('asked')} />}
      {see && changes.length > 0 && <ChangedDialog title={t('The text changed', 'Teks telah berubah')} lead={(see === 'refused' ? t('It was not certified. ', 'Ia tidak disahkan. ') : '') + (by.length ? t('Changed by ' + by.join(', ') + '. ', 'Diubah oleh ' + by.join(', ') + '. ') : '') + t('This is what is different from what you had in front of you.', 'Inilah perbezaannya daripada apa yang ada di hadapan anda.')} list={changes} go={(i) => { setTab('transcript'); setMark({ segment: i, token: -1 }); goTo(i); }} onRead={read} onClose={() => setSee(null)} />}
      <Kept title={t('What you were changing is no longer there', 'Yang anda ubah sudah tiada')} list={lost}>{t('Its text was replaced, or cannot be changed now. What you typed is not saved. It is kept here until you drop it or leave this page.', 'Teksnya telah digantikan, atau tidak boleh diubah sekarang. Apa yang anda taip belum disimpan. Ia disimpan di sini sehingga anda membuangnya atau meninggalkan halaman ini.')}</Kept>
      {readable && ((dirty && from && tab !== 'transcript') || apart) && <Notice tone="warn" actions={<Button small onClick={backTo}>{t('Go back to it', 'Kembali kepadanya')}</Button>}>{t('Something you typed is not saved yet.', 'Ada yang anda taip belum disimpan.')}</Notice>}
      <NextStep item={item} flagged={flagged} onNextFlag={nextFlag} setTab={setTab} text={segs.data} seen={changes.length ? null : seen} onRefused={() => setSee('refused')} unsaved={unsaved} />
      {!readable ? (item.status === 'disposed' || item.status === 'failed' ? <Details item={item} unsaved={unsaved} /> : null) : (
        <>
          <Tabs label={t('Parts of this item', 'Bahagian item ini')} tabs={tabs} value={tab} onChange={setTabNow} />
          {media && !plays && <div data-testid="no-playback"><Notice title={t('This recording cannot be played here', 'Rakaman ini tidak dapat dimainkan di sini')}>{t('No copy for playing could be made. The text and its times were made from the original, which can be downloaded under Evidence.', 'Salinan untuk dimainkan tidak dapat dibuat. Teks dan masanya dibuat daripada fail asal, yang boleh dimuat turun di bawah Bukti.')}</Notice></div>}
          {plays && <PlayerBar item={item} src={BASE + '/items/' + item.id + '/media'} player={player} wave={wave.data} segments={segments} flagged={flagged} onNextFlag={nextFlag} shortcuts={keys} setShortcuts={setKeys} />}
          <div id="tabpanel" role="tabpanel" aria-labelledby={'tab-' + tab} className={'item-panel' + (tracedSeg && reading ? ' with-trace' : '')}>
            {reading && (
              <div className="item-reading">
                {tab === 'transcript' && item.speakers.length > 0 && <Speakers item={item} own={ownNames} />}
                {tab === 'translation' && <TranslationBar item={item} tr={translation} open={openSpot} typed={placed.some(([, d]) => d.lang === translation.language)} />}
                {!media && <p className="muted small-text" data-testid="looks">{t('Echoes reads the words. Ticks, circles, strikes and colours can carry meaning: compare with the original', 'Echoes membaca perkataan. Tanda, bulatan, garis potong dan warna boleh membawa makna: bandingkan dengan yang asal') + (item.status === 'certified' ? '.' : t(' before you certify.', ' sebelum anda mengesahkannya.'))}</p>}
                {tab === 'transcript' && <Legend certified={item.status === 'certified'} other={segments.some((s) => s.words.some((w) => !w.d && typeof w.alt === 'string'))} />}
                {tab === 'translation' && translation.gone ? <EarlierLines r={translation.gone} /> : segs.data ? (segments.length ? <Transcript item={item} segments={segments} player={plays ? player : null} mark={mark} check={check} beside={translation.beside} translated={translation.data?.segments} draft={draft} setDraft={setDraft} dirty={dirty} own={own} traced={traced} onTrace={(s) => setTraced((x) => (x === s.id ? null : s.id))} handle={handle} />
                  : <Empty title={t('No words were found', 'Tiada perkataan ditemui')}>{media ? t('Nobody seems to speak in this recording, or the sound is too faint.', 'Tiada orang bercakap dalam rakaman ini, atau bunyinya terlalu perlahan.') : t('Check the original file and open Pictures.', 'Semak fail asal dan buka Gambar.')}</Empty>) : <Load q={segs}>{() => null}</Load>}
              </div>
            )}
            {reading && tracedSeg && <LineagePanel item={item} seg={tracedSeg} onClose={() => setTraced(null)} />}
            {tab === 'pictures' && !media && <Pictures item={item} segments={segments} open={openSource} />}
            {tab === 'summary' && <Summary item={item} byId={byId} openSource={openSource} lines={segs} />}
            {tab === 'facts' && <Facts item={item} byId={byId} openSource={openSource} lines={segs} />}
            {tab === 'statements' && <StatementsTab item={item} />}
            {tab === 'evidence' && <Evidence item={item} />}
            {tab === 'details' && <Details item={item} unsaved={unsaved} />}
          </div>
        </>
      )}
    </div>
  );
}

function Legend({ certified, other }: { certified: boolean; other: boolean }) {
  const t = useT();
  if (certified) return <p className="legend"><span><Rule state="certified" />{t('Certified text', 'Teks yang disahkan')}</span></p>;
  return (
    <p className="legend">
      <span><Rule state="machine" />{t('Written by the machine', 'Ditulis oleh mesin')}</span><span><Rule state="edited" />{t('Checked or changed by a person', 'Disemak atau diubah oleh manusia')}</span>
      <span><span className="w d">{t('Word to check', 'Perkataan untuk disemak')}</span></span>{other && <span><span className="w r">{t('Another reading was found', 'Ada bacaan lain')}</span></span>}
    </p>
  );
}

/** One bar, one next thing to do. */
function NextStep({ item, flagged, onNextFlag, setTab, text, seen, onRefused, unsaved }: { unsaved: boolean; item: Item; flagged: number; onNextFlag: () => void; setTab: (t: string) => void; text: SegmentList | undefined; seen: Seen | null; onRefused: () => void }) {
  const t = useT();
  /** The text as it stood when Certify was pressed. Only that is certified, never something newer. */
  const [asking, setAsking] = useState<Seen | null>(null);
  const again = useAction(async () => { await post('/items/' + item.id + '/reprocess', { options: item.options }); invalidate('/items/' + item.id); });
  const admin = atLeast(item.my_role, 'admin'), operator = atLeast(item.my_role, 'operator');
  const mine = item.worked_on_by_me;
  const open = item.open_warnings;
  const waits = item.jobs.find((j) => (j.status === 'queued' || j.status === 'running') && j.waits_until && j.kind.startsWith('ingest'));
  const mayCertify = admin && (!mine || item.allow_self_certify) && open === 0;
  switch (item.status) {
    case 'uploaded': case 'processing':
      return <div className="next"><div className="next-text"><Progress value={item.progress} label={waits ? jobStage(waits) : item.status === 'uploaded' ? stageName('queued') : stageName(item.stage)} /><p>{t('You can leave this page. It will be on My work when it is ready.', 'Anda boleh meninggalkan halaman ini. Ia akan ada di Kerja saya apabila siap.')}</p></div><StopJob item={item} is={(k) => k.startsWith('ingest')} /></div>;
    case 'failed':
      return <Notice tone="danger" title={item.error?.code === 'cancelled' ? t('Stopped', 'Dihentikan') : itemStatusName('failed')} actions={operator && <Button small busy={again.busy} onClick={() => void again.run()}>{t('Try again', 'Cuba lagi')}</Button>}>{problemText(item.error)} {t('The original file is safe.', 'Fail asal selamat.')}</Notice>;
    case 'disposed': return <Notice title={itemStatusName('disposed')}>{t('The content was destroyed. Only the record that it existed remains.', 'Kandungan telah dimusnahkan. Hanya rekod kewujudannya yang tinggal.')}</Notice>;
    case 'certified':
      return <div className="next done"><div className="next-text"><p><strong>{t('Certified by ', 'Disahkan oleh ')}{item.certified_by?.name}</strong>{item.certified_at ? ', ' + dateTime(item.certified_at) : ''}</p></div>
        <div className="actions">{operator && !item.statements.length && <Button onClick={() => setTab('statements')}>{t('Prepare a statement', 'Sediakan pernyataan')}</Button>}<Button kind="primary" icon="download" onClick={() => setTab('evidence')}>{t('Get the evidence pack', 'Dapatkan pakej bukti')}</Button></div></div>;
    case 'needs_review':
      if (!text) return <Loading />;
      return (
        <div className="next" id="next-step" tabIndex={-1}>
          <div className="next-text"><p>
            {flagged > 0 ? <><strong>{flagged === 1 ? t('1 word to check.', '1 perkataan untuk disemak.') : t(flagged + ' words to check.', flagged + ' perkataan untuk disemak.')}</strong> {isMedia(item) ? t('Listen to ' + (flagged === 1 ? 'it' : 'each') + ', then keep the text or use the other reading.', 'Dengar' + (flagged === 1 ? '' : ' setiap satu') + ', kemudian kekalkan teks atau guna bacaan lain.') : t('Compare ' + (flagged === 1 ? 'it' : 'each') + ' with the original, then keep the text or use the other reading.', 'Bandingkan' + (flagged === 1 ? '' : ' setiap satu') + ' dengan fail asal, kemudian kekalkan teks atau guna bacaan lain.')}</>
              : open > 0 ? <><strong>{t('Read the ' + (open === 1 ? 'warning' : 'warnings') + ' above first.', 'Baca amaran di atas dahulu.')}</strong> {t('This can be certified once ' + (open === 1 ? 'it is' : 'they are') + ' acknowledged.', 'Ini boleh disahkan selepas amaran itu diambil maklum.')}</>
              : mayCertify ? <><strong>{t('Ready to certify.', 'Sedia untuk disahkan.')}</strong> {t('Read it through once more. After that only an admin can reopen it, with a reason that is recorded.', 'Baca sekali lagi. Selepas itu hanya pentadbir boleh membukanya semula, dengan sebab yang direkodkan.')}</>
                : mine && admin ? <><strong>{t('Someone else must certify this.', 'Orang lain perlu mengesahkannya.')}</strong> {t('You worked on this text, so another admin of this case checks and certifies it.', 'Anda telah mengerjakan teks ini, jadi pentadbir lain bagi kes ini menyemak dan mengesahkannya.')}</>
                  : <><strong>{t('Waiting to be certified.', 'Menunggu pengesahan.')}</strong> {t('An admin of this case checks and certifies it.', 'Pentadbir kes ini menyemak dan mengesahkannya.')}</>}
          </p>
            {open === 0 && !mayCertify && operator && <p className="muted small-text">{flagged > 0 && (mine && admin ? t('You worked on this text, so someone else must certify it afterwards. ', 'Anda telah mengerjakan teks ini, jadi orang lain perlu mengesahkannya selepas itu. ') : t('Afterwards an admin of this case certifies it. ', 'Selepas itu pentadbir kes ini mengesahkannya. '))}<Certifiers item={item} people={item.certifiers} worked={item.last_edited_by?.id} /></p>}
          </div>
          <div className="actions">
            {flagged > 0 && operator && <Button kind="primary" icon="next" onClick={onNextFlag}>{t('Go to the next word', 'Pergi ke perkataan seterusnya')}</Button>}
            {mayCertify && seen && <Button kind={flagged ? 'plain' : 'primary'} icon="check" onClick={() => setAsking(seen)}>{t('Certify', 'Sahkan')}</Button>}
            {!mayCertify && open === 0 && !flagged && operator && item.statements.length === 0 && <Button onClick={() => setTab('statements')}>{t('Prepare a statement', 'Sediakan pernyataan')}</Button>}
          </div>
          {asking && <CertifyDialog item={item} unsaved={unsaved} seen={asking} marks={text.open_marks} mine={mine} onWords={() => { setAsking(null); onNextFlag(); }} onClose={() => setAsking(null)} onRefused={onRefused} onQuiet={setAsking} />}
        </div>
      );
  }
}
function CertifyDialog({ item, unsaved, seen, marks, mine, onWords, onClose, onRefused, onQuiet }: { /** The words are the same, but something else about the text is not. */ onQuiet: (now: Seen) => void; item: Item; unsaved: boolean; seen: Seen; marks: number; mine: boolean; onWords: () => void; onClose: () => void; onRefused: () => void }) {
  const t = useT();
  // The notes with which warnings were answered belong to what is certified. One that came after this was opened is shown here.
  const answered = item.warnings.filter((w) => w.acknowledged_at), read = answered.map((w) => w.id), [before] = useState(() => new Set(read)), later = answered.filter((w) => !before.has(w.id));
  const to = JSON.stringify([seen.version, marks, unsaved, mine, read]), sure = useAgreed(to);
  const certify = async (note: string) => {
    const path = '/items/' + item.id;
    try { await post(path + '/certify', { expected_transcript_version: seen.version, warnings_read: read, ...(note ? { note } : {}), ...(marks ? { accept_open_marks: marks } : {}) }); } catch (e) {
      if (e instanceof ApiError && (e.code === 'seen_changed' || e.code === 'warnings_open')) invalidate(path);
      // The number of marked words is not what was agreed to: ask again with the right one.
      if (e instanceof ApiError && e.code === 'open_marks') { sure.takeBack(); invalidate(path); }
      if (!(e instanceof ApiError && e.code === 'transcript_changed')) throw e;
      const [now, newer] = await Promise.all([get<SegmentList>(path + '/segments'), get<Item>(path)]);
      setCached<SegmentList>(path + '/segments', () => now); setCached<Item>(path, () => newer);
      if (compareText(seen, { segments: now.items, speakers: newer.speakers }).length) { onRefused(); return; }
      // Never sent again by itself: a settled word is something to look at too.
      onQuiet({ version: now.transcript_version, segments: now.items, speakers: newer.speakers });
      throw new ApiError(409, 'certify_again', '');
    }
    invalidate('/items');
    toast(t('Certified', 'Disahkan'));
  };
  return (
    <Confirm title={t('Certify this text', 'Sahkan teks ini')} action={t('Certify', 'Sahkan')} ready={!marks || sure.yes} {...(marks ? {} : { to })} onClose={onClose} onDone={certify}
      reason={marks ? { label: t('Why can it be certified as it is?', 'Mengapa ia boleh disahkan seadanya?'), hint: t('Kept with the certificate and in the evidence pack.', 'Disimpan bersama pengesahan dan dalam pakej bukti.'), min: 1 } : { label: t('Note (optional)', 'Nota (pilihan)'), hint: t('Kept with the certificate and in the evidence pack.', 'Disimpan bersama pengesahan dan dalam pakej bukti.'), min: 0 }}>
      <NotSaved on={unsaved}>{t('So it is not in the text that you certify, and it can be saved only after somebody has reopened the item. Close this and save it first.', 'Jadi ia tiada dalam teks yang anda sahkan, dan hanya boleh disimpan selepas seseorang membuka semula item ini. Tutup ini dan simpan dahulu.')}</NotSaved>
      {mine && <Notice tone="warn">{t('You worked on this text yourself. This department allows that, and the audit log will say so.', 'Anda sendiri mengerjakan teks ini. Jabatan ini membenarkannya, dan log audit akan mencatatkannya.')}</Notice>}
      <SettledWarnings list={later} />
      <p>{t('You confirm that you compared the text with the original and that it is accurate. Your name and the time are recorded.', 'Anda mengesahkan bahawa teks telah dibandingkan dengan yang asal dan ia tepat. Nama anda dan masanya direkodkan.')}</p>
      {!isMedia(item) && <PictureCount item={item} />}
      {!isMedia(item) && <p data-testid="looks-certify">{t('This includes ticks, circles, strikes and colours. They can carry meaning that is not in the words.', 'Ini termasuk tanda, bulatan, garis potong dan warna. Semuanya boleh membawa makna yang tiada dalam perkataan.')}</p>}
      {marks > 0 && <><Notice tone="warn" title={marks === 1 ? t('1 word is still marked', '1 perkataan masih bertanda') : t(marks + ' words are still marked', marks + ' perkataan masih bertanda')} actions={<Button small onClick={onWords}>{marks === 1 ? t('Go to the word', 'Pergi ke perkataan') : t('Go to the words', 'Pergi ke perkataan')}</Button>}>{t('There ' + (marks === 1 ? 'is another reading of it' : 'are other readings of them') + ' and nobody has settled which is right. Exports will say so on the first page.', 'Ada bacaan lain dan belum ada sesiapa yang memutuskan yang mana betul. Eksport akan menyatakannya pada halaman pertama.')}</Notice>
        <Agree name="certify" label={marks === 1 ? t('Certify it with this word still marked', 'Sahkan walaupun perkataan ini masih bertanda') : t('Certify it with these words still marked', 'Sahkan walaupun perkataan ini masih bertanda')} agreed={sure} /></>}
    </Confirm>
  );
}
