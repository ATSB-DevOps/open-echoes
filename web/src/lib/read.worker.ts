import { readPieces } from './vault';

self.onmessage = (e: MessageEvent<Parameters<typeof readPieces>>) => {
  readPieces(...e.data).then((r) => self.postMessage(r, { transfer: [r.data] }), (err: unknown) => self.postMessage(err instanceof Error ? err.message : String(err)));
};
