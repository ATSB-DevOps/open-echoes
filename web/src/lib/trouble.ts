import type { RecorderSnap } from './recorder';

export type Trouble = 'finish' | 'storage' | 'stalled' | 'muted' | 'quiet' | 'gap' | 'stopped';
/** What has to be said about the recording now. The worst of what is going on, and beside it one that stopped by itself. */
export function troubles(r: RecorderSnap): Trouble[] {
  const live = ['recording', 'paused', 'saving'].includes(r.state);
  const now: Trouble | false = live && (r.problem === 'finish' || r.problem === 'storage' ? r.problem : r.stalled ? 'stalled' : r.muted ? 'muted' : r.quiet ? 'quiet' : false);
  return [...(now ? [now] : r.gaps.length > r.gapsSeen ? ['gap' as const] : []), ...(r.stopped ? ['stopped' as const] : [])];
}
/** Sound is being lost, or was: this is worth disturbing somebody. */
export const isGrave = (t: Trouble) => t !== 'quiet';
