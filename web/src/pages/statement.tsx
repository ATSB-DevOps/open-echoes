import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { atLeast, doubtful, signersOf } from '../lib/access';
import { ApiError, BASE, get, isHandedOver, isPassing, isSignedOut, post, put } from '../lib/api';
import { setAside, spotNow, type Words } from '../lib/aside';
import { compareStatement, quietChange, sameWriting, type Quiet } from '../lib/compare';
import { blockText, editBlock, missing, moveBlock, unsettled } from '../lib/editing';
import { dateTime, fieldLabel, languageName, LANGUAGE_CODES, problemText, sentBackText, stageName, statementStatusName } from '../lib/format';
import { awaitedSigner, awaitSigner, forgetSigner } from '../lib/awaited';
import { newId } from '../lib/id';
import { say, useT } from '../lib/i18n';
import { Player, usePlayer } from '../lib/player';
import { invalidate, setCached, useAction, useGet } from '../lib/query';
import { Link, navigate, useUnsaved } from '../lib/router';
import { onLeave, useSession } from '../lib/session';
import type { Block, Item, Page, ReadbackMethod, Segment, SendBackCode, SignerRole, Signing, Statement, StatementStatus, StatementVersion } from '../lib/types';
import { Certifiers } from '../ui/certifiers';
import { ChangedDialog, ChangedNotice, ChangeList, Diff } from '../ui/changes';
import { NotSigned, SendBack, SentBackVersions, Signatures, useReadingText } from '../ui/sendback';
import { CheckersHint, ExportJob, useExport } from '../ui/export';
import { Icon } from '../ui/icons';
import { Kept } from '../ui/kept';
import { Agree, Button, Check, Choice, ClassBadge, Confirm, Dialog, ErrorNote, Field, Form, Hash, LinkButton, Load, Notice, PageHead, Progress, Rule, Section, SelectField, Table, TextField, toast, useAgreed } from '../ui/kit';
import { beforeLeaving } from '../ui/leave';
import { Moved } from '../ui/moved';
import { Signs } from '../ui/signs';
import { Source } from '../ui/source';
import { SettleDialog, SpeakerMark, useParts } from '../ui/speaker';
import { AtLock, Before, hasNews, LockDialog, MarkTrail } from '../ui/trace';
import { canPlay, whoSpoke } from './item/model';

export default function StatementPage({ params }: { params: Record<string, string> }) {
  const q = useGet<Statement>('/statements/' + params.id);
  return <Load page q={q}>{(s) => <WithItem key={s.id} s={s} />}</Load>;
}
function WithItem({ s }: { s: Statement }) {
  const item = useGet<Item>('/items/' + s.item_id), segs = useGet<{ items: Segment[] }>('/items/' + s.item_id + '/segments');
  return <Load page q={item}>{(i) => <Load page q={segs}>{(d) => <View s={s} item={i} segments={d.items} />}</Load>}</Load>;
}

const STEPS: StatementStatus[] = ['draft', 'in_review', 'read_back', 'signed', 'locked'];
function Steps({ status, reading, all }: { status: StatementStatus; reading: boolean; /** Everybody has signed. */ all: boolean }) {
  const t = useT();
  const at = STEPS.indexOf(status);
  const names = [t('Write', 'Tulis'), t('Review', 'Semak'), t('Read back', 'Bacakan semula'), t('Sign', 'Tandatangan'), t('Lock', 'Kunci')];
  // The status names what is done; the list shows what is being done now.
  const now = reading && at === 1 ? 2 : [0, 1, 3, all ? 4 : 3, 5][at]!;
  return <ol className="flow" aria-label={t('Progress of this statement', 'Kemajuan pernyataan ini')}>{names.map((n, i) => <li key={n} className={i < now ? 'done' : i === now ? 'now' : ''} aria-current={i === now ? 'step' : undefined}><span className="step-mark">{i < now ? <Icon name="check" size={15} /> : i + 1}</span>{n}</li>)}</ol>;
}

/** "Signed" only when everybody has. */
function stateText(s: Statement): string {
  const need = signersOf(s), have = need.filter((r) => s.signatures.some((x) => x.signer_role === r)).length;
  return s.status === 'signed' && have < need.length ? say('Signed by ' + have + ' of ' + need.length, 'Ditandatangani oleh ' + have + ' daripada ' + need.length) : statementStatusName(s.status);
}

/** The machine is still writing: nobody can have read this version. */
const isWriting = (s: Statement) => !!s.drafting && s.drafting.status !== 'done' && s.drafting.status !== 'failed';

/** The text a witness had on this device. The officer's page starts from it, and so notices when somebody changed the statement meanwhile. */
let shownToWitness: Pick<Signing, 'id' | 'version' | 'header' | 'blocks'> | null = null;
export const fromWitness = (seen: typeof shownToWitness) => { shownToWitness = seen; };
onLeave(() => { shownToWitness = null; });

/** How it was read out, as chosen so far. It belongs to one version. */
interface How { version: number; method: ReadbackMethod; language: string; who: string }

function View({ s, item, segments }: { s: Statement; item: Item; segments: Segment[] }) {
  const t = useT();
  const path = '/statements/' + s.id;
  const media = canPlay(item), parts = useParts();
  const [player] = useState(() => new Player(item.duration_ms ?? 0));
  const byId = useMemo(() => new Map(segments.map((x) => [x.id, x])), [segments]);
  const [heard, setHeard] = useState<string | null>(null);
  const [reading, setReading] = useState(false);
  const operator = atLeast(s.my_role, 'operator'), admin = atLeast(s.my_role, 'admin');
  /** The version this person has in front of them. Every step refers to it, never to something newer that arrived meanwhile. */
  const [read, setRead] = useState<Statement>(() => {
    const w = shownToWitness;
    return w?.id === s.id ? { ...s, version: w.version, header: w.header, blocks: w.blocks.map((b) => ({ segment_ids: [], origin: 'human', ...s.blocks.find((x) => x.id === b.id), ...b })) } : s;
  });
  useEffect(() => { shownToWitness = null; }, []);
  const [see, setSee] = useState<'asked' | 'refused' | null>(null);
  const changes = useMemo(() => (s.version === read.version || isWriting(read) ? [] : compareStatement(read, s)), [s, read]);
  /** The newer version has the same words, so it is taken. What else it changed is said, until somebody has read it. */
  const [took, setTook] = useState<(Quiet & { from: number; /** A step was asked for, and this is why it was not done. */ refused?: boolean }) | null>(null);
  if ((s.version !== read.version || s.status !== read.status) && !changes.length) {
    const q = isWriting(read) ? null : quietChange(read, s);
    const both = (a: readonly number[] = [], b: readonly number[]) => [...new Set([...a, ...b])].sort((x, y) => x - y);
    if (q) setTook({ links: both(took?.links, q.links), settled: both(took?.settled, q.settled), status: q.status ?? took?.status ?? null, from: took?.from ?? read.version, ...(took?.refused ? { refused: true } : {}) });
    setRead(s);
  }
  const stale = changes.length > 0;
  const shown = stale ? read : s;
  const versions = useGet<Page<StatementVersion>>(stale || took ? path + '/versions' : null);
  const by = [...new Set((versions.data?.items ?? []).filter((v) => v.version > (stale ? read.version : took?.from ?? read.version)).map((v) => v.author.name))];
  /** What the witness corrected while it was read out. It stays here until the reading is recorded. */
  const [fixes, setFixes] = useState<Record<string, string>>({});
  const corrected = shown.blocks.filter((b) => fixes[b.id] !== undefined && fixes[b.id]!.trim() !== blockText(b).trim()).length;
  /** Corrections without a place: somebody has taken the answer out, or has read the statement back meanwhile. */
  const strayed = Object.entries(fixes).flatMap(([id, text]) => {
    const n = shown.blocks.findIndex((b) => b.id === id), b = shown.blocks[n];
    return !text.trim() || (b && (shown.status === 'draft' || shown.status === 'in_review' || text.trim() === blockText(b).trim())) ? [] : [{ key: id, label: b ? t('Part ', 'Bahagian ') + (n + 1) : t('A part that is no longer there', 'Bahagian yang sudah tiada'), text, drop: () => setFixes((f) => { const rest = { ...f }; delete rest[id]; return rest; }) }];
  });
  const [how, setHow] = useState<How | null>(null), chosen = how && how.version === s.version && (s.status === 'draft' || s.status === 'in_review') ? how : null;
  useUnsaved(corrected > 0 || strayed.length > 0 || !!chosen);
  const update = useCallback((next: Statement) => { setRead(next); setTook(null); setCached<Statement>(path, () => next); invalidate('/items/' + s.item_id, path + '/versions'); }, [path, s.item_id]);
  /**
   * Sends a step together with the version that is on the screen. When someone saved a newer one meanwhile, nothing is done:
   * the person sees what changed and reads it first.
   */
  const guard = useCallback(async (seen: Statement, work: (version: number) => Promise<void>): Promise<boolean> => {
    try { await work(seen.version); return true; } catch (e) {
      // Somebody took a speaker away meanwhile. The statement then says which part it is.
      if (e instanceof ApiError && ['seen_changed', 'speaker_unconfirmed', 'signatures_missing', 'signer_not_needed', 'already_signed'].includes(e.code)) invalidate('/statements/' + seen.id);
      if (!(e instanceof ApiError && e.code === 'version_conflict')) throw e;
      const now = await get<Statement>('/statements/' + seen.id);
      setCached<Statement>('/statements/' + seen.id, () => now);
      invalidate('/statements/' + seen.id + '/versions');
      if (!compareStatement(seen, now).length) {
        const q = quietChange(seen, now);
        // Nothing that anybody could have seen is different.
        if (!q) { await work(now.version); return true; }
        // The words are the same, but where they rest or whose they are is not. That is said, and the person decides again.
        setTook({ ...q, from: seen.version, refused: true });
        window.scrollTo(0, 0);
        return false;
      }
      setSee('refused');
      return false;
    }
  }, []);
  const step = useCallback((seen: Statement, action: string, body: object = {}) => guard(seen, async (v) => update(await post<Statement>('/statements/' + seen.id + '/' + action, { ...body, expected_version: v }))), [guard, update]);
  const play = useCallback((ids: readonly string[]) => {
    const segs = ids.map((i) => byId.get(i)).filter((x) => x && x.start_ms !== null && x.end_ms !== null) as Segment[];
    if (media && segs.length) player.playRange(Math.min(...segs.map((x) => x.start_ms!)), Math.max(...segs.map((x) => x.end_ms!)));
  }, [byId, media, player]);
  const listen = useCallback((block: string, ids: readonly string[]) => { setHeard((h) => (h === block ? null : block)); play(ids); }, [play]);
  const last = s.sent_back?.at(-1);
  const common = { s: shown, item, byId, heard, listen, play: media ? play : null };
  return (
    <div className="page statement">
      {media && <audio ref={player.attach} src={BASE + '/items/' + item.id + '/media'} preload="metadata" />}
      <PageHead title={s.template.name} tab={t('Statement', 'Pernyataan')} back={{ href: '/items/' + s.item_id + '?tab=statements', label: s.item_title }}>
        <div className="item-facts"><ClassBadge c={s.classification} /><span>{stateText(s)}</span><span className="muted">{languageName(s.language)}, {t('version ', 'versi ')}{s.version}</span>{s.supplementary_to && <Link href={'/statements/' + s.supplementary_to}>{t('Adds to an earlier statement', 'Tambahan kepada pernyataan terdahulu')}</Link>}</div>
      </PageHead>
      <Steps status={shown.status} reading={reading} all={signersOf(shown).every((r) => shown.signatures.some((x) => x.signer_role === r))} />
      <Kept title={t('Corrections from your reading were not recorded', 'Pembetulan daripada bacaan anda tidak direkodkan')} list={strayed}>{t('The statement changed before the reading was recorded. What you wrote down is kept here until you drop it or leave this page.', 'Pernyataan berubah sebelum bacaan direkodkan. Apa yang anda catat disimpan di sini sehingga anda membuangnya atau meninggalkan halaman ini.')}</Kept>
      {took && !stale && <div data-testid="quiet"><Notice tone={took.refused ? 'warn' : 'info'} live title={(took.refused ? t('Nothing was done. ', 'Tiada apa-apa dilakukan. ') : '') + (by.length ? t(by.join(', ') + ' saved this again meanwhile', by.join(', ') + ' menyimpan ini semula sementara itu') : t('This was saved again meanwhile', 'Ini disimpan semula sementara itu'))} actions={<Button small onClick={() => setTook(null)}>{t('I have seen it', 'Saya sudah maklum')}</Button>}>{t('The words are the same.', 'Perkataannya sama.')}{took.links.length > 0 && ' ' + t((took.links.length === 1 ? 'Part ' + took.links[0] + ' now points' : 'Parts ' + took.links.join(', ') + ' now point') + ' to other passages of the recording.', 'Bahagian ' + took.links.join(', ') + ' kini merujuk kepada petikan lain dalam rakaman.')}{took.settled.length > 0 && ' ' + t('It is now settled who said this: ', 'Telah ditentukan siapa yang menuturkannya: ') + parts(took.settled) + '.'}{took.status && ' ' + t('Its state is now: ', 'Statusnya sekarang: ') + stateText(s) + '.'}{took.refused && ' ' + t('Look at it, then do it again if it is still right.', 'Lihat dahulu, kemudian lakukannya semula jika masih betul.')}</Notice></div>}
      {stale && !(reading && shown.status === 'in_review') && <ChangedNotice by={by} onOpen={() => setSee('asked')} />}
      {s.drafting && s.drafting.status !== 'done' ? (s.drafting.status === 'failed' ? <Notice tone="danger" title={t('No draft was written', 'Tiada draf ditulis')}>{problemText(s.drafting.error)} {t('You can write it yourself below.', 'Anda boleh menulisnya sendiri di bawah.')}</Notice>
        : <div className="next"><div className="next-text"><Progress value={s.drafting.progress} label={stageName(s.drafting.stage)} /><p>{t('A first draft is being written from the recording.', 'Draf pertama sedang ditulis daripada rakaman.')}</p></div></div>) : null}
      {s.status === 'draft' && (s.returned_reason || last) && <Notice tone="warn" title={t('Sent back for changes', 'Dikembalikan untuk pembetulan')}>{last && (!s.returned_reason || last.reason === s.returned_reason) && <p>{sentBackText(last)}</p>}{s.returned_reason && <p>{s.returned_reason}</p>}</Notice>}
      {(!s.drafting || s.drafting.status === 'done' || s.drafting.status === 'failed') && (
        shown.status === 'draft' || (shown.status === 'in_review' && !reading) ? <Editor {...common} live={s} stale={stale} step={step} segments={segments} canEdit={operator} update={update} onRead={() => setReading(true)} corrected={corrected} dropFixes={() => setFixes({})} />
          : shown.status === 'in_review' ? <ReadBack {...common} s={s} fixes={fixes} setFixes={setFixes} how={chosen} setHow={setHow} update={(n) => { setReading(false); setFixes({}); setHow(null); update(n); }} onBack={(seen) => { setReading(false); if (seen) setRead(seen); }} />
            : <Finished {...common} stale={stale} step={step} guard={guard} operator={operator} admin={admin} update={update} />
      )}
      {see && stale && <ChangedDialog title={t('The statement changed', 'Pernyataan telah berubah')} lead={(see === 'refused' ? t('Nothing was done. ', 'Tiada apa-apa dilakukan. ') : '') + (by.length ? t('Changed by ' + by.join(', ') + '. ', 'Diubah oleh ' + by.join(', ') + '. ') : '') + t('This is what is different from what you had in front of you.', 'Inilah perbezaannya daripada apa yang ada di hadapan anda.')} list={changes} onRead={() => setRead(s)} onClose={() => setSee(null)} />}
      {heard && media && <NowPlaying player={player} />}
      <MarkTrail s={s} item={item} byId={byId} />
      {!!s.sent_back?.length && <SentBackVersions list={s.sent_back} />}
      <Versions s={s} />
    </div>
  );
}
function NowPlaying({ player }: { player: Player }) {
  const t = useT();
  const on = usePlayer(player, (x) => x.playing);
  return <div className="now-playing"><Button small kind="primary" icon={on ? 'pause' : 'play'} onClick={player.toggle}>{on ? t('Pause', 'Jeda') : t('Play', 'Main')}</Button><Button small icon="back3" onClick={() => player.back()}>{t('Back 3 seconds', 'Undur 3 saat')}</Button></div>;
}

interface Common { s: Statement; item: Item; byId: ReadonlyMap<string, Segment>; heard: string | null; listen: (block: string, ids: readonly string[]) => void; /** Null when there is nothing to hear. */ play: ((ids: readonly string[]) => void) | null }
/** The words of the recording behind an answer, shown under it while it plays. */
function Said({ ids, byId, item }: { ids: readonly string[]; byId: ReadonlyMap<string, Segment>; item: Item }) {
  const t = useT();
  return <div className="said"><p className="muted small-text">{t('What was said', 'Apa yang dituturkan')}</p>{ids.map((i) => byId.get(i)).filter((x) => !!x).map((x) => <p key={x.id} lang={x.language ?? undefined}><Rule state={item.status === 'certified' ? 'certified' : x.edited ? 'edited' : 'machine'} /><span>{whoSpoke(item, x.speaker) && <strong>{whoSpoke(item, x.speaker)}: </strong>}<Signs text={x.text} /></span></p>)}</div>;
}

/** What a person has written in a statement beyond what it held, part by part. */
function written(base: Pick<Statement, 'header' | 'blocks' | 'template'>, mine: Pick<Statement, 'header' | 'blocks'>): Words[] {
  return compareStatement(base, { ...mine, template: base.template }).flatMap((c) => (c.after === null || c.key === 'order' ? [] : [{ label: c.label ? fieldLabel(c.label).text : say('Part ', 'Bahagian ') + ((c.block ?? 0) + 1), text: c.after }]));
}
type Step = (seen: Statement, action: string, body?: object) => Promise<boolean>;
function Editor({ s, live, stale, step, item, byId, heard, listen, play, segments, canEdit, update, onRead, corrected, dropFixes }: Common & { live: Statement; stale: boolean; step: Step; segments: Segment[]; canEdit: boolean; update: (n: Statement) => void; onRead: () => void; corrected: number; dropFixes: () => void }) {
  const t = useT();
  const [header, setHeader] = useState(s.header);
  const [blocks, setBlocks] = useState(s.blocks);
  const [base, setBase] = useState(s);
  const [linking, setLinking] = useState<string | null>(null);
  const [back, setBack] = useState(false);
  const [checked, setChecked] = useState(false);
  const parts = useParts();
  /** The server says which parts have an unknown speaker, each time it answers. The blocks being typed in do not know it. */
  const facts = useMemo(() => new Map(s.blocks.map((b) => [b.id, b])), [s]);
  const open = unsettled(s.blocks), openNow = useRef(open.length);
  useEffect(() => { openNow.current = open.length; });
  const [settling, setSettling] = useState<string | null>(null);
  const typed = header !== base.header || blocks !== base.blocks, dirty = canEdit && typed;
  useUnsaved(dirty);
  const [spot] = useState(spotNow);
  const keep = useCallback((from: Statement, mine: Pick<Statement, 'header' | 'blocks'>) => setAside(spot, say('Your changes to the statement', 'Perubahan anda pada pernyataan'), written(from, mine)), [spot]);
  // Whoever may no longer change it can still copy what they had written.
  useEffect(() => { if (typed && !canEdit) { keep(base, { header, blocks }); setHeader(base.header); setBlocks(base.blocks); } }, [typed, canEdit, keep, base, header, blocks]);
  // Another person's version replaces this one only when nothing here would be lost.
  useEffect(() => { if (s.version !== base.version && !dirty) { setBase(s); setHeader(s.header); setBlocks(s.blocks); } }, [s, base, dirty]);
  /** The passages these answers rest on, as this person last looked at them; null for one that is not in the transcript. */
  const [looked, setLooked] = useState<ReadonlyMap<string, Segment | null>>(new Map()), cited = [...new Set(blocks.flatMap((b) => b.segment_ids))];
  const first = cited.filter((id) => (looked.get(id) ?? null) === null && (byId.has(id) || !looked.has(id)));
  if (first.length) setLooked(new Map([...looked, ...first.map((id) => [id, byId.get(id) ?? null] as const)]));
  const moved = cited.flatMap((id) => { const was = looked.get(id), now = byId.get(id) ?? null; return was && was.revision !== now?.revision ? [{ key: id, was, now }] : []; });
  /** An answer that was changed here rests on one of them, so it waits until the person has looked. */
  const waits = moved.some((m) => blocks.some((b) => b.segment_ids.includes(m.key) && !base.blocks.includes(b)));
  const latest = useRef({ header, blocks }), lookedNow = useRef(looked);
  useEffect(() => { latest.current = { header, blocks }; lookedNow.current = looked; });
  const seenSegments = () => Object.fromEntries([...lookedNow.current].flatMap(([id, g]) => (g ? [[id, g.revision]] : [])));
  /** What is saved and on the screen; a step refers to exactly this. */
  const seen = useRef(s);
  useEffect(() => { seen.current = base; }, [base]);
  // Somebody has read it back or signed it, or has it written again, while this was typed: it can no longer be saved, so it is kept beside.
  useEffect(() => () => { const now = latest.current, was = seen.current; if (now.header !== was.header || now.blocks !== was.blocks) keep(was, now); }, [keep]);
  /** What was sent and not answered. The server may hold it all the same: then the newer version there is this person's own. */
  const unsure = useRef<Pick<Statement, 'header' | 'blocks'>[]>([]);
  // Typing may have gone on while saving: keep it, and count only what was sent as saved.
  const saved = useCallback((n: Statement, sent: Pick<Statement, 'header' | 'blocks'>) => { seen.current = { ...n, header: sent.header, blocks: sent.blocks }; openNow.current = unsettled(n.blocks).length; setBase(seen.current); update(n); }, [update]);
  const save = useAction(async () => {
    const sent = { ...latest.current }, send = (version: number) => put<Statement>('/statements/' + s.id, { ...sent, expected_version: version, seen_segments: seenSegments() });
    let n: Statement;
    try { n = await send(seen.current.version); } catch (e) {
      if (isPassing(e)) unsure.current.push(sent);
      if (!(e instanceof ApiError && e.code === 'version_conflict')) throw e;
      const now = await get<Statement>('/statements/' + s.id), mine = unsure.current.find((x) => sameWriting(x, now));
      if (mine) saved(now, mine);
      // Only how far it has come is new, as after sending it back: every word is as it was when this was typed.
      else if (!sameWriting(seen.current, now)) throw e;
      n = sameWriting(sent, now) ? now : await send(now.version);
    }
    unsure.current = [];
    saved(n, sent);
  });
  const { run: runSave, busy: saving, error: saveError, clear: clearSave } = save;
  const going = useRef<Promise<boolean> | null>(null);
  const saveNow = useCallback(() => (going.current ??= runSave().finally(() => { going.current = null; })), [runSave]);
  // The answer was lost, but the newest version is what was sent: it is saved.
  useEffect(() => {
    if (saving || live.version === base.version) return;
    const mine = unsure.current.find((x) => sameWriting(x, live));
    if (mine) { unsure.current = []; clearSave(); saved(live, mine); }
  }, [live, base, saving, saved, clearSave]);
  const elsewhere = saveError instanceof ApiError && saveError.code === 'seen_changed';
  useEffect(() => { if (elsewhere) invalidate('/items/' + item.id); }, [elsewhere, item.id]);
  /** Has looked at what became of these passages. One that is gone can stay where it was cited before, but cannot be cited anew. */
  const lookedAgain = (at: Block) => {
    const those = moved.filter((m) => at.segment_ids.includes(m.key)), gone = new Set(those.filter((m) => !m.now).map((m) => m.key));
    setLooked(new Map([...looked, ...those.map((m) => [m.key, m.now] as const)]));
    if (gone.size) setBlocks((all) => all.map((b) => { const had = base.blocks.find((x) => x.id === b.id)?.segment_ids ?? [], ids = b.segment_ids.filter((x) => !gone.has(x) || had.includes(x)); return ids.length === b.segment_ids.length ? b : { ...b, segment_ids: ids }; }));
    if (elsewhere) clearSave();
  };
  const conflict = saveError instanceof ApiError && saveError.code === 'version_conflict';
  // A lost connection is no reason to stop saving. A newer version by someone else is, and so is a plain refusal.
  const again = !saveError || isPassing(saveError) || isSignedOut(saveError) || isHandedOver(saveError);
  useEffect(() => {
    if (!dirty || saving || !again || waits) return;
    const w = setTimeout(() => void saveNow(), saveError ? 6000 : 12_000);
    return () => clearTimeout(w);
  }, [dirty, header, blocks, saving, saveError, again, waits, saveNow]);
  useEffect(() => { if (conflict) invalidate('/statements/' + s.id); }, [conflict, s.id]);
  /** Waits for a save that is under way, then saves what is left. True once everything typed is with the server. */
  const allSaved = async () => {
    for (let i = 0; i < 5; i++) {
      if (going.current) await going.current;
      if (latest.current.header === seen.current.header && latest.current.blocks === seen.current.blocks) return true;
      if (!(await saveNow())) return false;
    }
    return false;
  };
  const gapsLeft = missing(header, s.template.header_fields, blocks);
  const complete = !gapsLeft.fields.length && !gapsLeft.emptyBlocks.length && !gapsLeft.noBlocks;
  const submit = useAction(async () => { if (await allSaved() && await step(seen.current, 'submit')) window.scrollTo(0, 0); });
  const readNow = useAction(async () => { if (await allSaved() && !openNow.current) { onRead(); window.scrollTo(0, 0); } });
  // What is confirmed is what is stored, so typing is saved first.
  const settle = useAction(async (id: string) => { if (await allSaved()) setSettling(id); });
  const toBack = useAction(async () => { if (await allSaved()) setBack(true); });
  const sendBack = async (reason: string) => {
    try { update(await post<Statement>('/statements/' + s.id + '/return', { reason, expected_version: seen.current.version, expected_signatures: seen.current.signatures.length })); } catch (e) {
      if (e instanceof ApiError && (e.code === 'version_conflict' || e.code === 'seen_changed')) { invalidate('/statements/' + s.id); throw new ApiError(409, 'return_again', ''); }
      throw e;
    }
  };
  const settled = async (id: string) => {
    try { update(await post<Statement>('/statements/' + s.id + '/confirm-speaker', { expected_version: seen.current.version, block_id: id, seen_segments: Object.fromEntries((facts.get(id)?.segment_ids ?? []).flatMap((x) => (byId.has(x) ? [[x, byId.get(x)!.revision]] : []))) })); } catch (e) {
      if (e instanceof ApiError && e.code === 'seen_changed') invalidate('/items/' + item.id);
      if (e instanceof ApiError && (e.code === 'version_conflict' || e.code === 'speaker_already_clear')) invalidate('/statements/' + s.id);
      // Never sent again by itself: the part may rest on another place now.
      throw !(e instanceof ApiError) ? e : e.code === 'version_conflict' ? new ApiError(409, 'confirm_again', '') : e;
    }
  };
  const asked = settling ? facts.get(settling) : undefined;
  const take = (v: Statement) => { seen.current = v; setBase(v); };
  const change = (id: string, c: Parameters<typeof editBlock>[2]) => setBlocks((b) => editBlock(b, id, c));
  const add = (type: Block['type']) => setBlocks((b) => [...b, type === 'qa' ? { id: newId(), type, question: '', answer: '', segment_ids: [], origin: 'human' } : { id: newId(), type, text: '', segment_ids: [], origin: 'human' }]);
  const qa = s.template.style === 'qa';
  return (
    <div className="statement-grid">
      <div className="sheet-paper">
        <div className="sheet-fields">{s.template.header_fields.map((f) => <Field key={f.key} label={fieldLabel(f.label).text + (f.required ? '' : t(' (optional)', ' (pilihan)'))} error={checked && f.required && !(header[f.key] ?? '').trim() ? t('Fill this in', 'Isi ruangan ini') : null}>{(p) => <input {...p} autoComplete="off" disabled={!canEdit} value={header[f.key] ?? ''} onChange={(e) => setHeader({ ...header, [f.key]: e.target.value })} />}</Field>)}</div>
        {s.template.opening && <p className="record" lang={s.language}>{s.template.opening}</p>}
        <ol className="blocks">{blocks.map((b, i) => (
          <li key={b.id} className={'block' + (checked && !blockText(b).trim() ? ' lacking' : '')}>
            <Rule state={b.origin === 'ai' ? 'machine' : 'edited'} />
            <div className="block-main">
              {b.type === 'qa' && <div className="qa"><span className="qa-mark" aria-hidden="true">{s.language === 'ms' ? 'S' : 'Q'}{i + 1}</span><textarea className="record q" lang={s.language} aria-label={t('Question ', 'Soalan ') + (i + 1)} disabled={!canEdit} rows={1} value={b.question ?? ''} onChange={(e) => change(b.id, { question: e.target.value })} /></div>}
              <div className="qa">{b.type === 'qa' && <span className="qa-mark" aria-hidden="true">{s.language === 'ms' ? 'J' : 'A'}{i + 1}</span>}<textarea className="record" lang={s.language} aria-label={(b.type === 'qa' ? t('Answer ', 'Jawapan ') : t('Paragraph ', 'Perenggan ')) + (i + 1)} disabled={!canEdit} rows={2} value={blockText(b)} onChange={(e) => change(b.id, b.type === 'qa' ? { answer: e.target.value } : { text: e.target.value })} /></div>
              <div className="block-tools">
                {b.segment_ids.length > 0 && <Source ids={b.segment_ids} byId={byId} open={(ids) => listen(b.id, ids)} />}
                {canEdit && <Button small kind="quiet" icon="link" onClick={() => setLinking(b.id)}>{b.segment_ids.length ? t('Change link', 'Tukar pautan') : t('Link to the recording', 'Pautkan ke rakaman')}</Button>}
                <span className="muted small-text">{b.origin === 'ai' ? t('Machine draft', 'Draf mesin') : ''}</span><span className="spacer" />
                {canEdit && <><Button small kind="quiet" icon="up" disabled={i === 0} aria-label={t('Move up', 'Naikkan') + ' ' + (i + 1)} onClick={() => setBlocks((x) => moveBlock(x, b.id, -1))} /><Button small kind="quiet" icon="down" disabled={i === blocks.length - 1} aria-label={t('Move down', 'Turunkan') + ' ' + (i + 1)} onClick={() => setBlocks((x) => moveBlock(x, b.id, 1))} /><Button small kind="quiet" icon="trash" aria-label={t('Remove', 'Buang') + ' ' + (i + 1)} onClick={() => setBlocks((x) => x.filter((y) => y.id !== b.id))} /></>}
              </div>
              {facts.get(b.id) && <SpeakerMark b={facts.get(b.id)!} item={item} byId={byId} play={play} busy={settle.busy} {...(canEdit && !stale ? { onSettle: () => void settle.run(b.id) } : {})} />}
              {canEdit && moved.some((m) => b.segment_ids.includes(m.key)) && <Moved item={item} list={moved.filter((m) => b.segment_ids.includes(m.key))} title={t('What the transcript says here has changed', 'Apa yang dinyatakan oleh transkrip di sini telah berubah')} onSeen={() => lookedAgain(b)}>{waits ? t('What you change here is saved once you have compared it.', 'Apa yang anda ubah di sini disimpan selepas anda membandingkannya.') : t('Check whether the statement still says what was said.', 'Semak sama ada pernyataan masih menyatakan apa yang dituturkan.')}</Moved>}
              {heard === b.id && <Said ids={b.segment_ids} byId={byId} item={item} />}
            </div>
          </li>
        ))}</ol>
        {canEdit && <div className="actions"><Button icon="plus" onClick={() => add(qa ? 'qa' : 'para')}>{qa ? t('Add a question', 'Tambah soalan') : t('Add a paragraph', 'Tambah perenggan')}</Button>{qa && <Button kind="quiet" icon="plus" onClick={() => add('para')}>{t('Add a paragraph', 'Tambah perenggan')}</Button>}</div>}
        {s.template.closing && <p className="record" lang={s.language}>{s.template.closing}</p>}
      </div>
      <aside className="statement-side">
        {canEdit ? (
          <div className="panel stack">
            <h2>{s.status === 'draft' ? t('Check every answer', 'Semak setiap jawapan') : t('Review', 'Semakan')}</h2>
            <p>{s.status === 'draft' ? t('Listen to the source, correct the words, and fill in the particulars.', 'Dengar sumbernya, betulkan perkataan, dan isi butiran.') : t('Make last changes, then read it back to the witness.', 'Buat perubahan terakhir, kemudian bacakan kepada saksi.')}</p>
            {checked && !complete && <Notice tone="warn" live>{gapsLeft.noBlocks ? t('The statement is empty.', 'Pernyataan ini kosong.') : <>{gapsLeft.fields.length > 0 && <p>{t('Fill in: ', 'Isi: ')}{gapsLeft.fields.map((f) => f.label).join(', ')}</p>}{gapsLeft.emptyBlocks.length > 0 && <p>{t('Some answers are empty.', 'Ada jawapan yang kosong.')}</p>}</>}</Notice>}
            {corrected > 0 && <Notice actions={<Button small kind="quiet" onClick={dropFixes}>{t('Drop', 'Buang')}</Button>}>{corrected === 1 ? t('1 correction from the reading is kept. It is there again when you read on.', '1 pembetulan daripada bacaan disimpan. Ia ada semula apabila anda menyambung bacaan.') : t(corrected + ' corrections from the reading are kept. They are there again when you read on.', corrected + ' pembetulan daripada bacaan disimpan. Semuanya ada semula apabila anda menyambung bacaan.')}</Notice>}
            {open.length > 0 && <Notice tone="warn" title={parts(open) + ': ' + t('speaker not known', 'penutur tidak diketahui')}>{t('Before it can be read back, confirm who said it, rewrite it, or name the speaker in the transcript.', 'Sebelum ia boleh dibacakan, sahkan siapa yang menuturkannya, tulis semula, atau namakan penutur dalam transkrip.')}</Notice>}
            {stale ? null : s.status === 'draft' ? <Button kind="primary" busy={submit.busy} onClick={() => { setChecked(true); if (complete) void submit.run(); }}>{t('Send to review', 'Hantar untuk semakan')}</Button>
              : open.length > 0 ? null : <Button kind="primary" busy={readNow.busy} onClick={() => { setChecked(true); if (complete) void readNow.run(); }}>{t('Read it back to the witness', 'Bacakan kepada saksi')}</Button>}
            <Button busy={saving} disabled={!dirty} onClick={() => void saveNow()}>{dirty ? t('Save', 'Simpan') : t('Saved', 'Disimpan')}</Button>
            {s.status === 'in_review' && <Button kind="quiet" busy={toBack.busy} onClick={() => void toBack.run()}>{t('Send back for changes', 'Kembalikan untuk pembetulan')}</Button>}
            <ErrorNote error={saveError ?? submit.error ?? settle.error} />
            {conflict && live.version !== base.version && <ChangeList list={compareStatement(base, live)} />}
            {conflict && live.version !== base.version && <div className="actions"><Button small onClick={() => { save.clear(); keep(base, { header, blocks }); take(live); setHeader(live.header); setBlocks(live.blocks); update(live); }}>{t('Load their version', 'Muatkan versi mereka')}</Button>
              <Button small kind="quiet" onClick={() => { save.clear(); take({ ...live, header: base.header, blocks: base.blocks }); void saveNow(); }}>{t('Save mine over it', 'Simpan teks saya')}</Button></div>}
          </div>
        ) : <p className="muted">{t('You can read this statement but not change it.', 'Anda boleh membaca pernyataan ini tetapi tidak boleh mengubahnya.')}</p>}
        {s.gaps.length > 0 && <Section title={t('Still to ask', 'Masih perlu ditanya')}><ul className="gaps">{s.gaps.map((g, i) => <li key={i}><p className="gap-q">{g.question}</p><p className="muted small-text">{g.why}</p></li>)}</ul></Section>}
      </aside>
      {linking && <LinkDialog segments={segments} item={item} chosen={blocks.find((b) => b.id === linking)?.segment_ids ?? []} onClose={() => setLinking(null)} onSave={(ids) => { change(linking, { segment_ids: ids }); setLinking(null); }} />}
      {settling && asked?.speaker_unknown && <SettleDialog s={s} moved={stale} b={asked} part={s.blocks.indexOf(asked) + 1} item={item} byId={byId} play={play} onDone={() => settled(settling)} onClose={() => setSettling(null)} />}
      {back && <Confirm title={t('Send back for changes', 'Kembalikan untuk pembetulan')} action={t('Send back', 'Kembalikan')} reason={{ label: t('What needs changing?', 'Apa yang perlu diubah?'), min: 3 }} to={String(s.version)} onClose={() => setBack(false)} onDone={sendBack} />}
    </div>
  );
}
function LinkDialog({ segments, item, chosen, onSave, onClose }: { segments: Segment[]; item: Item; chosen: readonly string[]; onSave: (ids: string[]) => void; onClose: () => void }) {
  const t = useT();
  const [ids, setIds] = useState(() => new Set(chosen));
  const [find, setFind] = useState('');
  const f = find.trim().toLowerCase();
  const shown = segments.filter((s) => (f ? s.text.toLowerCase().includes(f) : ids.size ? segments.some((x) => ids.has(x.id) && Math.abs(x.idx - s.idx) < 12) : true)).slice(0, 60);
  return (
    <Dialog title={t('Where in the recording was this said?', 'Di mana dalam rakaman ini dituturkan?')} onClose={onClose} wide held={ids.size !== new Set(chosen).size || chosen.some((x) => !ids.has(x))}>
      <TextField label={t('Find words', 'Cari perkataan')} type="search" value={find} onChange={(e) => setFind(e.target.value)} />
      <fieldset className="pick"><legend className="sr">{t('Passages', 'Petikan')}</legend>{shown.map((s) => <Check key={s.id} label={<>{whoSpoke(item, s.speaker) && <strong>{whoSpoke(item, s.speaker)}: </strong>}{s.text}</>} checked={ids.has(s.id)} onChange={(e) => { const n = new Set(ids); if (e.target.checked) n.add(s.id); else n.delete(s.id); setIds(n); }} />)}{!shown.length && <p>{t('Nothing matches.', 'Tiada yang sepadan.')}</p>}</fieldset>
      {shown.length === 60 && <p className="muted">{t('Showing the first 60. Type a few words to narrow it.', 'Memaparkan 60 yang pertama. Taip beberapa perkataan untuk mengecilkannya.')}</p>}
      <div className="dialog-actions"><Button onClick={onClose}>{t('Cancel', 'Batal')}</Button><Button kind="primary" data-goes="" onClick={() => onSave(segments.filter((s) => ids.has(s.id)).map((s) => s.id))}>{t('Use these', 'Guna ini')}</Button></div>
    </Dialog>
  );
}

/** Large type, one answer at a time, with room to write down what the witness corrects. */
function ReadBack({ s: live, item, byId, heard, listen, play, fixes, setFixes, how, setHow, update, onBack }: Common & { how: How | null; setHow: (h: How) => void; fixes: Record<string, string>; setFixes: (f: Record<string, string>) => void; update: (n: Statement) => void; onBack: (seen?: Statement) => void }) {
  const t = useT();
  // The witness hears one version from beginning to end. A newer one stops the reading instead of changing under it.
  const [s] = useState(live);
  const [known] = useState(() => item.speakers.find((x) => x.role === 'interpreter')?.name ?? ''), now: How = how ?? { version: s.version, method: 'officer_read', language: s.language, who: known };
  const { method, language, who } = now, choose = (c: Partial<How>) => setHow({ ...now, ...c });
  const [open, setOpen] = useState<string | null>(null);
  const corrections = s.blocks.filter((b) => fixes[b.id] !== undefined && fixes[b.id]!.trim() !== blockText(b).trim()).map((b) => ({ block_id: b.id, before: blockText(b), after: fixes[b.id]!.trim() }));
  const send = useAction(async () => update(await post<Statement>('/statements/' + s.id + '/readback', { language, method, ...(method === 'interpreter' ? { interpreter_name: who.trim() } : {}), corrections, confirmed: true, expected_version: s.version })));
  const { error: refused } = send;
  const stale = refused instanceof ApiError && (refused.code === 'version_conflict' || refused.code === 'speaker_unconfirmed');
  // A speaker may be taken away while it is being read. The words stay the same, but this part has to be settled first.
  const parts = useParts(), left = unsettled(live.blocks).filter((n) => !corrections.some((c) => c.block_id === live.blocks[n - 1]!.id));
  useEffect(() => { if (stale) invalidate('/statements/' + s.id); }, [stale, s.id]);
  // The word of whoever records it covers how it was read, in which language, by whom, and every correction.
  const sure = useAgreed(JSON.stringify([s.version, method, language, method === 'interpreter' && who.trim(), corrections, left]));
  const n = corrections.length, tongue = languageName(language), withThem = n === 0 ? '' : say(n === 1 ? ', with the correction above' : ', with the ' + n + ' corrections above', n === 1 ? ', bersama pembetulan di atas' : ', bersama ' + n + ' pembetulan di atas');
  const said = {
    officer_read: t('The whole statement was read aloud to the witness in ' + tongue + withThem + ', and the witness said it is correct', 'Seluruh pernyataan telah dibacakan kepada saksi dalam bahasa ' + tongue + withThem + ', dan saksi mengatakan ia betul'),
    interpreter: t('The whole statement was read to the witness in ' + tongue + ' through the interpreter' + (who.trim() && ' ' + who.trim()) + withThem + ', and the witness said it is correct', 'Seluruh pernyataan telah dibacakan kepada saksi dalam bahasa ' + tongue + ' melalui jurubahasa' + (who.trim() && ' ' + who.trim()) + withThem + ', dan saksi mengatakan ia betul'),
    self_read: t('The witness read the whole statement in ' + tongue + withThem + ', and said it is correct', 'Saksi telah membaca seluruh pernyataan dalam bahasa ' + tongue + withThem + ', dan mengatakan ia betul'),
  }[method];
  if (live.version !== s.version) {
    return (
      <div className="stack"><Notice tone="danger" title={t('The statement changed while it was being read', 'Pernyataan berubah semasa dibacakan')} actions={<Button small kind="primary" onClick={() => onBack(live)}>{t('I have read the change', 'Saya telah membaca perubahan ini')}</Button>}>{t('The reading was not recorded. Look at what changed, then read it to the witness from the beginning.', 'Bacaan tidak direkodkan. Lihat apa yang berubah, kemudian bacakan kepada saksi dari awal.')}</Notice>
        <div className="panel"><ChangeList list={compareStatement(s, live)} /></div></div>
    );
  }
  return (
    <div className="readback">
      <div className="next"><div className="next-text"><p><strong>{t('Read each answer aloud.', 'Bacakan setiap jawapan dengan kuat.')}</strong> {t('When the witness wants a change, choose Correct and write it as they say it.', 'Apabila saksi mahu perubahan, pilih Betulkan dan tulis seperti yang dikatakannya.')}</p></div><Button onClick={() => onBack()}>{t('Back to review', 'Kembali ke semakan')}</Button></div>
      <div className="sheet-paper large">
        {s.template.header_fields.filter((f) => s.header[f.key]).length > 0 && <dl className="facts">{s.template.header_fields.filter((f) => s.header[f.key]).map((f) => <div key={f.key}><FieldName label={f.label} language={s.language} /><dd>{s.header[f.key]}</dd></div>)}</dl>}
        {s.template.opening && <p className="record" lang={s.language}>{s.template.opening}</p>}
        <ol className="blocks">{s.blocks.map((b, i) => {
          const fixed = fixes[b.id];
          return (
            <li key={b.id} className="read-block">
              {b.type === 'qa' && <p className="record q" lang={s.language}><Signs text={b.question ?? ''} /></p>}
              {open === b.id ? <Field label={t('As the witness wants it', 'Seperti yang dikehendaki saksi')}>{(p) => <textarea {...p} className="record" rows={4} autoFocus readOnly={send.busy} value={fixed ?? blockText(b)} onChange={(e) => setFixes({ ...fixes, [b.id]: e.target.value })} />}</Field>
                : fixed !== undefined && fixed.trim() !== blockText(b).trim() ? <div className="record"><Diff before={blockText(b)} after={fixed.trim()} /></div> : <p className="record" lang={s.language}><Signs text={blockText(b)} /></p>}
              <div className="block-tools">
                {open === b.id ? <Button small kind="primary" disabled={!(fixed ?? blockText(b)).trim()} onClick={() => setOpen(null)}>{t('Done', 'Selesai')}</Button> : <Button small icon="edit" disabled={send.busy} onClick={() => setOpen(b.id)}>{t('Correct', 'Betulkan')}<span className="sr"> {i + 1}</span></Button>}
                {fixed !== undefined && <Button small kind="quiet" icon="undo" disabled={send.busy} onClick={() => { const n = { ...fixes }; delete n[b.id]; setFixes(n); setOpen(null); }}>{t('Undo', 'Buat asal')}</Button>}
                {b.segment_ids.length > 0 && <Source ids={b.segment_ids} byId={byId} open={(ids) => listen(b.id, ids)} />}
              </div>
              {live.blocks[i] && <SpeakerMark b={live.blocks[i]} item={item} byId={byId} play={play} />}
              {heard === b.id && <Said ids={b.segment_ids} byId={byId} item={item} />}
            </li>
          );
        })}</ol>
        {s.template.closing && <p className="record" lang={s.language}>{s.template.closing}</p>}
      </div>
      <Form busy={send.busy} className="panel form" onSubmit={(e) => { e.preventDefault(); void send.run(); }}>
        <h2>{t('Record of the reading', 'Rekod bacaan')}</h2>
        <Choice<ReadbackMethod> label={t('How was it read?', 'Bagaimana ia dibacakan?')} value={method} onChange={(m) => choose({ method: m })} options={[{ value: 'officer_read', label: t('The officer read it aloud', 'Pegawai membacakannya') }, { value: 'interpreter', label: t('Through an interpreter', 'Melalui jurubahasa') }, { value: 'self_read', label: t('The witness read it', 'Saksi membacanya sendiri') }]} />
        <div className="form-row"><SelectField label={t('In which language?', 'Dalam bahasa apa?')} value={language} onChange={(e) => choose({ language: e.target.value })}>{LANGUAGE_CODES.map((l) => <option key={l} value={l}>{languageName(l)}</option>)}</SelectField>
          {method === 'interpreter' && <TextField label={t('Name of the interpreter', 'Nama jurubahasa')} required value={who} onChange={(e) => choose({ who: e.target.value })} />}</div>
        <p>{corrections.length === 0 ? t('No corrections.', 'Tiada pembetulan.') : corrections.length === 1 ? t('1 correction will be recorded with its wording before and after.', '1 pembetulan akan direkodkan dengan ayat sebelum dan selepasnya.') : t(corrections.length + ' corrections will be recorded with their wording before and after.', corrections.length + ' pembetulan akan direkodkan dengan ayat sebelum dan selepasnya.')}</p>
        <Agree name="readback" label={said} agreed={sure} />
        <ErrorNote error={send.error} />
        {left.length > 0 && <Notice tone="warn" live title={parts(left) + ': ' + t('speaker not known', 'penutur tidak diketahui')}>{t('Correct it as the witness says it, or go back to review and confirm who said it.', 'Betulkannya seperti yang dikatakan saksi, atau kembali ke semakan dan sahkan siapa yang menuturkannya.')}</Notice>}
        <div className="form-actions"><Button type="submit" kind="primary" busy={send.busy} disabled={!sure.yes || left.length > 0 || open !== null || (method === 'interpreter' && !who.trim())}>{t('Record the reading', 'Rekodkan bacaan')}</Button></div>
      </Form>
    </div>
  );
}

function Finished({ s, stale, step, guard, item, byId, heard, listen, play, operator, admin, update }: Common & { stale: boolean; step: Step; guard: (seen: Statement, work: (version: number) => Promise<void>) => Promise<boolean>; operator: boolean; admin: boolean; update: (n: Statement) => void }) {
  const t = useT();
  const { handOver, me } = useSession();
  /** What has to end first: the witness must not be left with it, and handing over loads the page again. */
  const [first, setFirst] = useState<ReturnType<typeof beforeLeaving> | null>(null);
  const hand = useAction(async (role: SignerRole) => {
    const now = beforeLeaving();
    if (now.recording || now.sending || now.unsaved) { setFirst(now); return; }
    setFirst(null);
    await guard(s, async (expected_version) => { await post('/me/handover', { statement_id: s.id, expected_version, role }); awaitSigner({ owner: me.user.id, id: s.id, version: expected_version, role }); handOver(); });
  });
  const parts = useParts(), open = s.status === 'locked' ? [] : unsettled(s.blocks);
  const [lent, setLent] = useState(() => awaitedSigner(me.user.id, s.id));
  /** Whose signature did not come although they had the device. With a speaker that is not known nobody could sign, and the page says that instead. */
  const without = lent && operator && !stale && !open.length && (s.status === 'read_back' || s.status === 'signed') && lent.version === s.version && signersOf(s).includes(lent.role) && !s.signatures.some((x) => x.signer_role === lent.role) ? lent.role : null;
  const [asking, setAsking] = useState(true);
  const settled = useCallback(() => { forgetSigner(); setLent(null); }, []);
  useEffect(() => { if (lent && !without && !stale) settled(); }, [lent, without, stale, settled]);
  const [why, setWhy] = useState<{ code: SendBackCode; who: SignerRole } | null>(null);
  const reading = useReadingText();
  const [dialog, setDialog] = useState<'back' | 'more' | null>(null);
  /** The dialog says itself when what is on the screen has changed, and waits until somebody has looked. So what is on the screen is what is locked. */
  const [locking, setLocking] = useState(false);
  // The button that opened the dialog is gone once it is locked. The dialog gives the focus back first, to nowhere.
  const sealed = useRef(false);
  useEffect(() => { if (!locking && sealed.current) { sealed.current = false; document.getElementById('main')?.focus({ preventScroll: true }); } }, [locking]);
  const pdf = useExport(s.item_id, { statement_id: s.id }), pack = useExport(s.item_id);
  const has = (r: SignerRole) => s.signatures.some((x) => x.signer_role === r);
  const needs = signersOf(s);
  const next = needs.find((r) => !has(r));  const ask = { witness: t('Hand the device to the witness', 'Serahkan peranti kepada saksi'), interpreter: t('Hand the device to the interpreter', 'Serahkan peranti kepada jurubahasa'), officer: t('Officer signs', 'Pegawai menandatangani') };
  const role = { witness: t('Witness', 'Saksi'), interpreter: t('Interpreter', 'Jurubahasa'), officer: t('Officer', 'Pegawai') };
  const other = s.worked_on_by_me && !item.allow_self_certify;
  return (
    <div className="statement-grid">
      <div className={'sheet-paper' + (s.status === 'locked' ? ' sealed' : '')}>
        <Written s={s} byId={byId} item={item} heard={heard} listen={listen} play={play} />
        {s.readback && <div className="closing"><h2>{t('Reading', 'Bacaan')}</h2><p>{reading(s.readback)}</p>
          {s.readback.corrections.map((c, i) => <Diff key={i} before={c.before} after={c.after} />)}</div>}
        {s.signatures.length > 0 && <Signatures list={s.signatures} />}
        {s.sha256 && <p className="muted small-text">{t('Fingerprint of this statement (SHA-256): ', 'Cap jari digital pernyataan ini (SHA-256): ')}<Hash value={s.sha256} /></p>}
      </div>
      <aside className="statement-side">
        {s.status !== 'locked' && hasNews(s) && <Notice tone="warn" title={t('Before signing and locking', 'Sebelum menandatangani dan mengunci')}><Before s={s} /></Notice>}
        <div className="panel stack">
          {s.status === 'locked' ? (
            <>
              <h2>{t('Locked', 'Dikunci')}</h2><p>{s.locked_at && t('Locked on ' + dateTime(s.locked_at) + '. ', 'Dikunci pada ' + dateTime(s.locked_at) + '. ')}{t('It can no longer be changed.', 'Ia tidak boleh diubah lagi.')}</p><AtLock s={s} />
              {pack.jobId ? <ExportJob id={pack.jobId} again={pack.again} busy={pack.make.busy} /> : operator && <Button kind="primary" icon="download" busy={pack.make.busy} onClick={() => void pack.make.run('evidence_pack')}>{t('Make the evidence pack', 'Buat pakej bukti')}</Button>}
              <CheckersHint />
              {pdf.jobId ? <ExportJob id={pdf.jobId} again={pdf.again} busy={pdf.make.busy} /> : operator && <Button icon="download" busy={pdf.make.busy} onClick={() => void pdf.make.run('pdf')}>{t('Statement as PDF', 'Pernyataan sebagai PDF')}</Button>}
              <ErrorNote error={pack.make.error ?? pdf.make.error} />
              {operator && <Button kind="quiet" icon="plus" onClick={() => setDialog('more')}>{t('Add a further statement', 'Tambah pernyataan lanjut')}</Button>}
            </>
          ) : open.length > 0 ? (
            <>
              <h2>{t('This cannot go on yet', 'Ini belum boleh diteruskan')}</h2>
              <Notice tone="warn" title={parts(open) + ': ' + t('speaker not known', 'penutur tidak diketahui')}>{t('It cannot be signed or locked like this. Name the speaker in the transcript, or send it back and settle it there.', 'Ia tidak boleh ditandatangani atau dikunci begini. Namakan penutur dalam transkrip, atau kembalikan pernyataan dan tentukannya di sana.')}</Notice>
              {operator && !stale && <Button onClick={() => setDialog('back')}>{t('Send back for changes', 'Kembalikan untuk pembetulan')}</Button>}
            </>
          ) : next ? (
            <>
              <h2>{t('Signatures', 'Tandatangan')}</h2>
              <ul className="needs">{needs.map((r) => <li key={r}>{has(r) ? <Icon name="check" size={18} /> : <Icon name="pen" size={18} />}<span>{role[r]} <span className="muted">{has(r) ? t('signed', 'telah menandatangani') : t('not signed yet', 'belum menandatangani')}{s.signatures.some((x) => x.signer_role === r && doubtful(x)) && t(', see the note', ', lihat catatan')}</span></span></li>)}</ul>
              {without && <Notice tone="warn" title={t('The device came back without a signature', 'Peranti dikembalikan tanpa tandatangan')} actions={<Button small onClick={() => setAsking(true)}>{t('Say what happened', 'Nyatakan apa yang berlaku')}</Button>} />}
              {stale ? null : operator ? next === 'officer' ? <LinkButton kind="primary" icon="pen" href={'/statements/' + s.id + '/sign'}>{ask[next]}</LinkButton>
                : <><p>{t('They see only the text to sign. Your password, or a code, is needed to open anything else again.', 'Mereka hanya melihat teks untuk ditandatangani. Kata laluan anda, atau kod, diperlukan untuk membuka apa-apa lagi semula.')}</p><Button kind="primary" icon="pen" busy={hand.busy} onClick={() => void hand.run(next)}>{ask[next]}</Button>{first && <Notice tone="warn" live>{first.recording ? t('A recording is running. Stop it first.', 'Rakaman sedang berjalan. Hentikannya dahulu.') : first.sending ? t('A file is still being sent. Wait until it has arrived, then hand over the device.', 'Fail masih sedang dihantar. Tunggu sehingga ia sampai, kemudian serahkan peranti.') : t('Something you typed is not saved. Save it first.', 'Ada sesuatu yang anda taip belum disimpan. Simpannya dahulu.')}</Notice>}</> : <p>{t('Waiting for signatures.', 'Menunggu tandatangan.')}</p>}
              {operator && !stale && <p className="muted small-text">{t('If somebody refuses to sign or has left, or a signature is wrong, send it back and say why. It is then read again, and everybody signs again.', 'Jika seseorang enggan menandatangani atau telah pergi, atau ada tandatangan yang salah, kembalikan pernyataan ini dan nyatakan sebabnya. Ia kemudian dibacakan semula, dan semua menandatangani semula.')}</p>}
              {operator && !stale && <Button kind="quiet" onClick={() => setDialog('back')}>{t('Send back for changes', 'Kembalikan untuk pembetulan')}</Button>}
            </>
          ) : (
            <>
              <h2>{t('Everyone has signed', 'Semua telah menandatangani')}</h2>
              {stale ? null : admin && !other ? <><p>{t('Read it once more, then lock it to finish. After that nobody can change it.', 'Baca sekali lagi, kemudian kunci untuk menamatkannya. Selepas itu tiada sesiapa boleh mengubahnya.')}</p><Button kind="primary" icon="lock" onClick={() => { invalidate('/statements/' + s.id); setLocking(true); }}>{t('Lock the statement', 'Kunci pernyataan')}</Button></>
                : admin ? <p>{t('You wrote part of this statement, so another admin of this case locks it.', 'Anda menulis sebahagian pernyataan ini, jadi pentadbir lain bagi kes ini akan menguncinya.')} <Certifiers item={item} people={s.lockers} worked={undefined} /></p>
                : <p>{t('An admin of this case locks it.', 'Pentadbir kes ini akan menguncinya.')} <Certifiers item={item} people={s.lockers} worked={undefined} /></p>}
              {operator && !stale && <p className="muted small-text">{t('A wrong signature cannot be replaced. Send the statement back, and everybody signs the new version.', 'Tandatangan yang salah tidak boleh diganti. Kembalikan pernyataan, dan semua orang menandatangani versi baharu.')}</p>}
              {operator && !stale && <Button kind="quiet" onClick={() => setDialog('back')}>{t('Send back for changes', 'Kembalikan untuk pembetulan')}</Button>}
            </>
          )}
          {/* Not beside the button: after a refusal the next step is another one, and the reason has to stay. */}
          {s.status !== 'locked' && !open.length && <ErrorNote error={hand.error} />}
        </div>
      </aside>
      {locking && <LockDialog s={s} onClose={() => setLocking(false)} onDone={async () => { if (await step(s, 'lock', { expected_signatures: s.signatures.length })) { toast(t('Locked', 'Dikunci')); sealed.current = true; } }} />}
      {dialog === 'back' && <SendBack s={s} item={item} first={why?.code ?? (open.length ? 'speaker_unclear' : '')} who={why?.who ?? ''} stale={stale} onDone={(n) => { settled(); update(n); }} onClose={() => { setDialog(null); setWhy(null); }} />}
      {without && asking && dialog === null && <NotSigned role={without} onClose={() => setAsking(false)} onLater={() => { setAsking(false); settled(); }} onBack={(code) => { setAsking(false); setWhy({ code, who: without }); setDialog('back'); }} />}
      {dialog === 'more' && <Confirm title={t('Add a further statement', 'Tambah pernyataan lanjut')} action={t('Start it', 'Mulakan')} onClose={() => setDialog(null)} onDone={async () => { const n = await post<Statement>('/statements/' + s.id + '/supplementary'); invalidate('/items/' + s.item_id); navigate('/statements/' + n.id); }}><p>{t('The locked statement stays as it is. The new one refers to it.', 'Pernyataan yang dikunci kekal seperti asal. Yang baharu merujuk kepadanya.')}</p></Confirm>}
    </div>
  );
}
function FieldName({ label, language }: { label: string; language: string }) {
  useT();
  const f = fieldLabel(label);
  return <dt {...(f.ours ? {} : { lang: language })}>{f.text}</dt>;
}
/** The words of a statement, without where they came from. */
export type Text = Pick<Statement, 'language' | 'header'> & { template: Pick<Statement['template'], 'header_fields' | 'opening' | 'closing'>; blocks: (Pick<Block, 'id' | 'type' | 'question' | 'answer' | 'text' | 'speaker_unknown' | 'speaker_confirmed'> & { segment_ids?: string[] })[] };
/** The statement as it will be printed. Also used on the signing screen. */
export function Written({ s, byId, item, heard, listen, play }: { s: Text } & Partial<Omit<Common, 's'>>) {
  return (
    <>
      <dl className="facts">{s.template.header_fields.filter((f) => s.header[f.key]).map((f) => <div key={f.key}><FieldName label={f.label} language={s.language} /><dd>{s.header[f.key]}</dd></div>)}</dl>
      {s.template.opening && <p className="record" lang={s.language}>{s.template.opening}</p>}
      <ol className="blocks">{s.blocks.map((b) => <li key={b.id} className="read-block">{b.type === 'qa' && <p className="record q" lang={s.language}><Signs text={b.question ?? ''} /></p>}<p className="record" lang={s.language}><Signs text={blockText(b)} /></p>{byId && listen && !!b.segment_ids?.length && <Source ids={b.segment_ids} byId={byId} open={(ids) => listen(b.id, ids)} />}{byId && item && b.segment_ids && <SpeakerMark b={{ origin: 'human', ...b, segment_ids: b.segment_ids }} item={item} byId={byId} play={play ?? null} />}{byId && item && b.segment_ids && heard === b.id && <Said ids={b.segment_ids} byId={byId} item={item} />}</li>)}</ol>
      {s.template.closing && <p className="record" lang={s.language}>{s.template.closing}</p>}
    </>
  );
}
function Versions({ s }: { s: Statement }) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const q = useGet<Page<StatementVersion>>(open ? '/statements/' + s.id + '/versions' : null);
  return <details className="again" onToggle={(e) => setOpen(e.currentTarget.open)}><summary>{t('Earlier versions', 'Versi terdahulu')}</summary>{open && <Load q={q}>{(d) => <Table caption={t('Versions', 'Versi')} rows={d.items} rowKey={(v) => String(v.version)} columns={[{ head: t('Version', 'Versi'), main: true, cell: (v) => t('Version ', 'Versi ') + v.version }, { head: t('Saved', 'Disimpan'), cell: (v) => dateTime(v.at) }, { head: t('By', 'Oleh'), cell: (v) => v.author.name }, { head: t('Reason', 'Sebab'), cell: (v) => (v.sent_back ? t('Sent back. ', 'Dikembalikan. ') + sentBackText(v.sent_back) + (v.sent_back.reason ? ' ' + v.sent_back.reason : '') : v.reason ?? '') }, { head: t('Fingerprint', 'Cap jari digital'), cell: (v) => <Hash value={v.sha256.slice(0, 16)} /> }]} />}</Load>}</details>;
}
