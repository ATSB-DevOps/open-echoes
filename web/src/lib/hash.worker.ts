import { sha256 } from '@noble/hashes/sha2.js';
import { bytesToHex } from '@noble/hashes/utils.js';

// WebCrypto can only hash a whole buffer at once. Recordings can be gigabytes, so this gets the file in pieces, and null at the end.
const h = sha256.create();
self.onmessage = (e: MessageEvent<ArrayBuffer | null>) => {
  try {
    if (!e.data) { self.postMessage({ hash: bytesToHex(h.digest()) }); return; }
    h.update(new Uint8Array(e.data));    self.postMessage({});
  } catch (err) {
    self.postMessage({ error: String(err) });
  }
};
