import type { Gap, Recording } from './vault';

// The last sign of life of a recording. While storage refuses the sound, the device still knows that it was recording, and until when. After a
// crash or a reload that is all that is left of what was only in memory. It is kept apart from the sound, because that storage is the one that fails.

export interface Life { at: string; /** How long it had recorded by then, without the pauses. */ passed: number; paused: number; /** The sound was not being stored at that moment. */ failing: boolean }
const KEY = 'echoes.alive.';
/** What a crash costs anyway: a piece that was under way. */
const USUAL_MS = 3000, LEAST_MS = 500;

export const noteLife = (id: string, l: Life) => { try { localStorage.setItem(KEY + id, JSON.stringify(l)); } catch { /* then only the stored sound tells how long it was */ } };
export const dropLife = (id: string) => { try { localStorage.removeItem(KEY + id); } catch { /* nothing was kept */ } };
export function readLife(id: string): Life | null {
  try {
    const l = JSON.parse(localStorage.getItem(KEY + id) ?? 'null') as Life | null;
    return l && Number.isFinite(l.passed) && Number.isFinite(l.paused) && !Number.isNaN(Date.parse(l.at)) ? l : null;
  } catch { return null; }
}
/** The stretch between the last stored piece and the last sign of life, or null when nothing speaks for one. */
export function lostAtEnd(r: Pick<Recording, 'gaps' | 'duration_ms'>, l: Life | null): Gap | null {
  if (!l) return null;
  const ms = Math.round(l.passed - (r.gaps ?? []).reduce((n, g) => n + g.ms, 0) - r.duration_ms);
  return ms >= (l.failing ? LEAST_MS : USUAL_MS) ? { at_ms: Math.round(r.duration_ms), ms, noticed: l.at, reason: 'storing_behind' } : null;
}
