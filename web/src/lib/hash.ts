/** Something to send that is read piece by piece: a recording of hours never has to be in memory as a whole. */
export interface Source { size: number; read: (from: number, to: number) => Promise<ArrayBuffer> }
export const fromFile = (f: Blob): Source => ({ size: f.size, read: (from, to) => f.slice(from, to).arrayBuffer() });
const fromBuffer = (b: ArrayBuffer): Source => ({ size: b.byteLength, read: (from, to) => Promise.resolve(b.slice(from, to)) });
const STEP = 4 * 1024 * 1024;

/** SHA-256 of a file, worked out off the main thread so the page stays responsive. */
export function hashFile(file: Blob | ArrayBuffer | Source, onProgress: (part: number) => void = () => {}, signal?: AbortSignal): Promise<string> {
  const src = file instanceof Blob ? fromFile(file) : file instanceof ArrayBuffer ? fromBuffer(file) : file;
  return new Promise((resolve, reject) => {
    const w = new Worker(new URL('./hash.worker.ts', import.meta.url), { type: 'module' });
    let at = 0;
    const end = (f: () => void) => { w.terminate(); signal?.removeEventListener('abort', stop); f(); };
    const stop = () => end(() => reject(new DOMException('Stopped', 'AbortError')));
    // One piece at a time: the next is read when the worker is done with the last.
    const next = async () => {
      if (at >= src.size) { w.postMessage(null); return; }
      const to = Math.min(src.size, at + STEP), piece = await src.read(at, to);
      at = to;
      w.postMessage(piece, [piece]);
    };
    const go = () => { next().catch((e: unknown) => end(() => reject(e instanceof Error ? e : new Error(String(e))))); };
    w.onmessage = (e: MessageEvent<{ hash?: string; error?: string }>) => {
      const m = e.data;
      if (m.hash) end(() => resolve(m.hash!)); else if (m.error) end(() => reject(new Error(m.error))); else { onProgress(at / src.size); go(); }
    };
    w.onerror = () => end(() => reject(new Error('The file could not be read.')));
    if (signal?.aborted) { stop(); return; }
    signal?.addEventListener('abort', stop);
    go();
  });
}
