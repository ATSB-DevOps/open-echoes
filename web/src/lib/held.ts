// One recording, one user of it. The tab that records holds a Web Lock from before the recording exists until it is
// finished, and the tab that sends or deletes it holds the same lock. The browser lets go when a tab closes or crashes.
const name = (id: string) => 'echoes-recording-' + id;

export interface Hold { release: () => void }
/** Takes hold of a recording, or gives null when another tab, or another task in this one, has it. */
export function hold(id: string, patience = 1000): Promise<Hold | null> {
  return new Promise((resolve, reject) => {
    navigator.locks.request(name(id), { signal: AbortSignal.timeout(patience) }, () => new Promise<void>((release) => resolve({ release }))).catch((e: unknown) => {
      if (e instanceof DOMException && (e.name === 'TimeoutError' || e.name === 'AbortError')) resolve(null); else reject(e instanceof Error ? e : new Error(String(e)));
    });
  });
}
/** Those among these recordings that someone is recording, sending or deleting now. */
export async function heldNow(ids: readonly string[]): Promise<Set<string>> {
  const all = new Set((await navigator.locks.query()).held?.map((l) => l.name));
  return new Set(ids.filter((id) => all.has(name(id))));
}
/** Calls back once nobody holds it any more. */
export function whenFree(id: string, then: () => void): () => void {
  const stop = new AbortController();
  navigator.locks.request(name(id), { mode: 'shared', signal: stop.signal }, then).catch(() => { /* no longer waiting */ });
  return () => stop.abort();
}
