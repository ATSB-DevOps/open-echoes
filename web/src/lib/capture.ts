import { say } from './i18n';
import { clock } from './timing';
import type { Capture, EndReason, Missing, MissingReason, SentCapture } from './types';
import type { Gap, Muted, Recording, Stopped } from './vault';
import { exactLength } from './warnings';

// What this device knows about how a recording came about: when it began and ended, who ended it, and where sound is missing.

/** The server takes no more. */
export const MOST = 1000;
const WEEK_MS = 7 * 86_400_000;
export const END: Record<Stopped['why'], EndReason> = { microphone: 'microphone_lost', recorder: 'recorder_stopped', error: 'recorder_error', crashed: 'crashed' };
/** A muted stretch is in the file, as silence. Every other one takes no time there. */
const inFile = (r: MissingReason) => r === 'microphone_muted';

/** Joins neighbours until the server can take the list: those that belong together first, and the closest first. */
export function shorten(list: readonly Missing[], most = MOST): Missing[] {
  const out = [...list];
  while (out.length > most) {
    let best = 0, cost = Infinity;
    for (let i = 0; i + 1 < out.length; i++) {
      const a = out[i]!, b = out[i + 1]!, far = b.start_ms - a.end_ms + (inFile(a.reason) === inFile(b.reason) ? 0 : WEEK_MS);
      if (far < cost) { cost = far; best = i; }
    }
    const a = out[best]!, b = out[best + 1]!;
    out.splice(best, 2, { start_ms: a.start_ms, end_ms: b.end_ms, reason: a.reason === b.reason ? a.reason : 'unknown' });
  }
  return out;
}
/** Every stretch on one line of time: without the pauses, as if nothing were missing. */
export function missingIn(r: Pick<Recording, 'gaps' | 'mutes' | 'duration_ms'>): Missing[] {
  let lost = 0, end = 0;
  const gaps: Missing[] = [];
  for (const g of r.gaps ?? []) {
    const start_ms = Math.max(end, Math.round(g.at_ms) + lost), ms = Math.round(g.ms);
    if (ms < 1) continue;
    end = start_ms + ms; lost += ms;
    gaps.push({ start_ms, end_ms: end, reason: g.reason ?? 'unknown' });
  }
  const total = Math.max(end, Math.round(r.duration_ms) + lost), quiet: Missing[] = [];
  let from = 0;
  for (const m of r.mutes ?? []) {
    let at = Math.max(from, Math.round(m.from));
    const to = Math.min(total, Math.round(m.to ?? total));
    // Where no sound was stored at all there is no silence either.
    for (const g of gaps) { if (g.end_ms <= at || g.start_ms >= to) continue; if (g.start_ms > at) quiet.push({ start_ms: at, end_ms: g.start_ms, reason: 'microphone_muted' }); at = g.end_ms; }
    if (to > at) quiet.push({ start_ms: at, end_ms: to, reason: 'microphone_muted' });
    from = Math.max(from, to);
  }
  return [...gaps, ...quiet].sort((a, b) => a.start_ms - b.start_ms);
}
/** Adds the place in the file, as the server does it. */
export function placed(list: readonly Missing[]): Capture['missing'] {
  let lost = 0;
  return list.map((m) => { const at_ms = m.start_ms - lost; if (!inFile(m.reason)) lost += m.end_ms - m.start_ms; return { ...m, at_ms }; });
}
/** What is sent with a recording. null for one from an earlier version of Echoes about which nothing is known. */
export function captureOf(r: Pick<Recording, 'gaps' | 'mutes' | 'duration_ms' | 'created_at' | 'ended_at' | 'last_at' | 'stopped' | 'paused_ms'>): SentCapture | null {
  const missing = shorten(missingIn(r)), ended = r.ended_at ?? r.stopped?.at ?? r.gaps?.at(-1)?.noticed;
  if (!ended || Number.isNaN(Date.parse(ended))) return null;
  const to = Date.parse(ended), needs = Math.max(r.duration_ms, missing.at(-1)?.end_ms ?? 0) + (r.paused_ms ?? 0), took = to - Date.parse(r.created_at);
  // The clock of the device was set while it recorded. Its later time is taken, and the length that was measured.
  const from = took >= 0 && took <= WEEK_MS && took + 30_000 >= needs ? r.created_at : new Date(to - needs).toISOString();
  return { started_at: from, ended_at: ended, ...(r.stopped ? { ended_by: 'itself' as const, reason: END[r.stopped.why] } : { ended_by: 'person' as const }), missing, ...(r.paused_ms === undefined ? {} : { paused_ms: r.paused_ms }) };
}

/** Why a recording ended although nobody pressed Stop. A newer server may know more reasons. */
export function endText(reason: string | null): string {
  switch (reason as EndReason | null) {
    case 'microphone_lost': return say('The microphone was unplugged, switched off or taken by something else, such as a phone call.', 'Mikrofon dicabut, dimatikan atau digunakan oleh sesuatu yang lain, seperti panggilan telefon.');
    case 'recorder_stopped': return say('The browser ended it.', 'Pelayar menamatkannya.');
    case 'recorder_error': return say('An error in the browser ended it.', 'Ralat dalam pelayar menamatkannya.');
    case 'storage_failed': return say('The device could not store any more sound.', 'Peranti tidak dapat menyimpan bunyi lagi.');
    case 'crashed': return say('The page was closed, or the browser or the device stopped.', 'Halaman ditutup, atau pelayar atau peranti terhenti.');
    case 'device_asleep': return say('The device went to sleep.', 'Peranti memasuki mod tidur.');
    case 'power_lost': return say('The device lost its power.', 'Peranti terputus kuasa.');
    default: return say('The reason is not known.', 'Sebabnya tidak diketahui.');
  }
}
const because = (reason: string) => ({
  storing_behind: say(' The device could not keep up.', ' Peranti tidak sempat memprosesnya.'), device_asleep: say(' The device was asleep.', ' Peranti dalam mod tidur.'), crashed: say(' The browser or the device had stopped.', ' Pelayar atau peranti telah terhenti.'),
}[reason] ?? '');
type Place = Pick<Capture['missing'][number], 'start_ms' | 'end_ms' | 'at_ms' | 'reason'>;
/**
 * One stretch, with its place in the recording as it can be heard. A device notices late that sound is missing, and cannot tell one hole from many
 * short ones: so the place is where it was noticed. `before` holds the stretches before this one; what is missing now was lost after the last of them.
 */
export function missingText(m: Place, hours = false, before: readonly Place[] = []): string {
  const long = exactLength(m.end_ms - m.start_ms), at = clock(m.at_ms, hours);
  return m.reason === 'microphone_muted' ? say('The microphone was off for ' + long + ' from ' + at + '. The recording is silent there.', 'Mikrofon dimatikan selama ' + long + ' dari ' + at + '. Rakaman senyap di situ.')
    : say('About ' + long + ' of sound is missing. This was noticed at ' + at + '.', 'Kira-kira ' + long + ' bunyi hilang. Ini dikesan pada ' + at + '.') + because(m.reason) + spread(m, at, before.findLast((x) => !inFile(x.reason)), hours);
}
function spread(m: Place, at: string, last: Place | undefined, hours: boolean): string {
  const from = last && last.at_ms < m.at_ms ? clock(last.at_ms, hours) : at;
  return from === at ? say(' It can be missing in short pieces, spread over the time before that.', ' Ia mungkin hilang sedikit demi sedikit dalam tempoh sebelum itu.')
    : say(' It can be missing in short pieces, spread between ' + from + ' and ' + at + '.', ' Ia mungkin hilang sedikit demi sedikit antara ' + from + ' dan ' + at + '.');
}
/** The same for the gap that was noticed last on this device. */
export function gapText(gaps: readonly Gap[]): string {
  const list = gaps.map((g) => ({ start_ms: 0, end_ms: g.ms, at_ms: g.at_ms, reason: g.reason ?? 'unknown' as const }));
  return list.length ? missingText(list.at(-1)!, false, list.slice(0, -1)) : '';
}
export type { Muted };

export interface DeviceMark { key: string; text: string; ms: number | null }
/**
 * Where in the transcript each remark belongs: under the last passage that began before that place. 0 is before the first passage,
 * n under the passage number n.
 */
export function marksFor(c: Capture | null | undefined, segments: readonly { start_ms: number | null }[], hours: boolean): ReadonlyMap<number, DeviceMark[]> {
  const out = new Map<number, DeviceMark[]>();
  if (!c || !segments.length) return out;
  const put = (at: number, m: DeviceMark) => out.set(at, [...(out.get(at) ?? []), m]);
  for (const [n, m] of c.missing.entries()) put(segments.findLastIndex((s) => s.start_ms !== null && s.start_ms < m.at_ms) + 1, { key: 'm' + m.start_ms, text: missingText(m, hours, c.missing.slice(0, n)), ms: m.at_ms });
  if (c.ended_by === 'itself') put(segments.length, { key: 'end', text: say('The recording ended by itself here. ', 'Rakaman terhenti sendiri di sini. ') + endText(c.reason), ms: null });
  return out;
}
