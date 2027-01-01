import { hold, type Hold } from './held';
import { newId } from './id';
import { isAnother } from './owner';
import { dropLife, noteLife } from './life';
import { SoundLength } from './sound';
import { addChunk, canKeep, closeRecording, createRecording, dropBegun, noteGaps, noteMutes, noteSeen, recover, unseenStop, type Gap, type Muted, type Stopped } from './vault';
import { Clock, Watch, less } from './watch';

export type RecorderState = 'idle' | 'starting' | 'recording' | 'paused' | 'saving' | 'done';
export type RecorderProblem = 'denied' | 'no_device' | 'busy' | 'gone' | 'aborted' | 'held' | 'storage' | 'finish' | 'unsupported' | 'insecure';
export interface RecorderSnap {
  state: RecorderState; id: string | null; channels: number; problem: RecorderProblem | null;
  /** The sound that is safely on this device. The only length that is ever shown or stored. */
  saved_ms: number;
  /** The microphone has not answered for a while. */
  slow: boolean;
  /** Since when no sound is being stored, although it should be. */
  stalled: string | null;
  /** Since when the microphone is switched off or taken by something else. */
  muted: string | null;
  /** Nothing but silence for some seconds. */
  quiet: boolean;
  /** Stretches that are missing, and how many of them somebody has acknowledged. */
  gaps: readonly Gap[]; gapsSeen: number;
  /** It ended without anybody pressing Stop. Stays until somebody acknowledges it, also after the recording itself is gone from here. */
  stopped: (Stopped & { id: string; owner: string; kept_ms: number }) | null;
}
const FRESH: RecorderSnap = { state: 'idle', id: null, channels: 1, problem: null, saved_ms: 0, slow: false, stalled: null, muted: null, quiet: false, gaps: [], gapsSeen: 0, stopped: null };

/** The most that a crash can cost, together with the moment it takes to store a piece. */
const CHUNK_MS = 1000;
const SLOW_MS = 5000, QUIET_MS = 8000;
const TYPES = ['audio/webm;codecs=opus', 'audio/mp4', 'audio/ogg;codecs=opus'];
export const recordingType = () => (typeof MediaRecorder === 'undefined' ? null : TYPES.find((t) => MediaRecorder.isTypeSupported(t)) ?? null);

/** Why the microphone could not be opened. Each has its own remedy. */
export function microphoneProblem(e: unknown): RecorderProblem {
  const name = e instanceof DOMException ? e.name : '';
  return name === 'NotAllowedError' || name === 'SecurityError' ? 'denied' : name === 'NotFoundError' ? 'no_device' : name === 'NotReadableError' ? 'busy' : name === 'OverconstrainedError' || (e as { name?: string } | null)?.name === 'OverconstrainedError' ? 'gone' : 'aborted';
}
/** Loudness, 0 to 1 on a decibel scale from -60 to 0. */
function loudness(a: AnalyserNode, into: Float32Array<ArrayBuffer>): number {
  a.getFloatTimeDomainData(into);
  let top = 0;
  for (const v of into) top = Math.max(top, Math.abs(v));
  return top < 0.001 ? 0 : Math.min(1, 1 + (20 * Math.log10(top)) / 60);
}

/** One recording at a time. Lives outside React so that moving between pages does not stop it. */
class Recorder {
  private snap = FRESH;
  private subs = new Set<() => void>();
  /** Goes up with every start and every cancel, so that a microphone that opens too late is let go again. */
  private attempt = 0;
  private rec: MediaRecorder | null = null;
  private stream: MediaStream | null = null;
  private audio: AudioContext | null = null;
  /** One for the meter, which looks often, and one that hears everything between two looks of a slow timer. */
  private meter: AnalyserNode | null = null;
  private ear: AnalyserNode | null = null;
  private small = new Float32Array(1024);
  private large = new Float32Array(32768);
  private reading: Promise<void> = Promise.resolve();
  private queue: Promise<void> = Promise.resolve();
  private unsaved: { n: number; blob: Blob; at: number }[] = [];
  private n = 0;
  private clock = new Clock();
  private watch = new Watch();
  private sound = new SoundLength();
  private piece = 0;
  private before = 0;
  private since: number | null = null;
  /** Pauses that are over, and since when the present one lasts. The time between start and end says nothing without them. */
  private rested = 0;
  private restsSince: number | null = null;
  private heard = 0;
  private told = 0;
  private tick = 0;
  private slowly = 0;
  private late = 0;
  private finishing = false;
  private ended: Stopped | null = null;
  private endedAt = '';
  private mutes: Muted[] = [];
  private lock: WakeLockSentinel | null = null;
  private held: Hold | null = null;
  /** Whose recording this is. It stays theirs to the end, also when somebody else signs in meanwhile. */
  private owner = '';
  private last: { owner: string; deviceId: string | undefined } | null = null;

  subscribe = (f: () => void) => { this.subs.add(f); return () => { this.subs.delete(f); }; };
  get = () => this.snap;
  private set(change: Partial<RecorderSnap>) { this.snap = { ...this.snap, ...change }; this.subs.forEach((f) => f()); }
  /** How long it should have recorded by now, without the pauses. */
  private passed() { return this.before + (this.since === null ? 0 : this.clock.now() - this.since); }
  private paused() { return Math.round(this.rested + (this.restsSince === null ? 0 : this.clock.now() - this.restsSince)); }
  private goOn() { this.rested = this.paused(); this.restsSince = null; }
  get active() { return ['starting', 'recording', 'paused', 'saving'].includes(this.snap.state); }

  async start(owner: string, deviceId?: string) {
    if (this.active) return;
    this.last = { owner, deviceId };
    const fail = (problem: RecorderProblem) => { this.release(); this.set({ state: 'idle', slow: false, problem }); };
    if (!window.isSecureContext) { fail('insecure'); return; }
    const mime = recordingType();
    if (!mime || !navigator.mediaDevices || !navigator.locks) { fail('unsupported'); return; }
    const mine = ++this.attempt, over = () => mine !== this.attempt;
    this.set({ ...FRESH, state: 'starting', stopped: this.snap.stopped });
    this.slowly = window.setTimeout(() => { if (!over() && this.snap.state === 'starting') this.set({ slow: true }); }, SLOW_MS);
    let stream: MediaStream;
    try {
      // The recording is evidence: leave the sound alone rather than let the browser clean it.
      stream = await navigator.mediaDevices.getUserMedia({
        audio: { ...(deviceId ? { deviceId: { exact: deviceId } } : {}), channelCount: { ideal: 2 }, echoCancellation: false, noiseSuppression: false, autoGainControl: false },
      });
    } catch (e) { if (!over()) fail(microphoneProblem(e)); return; }
    if (over()) { stream.getTracks().forEach((t) => t.stop()); return; }
    this.stream = stream;
    const id = newId();
    /** The step that depends on the storage of this device is under way. */
    let stored = false;
    try {
      void navigator.storage?.persist?.();
      // Held before it exists, so that no other tab ever finds it unattended. Without that hold another tab could send or delete it while it runs.
      const held = await hold(id).catch(() => null);
      if (over()) { held?.release(); return; }
      if (!held) { fail('held'); return; }
      this.held = held;
      this.owner = owner;
      stored = true;
      await createRecording(owner, mime.split(';')[0]!, id);
      stored = false;
      if (over()) { await dropBegun(owner, id); return; }
      this.n = 0; this.before = 0; this.since = null; this.unsaved = []; this.reading = this.queue = Promise.resolve();
      this.clock = new Clock(); this.watch = new Watch(); this.sound = new SoundLength(); this.piece = 0; this.ended = null; this.finishing = false; this.mutes = []; this.endedAt = ''; this.rested = 0; this.restsSince = null;
      this.audio = new AudioContext();
      this.meter = this.audio.createAnalyser(); this.meter.fftSize = this.small.length;
      this.ear = this.audio.createAnalyser(); this.ear.fftSize = this.large.length;
      const source = this.audio.createMediaStreamSource(stream);
      source.connect(this.meter); source.connect(this.ear);
      const rec = new MediaRecorder(stream, { mimeType: mime, audioBitsPerSecond: 96_000 });
      this.rec = rec;
      rec.ondataavailable = (e) => { if (e.data.size && this.rec === rec) this.save(id, e.data); };
      rec.onerror = () => this.halt('error');
      // Pressing Stop leads here as well; then the state says so already.
      const track = stream.getAudioTracks()[0];
      rec.onstop = () => { if (this.rec !== rec) return; this.halt(track?.readyState === 'ended' ? 'microphone' : 'recorder'); void this.finish(id); };
      track?.addEventListener('ended', () => { if (this.rec === rec) this.halt('microphone'); });
      track?.addEventListener('mute', () => { if (this.rec === rec) this.mute(true); });
      track?.addEventListener('unmute', () => { if (this.rec === rec) this.mute(false); });
      rec.start(CHUNK_MS);
      this.since = this.heard = this.clock.now();
      this.tick = window.setInterval(this.look, 250);
      clearTimeout(this.slowly);
      this.set({ state: 'recording', id, slow: false, channels: track?.getSettings().channelCount ?? 1 });
      if (track?.muted) this.mute(true);
      void this.keepAwake();
      window.addEventListener('beforeunload', this.warn);
      document.addEventListener('visibilitychange', this.shown);
      if (track?.readyState === 'ended') this.halt('microphone');
    } catch {
      if (over()) return;
      fail(stored ? 'storage' : 'aborted');
      dropBegun(owner, id).catch(() => { /* there is no sound in it; it is passed over */ });
    }
  }
  /** Gives up waiting for the microphone. If it opens after all, it is closed at once. */
  cancel() {
    if (this.snap.state !== 'starting') return;
    this.attempt++;
    this.release();
    this.set({ state: 'idle', slow: false });
  }
  private warn = (e: BeforeUnloadEvent) => { this.alive(true); e.preventDefault(); };
  /** Leaves word of how far it got while the sound is not stored, for when nobody can ask this page any more. */
  private alive(now = false) {
    const { id, problem, stalled, saved_ms, gaps } = this.snap, passed = this.passed(), at = Date.now();
    if (!id || !this.rec) return;
    const failing = problem === 'storage' || !!stalled;
    if (!now && ((!failing && passed - gaps.reduce((n, g) => n + g.ms, 0) - saved_ms < 1500) || Math.abs(at - this.told) < 900)) return;
    this.told = at;
    noteLife(id, { at: new Date(at).toISOString(), passed: Math.round(passed), paused: this.paused(), failing });
  }
  private shown = () => { if (document.visibilityState === 'visible') { void this.keepAwake(); this.look(); } };
  private async keepAwake() { try { this.lock = await navigator.wakeLock.request('screen'); } catch { /* not every browser can keep the screen on */ } }

  /** Said while it lasts, and kept with the recording: afterwards nobody could tell this silence from a witness who said nothing. */
  private mute(on: boolean) {
    const { state, id } = this.snap, open = this.mutes.at(-1)?.to === null, at = Math.round(this.passed());
    if (!id || (state !== 'recording' && state !== 'paused') || on === open) return;
    this.mutes = on ? [...this.mutes, { from: at, to: null }] : [...this.mutes.slice(0, -1), { from: this.mutes.at(-1)!.from, to: at }];
    this.set({ muted: on ? new Date().toISOString() : null });
    noteMutes(this.owner, id, this.mutes).catch(() => { /* written once more when it is closed */ });
  }
  /** Several times a second, and with every piece, because a hidden tab gets its timers late. */
  private look = () => {
    if (this.snap.state !== 'recording' || !this.snap.id) return;
    const now = this.clock.now(), w = this.watch.look(now, this.passed(), this.sound.ms, this.snap.saved_ms, this.clock.slept);
    if (w.gap) this.gap(w.gap);
    if (w.back) this.note(less(this.snap.gaps, w.back));
    if (this.ear && this.audio?.state === 'running') { if (loudness(this.ear, this.large) > 0.15) this.heard = now; } else this.heard = now;
    const stalled = w.stalled ? this.snap.stalled ?? new Date(Date.now() - 1000 * Math.round((this.passed() - this.snap.saved_ms) / 1000)).toISOString() : null, quiet = now - this.heard > QUIET_MS;
    if (stalled !== this.snap.stalled || quiet !== this.snap.quiet) this.set({ stalled, quiet });
    this.alive();
  };
  private gap(g: Pick<Gap, 'ms' | 'at_ms' | 'reason'>) {
    this.note([...this.snap.gaps, { ...g, at_ms: Math.round(g.at_ms), ms: Math.round(g.ms), noticed: new Date().toISOString() }]);
  }
  private note(gaps: readonly Gap[]) {
    // One that was seen and came after all is no longer counted, or the next one would pass for seen.
    this.set({ gaps, gapsSeen: Math.min(this.snap.gapsSeen, gaps.length) });
    noteGaps(this.owner, this.snap.id!, gaps).catch(() => { /* written once more when it is closed */ });
  }

  private save(id: string, blob: Blob) {
    const now = this.passed(), since = now - this.piece;
    this.piece = now;
    this.reading = this.reading.then(async () => {
      this.sound.add(new Uint8Array(await blob.arrayBuffer().catch(() => new ArrayBuffer(0))), since);
      this.unsaved.push({ n: this.n++, blob, at: this.sound.ms });
      this.queue = this.queue.then(() => this.flush(id));
      this.look();
    });
  }
  /** Chunks stay in memory until storage confirms them, in order. A full disk is reported, and tried again with the next chunk. */
  private async flush(id: string) {
    while (this.unsaved.length) {
      const c = this.unsaved[0]!;
      try { await addChunk(this.owner, id, c.n, c.blob, Math.round(c.at), this.paused()); } catch { this.set({ problem: 'storage' }); return; }
      this.unsaved.shift();
      this.set({ saved_ms: c.at, problem: null });
    }
  }
  pause() {
    if (this.snap.state !== 'recording' || this.rec?.state !== 'recording') return;
    this.alive(true);
    this.rec.requestData();
    this.rec.pause();
    this.before = this.passed(); this.since = null; this.restsSince = this.clock.now();
    this.set({ state: 'paused', stalled: null, quiet: false });
  }
  resume() {
    if (this.snap.state !== 'paused' || this.rec?.state !== 'paused') return;
    this.rec.resume();
    this.goOn();
    this.since = this.heard = this.clock.now();
    this.set({ state: 'recording' });
  }
  stop() { this.halt(null); }
  /** Ends it. `why` is given when nobody asked for it. */
  private halt(why: Stopped['why'] | null) {
    const { rec, snap: { id } } = this;
    if (!rec || !id || (this.snap.state !== 'recording' && this.snap.state !== 'paused')) return;
    this.mute(false);
    this.goOn();
    this.endedAt = new Date().toISOString();
    if (why) this.ended = { why, at: this.endedAt, seen: false };
    this.before = this.passed(); this.since = null;
    this.alive(true);
    this.set({ state: 'saving', stalled: null, quiet: false, muted: null });
    // A recorder that has died may never say that it stopped. What came until then is closed all the same.
    this.late = window.setTimeout(() => void this.finish(id), rec.state === 'inactive' ? 1000 : 5000);
    if (rec.state !== 'inactive') try { rec.stop(); } catch { /* the timer closes it */ }
  }
  private async finish(id: string) {
    if (this.finishing || this.snap.state !== 'saving' || this.snap.id !== id) return;
    this.finishing = true;
    clearTimeout(this.late);
    try {
      await this.reading;
      await this.queue;
      await this.flush(id);
      // Not marked ready while a chunk is only in memory: the page keeps warning, and "Try again" calls this once more.
      if (this.unsaved.length) return;
      const rest = this.watch.end(this.before, this.snap.saved_ms);
      const gaps = rest < 0 ? less(this.snap.gaps, -rest) : rest ? [...this.snap.gaps, { at_ms: Math.round(this.snap.saved_ms), ms: Math.round(rest), noticed: new Date().toISOString(), reason: this.watch.cause(rest) }] : this.snap.gaps;
      await closeRecording(this.owner, id, gaps, this.ended, { ended_at: this.endedAt, mutes: this.mutes, paused_ms: this.paused() });
      this.release();
      this.set({ state: 'done', problem: null, gaps, gapsSeen: Math.min(this.snap.gapsSeen, gaps.filter((g) => this.snap.gaps.some((x) => x.noticed === g.noticed && x.at_ms === g.at_ms)).length), stopped: this.ended ? { ...this.ended, id, owner: this.owner, kept_ms: this.snap.saved_ms } : this.snap.stopped });
    } catch { this.set({ problem: 'finish' }); } finally { this.finishing = false; }
  }
  /** Stops, and resolves once all of it is safely on the device. Rejects when the device refuses to store the end of it. */
  keep(): Promise<void> {
    return new Promise((resolve, reject) => {
      // There is no sound yet that could be kept.
      this.cancel();
      const look = () => {
        if (this.active && !(this.snap.state === 'saving' && this.snap.problem)) return false;
        if (this.active) reject(new DOMException('Not stored', 'QuotaExceededError')); else resolve();
        return true;
      };
      if (this.snap.state === 'saving' && this.snap.problem) { this.set({ problem: null }); this.retry(); } else this.stop();
      if (look()) return;
      const off = this.subscribe(() => { if (look()) off(); });
    });
  }
  /** Keeps what there is and begins a new recording with the same microphone. */
  async again(owner: string) {
    try { await this.keep(); } catch { return; }
    const { stopped } = this.snap;
    this.set({ stopped: null }); this.reset();
    // The page stays, so this is stored while the next one begins.
    if (stopped) noteSeen(stopped.owner, stopped.id).catch(() => { /* it is said once more after a reload */ });
    await this.start(owner, this.last?.owner === owner ? this.last.deviceId : undefined);
  }
  retry() { if (this.snap.state === 'saving' && this.snap.id) void this.finish(this.snap.id); }
  /** Somebody has read that it stopped by itself, or that a stretch is missing. */
  async seen() {
    const { stopped, gaps } = this.snap;
    // The notice goes when that is stored, so that a page closed at once does not bring it back.
    if (stopped) await noteSeen(stopped.owner, stopped.id).catch(() => { /* it is said once more after a reload */ });
    this.set({ gapsSeen: this.snap.gaps.filter((g) => gaps.some((x) => x.noticed === g.noticed && x.at_ms === g.at_ms)).length, ...(this.snap.stopped?.id === stopped?.id ? { stopped: null } : {}) });
  }
  /** After a reload, a crash or a new sign-in: a recording that stopped by itself is still announced to the person it belongs to. */
  async recall(owner: string) {
    if (canKeep()) await recover(owner).catch(() => { /* the list of what is on this device says so */ });
    const stopped = await unseenStop(owner).catch(() => null);
    // Somebody else may have signed in while this was being looked up.
    if (stopped && !isAnother(owner) && !this.snap.stopped && !this.active) this.set({ stopped });
  }
  private release() {
    if (this.snap.id) dropLife(this.snap.id);
    clearInterval(this.tick); clearTimeout(this.slowly); clearTimeout(this.late);
    this.stream?.getTracks().forEach((t) => t.stop());
    this.audio?.close().catch(() => {});
    void this.lock?.release();
    this.held?.release();
    this.held = null; this.rec = null; this.stream = null; this.audio = null; this.meter = null; this.ear = null; this.lock = null;
    window.removeEventListener('beforeunload', this.warn);
    document.removeEventListener('visibilitychange', this.shown);
  }
  /** Ready for the next one. What nobody has acknowledged yet stays, unless another person comes to this device. */
  reset(leave = false) { if (!this.active) this.set({ ...FRESH, stopped: leave ? null : this.snap.stopped }); }
  /** Loudness now, for the meter. */
  level(): number { return this.meter && this.snap.state === 'recording' ? loudness(this.meter, this.small) : 0; }
}
export const recorder = new Recorder();
