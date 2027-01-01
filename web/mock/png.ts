// Reads the plain PNG pictures that a browser makes, so that the mock can look at a signature as the server does.
import { inflateSync } from 'node:zlib';
import { canBeSeen, LONGEST_SIDE, MOST_BYTES } from '../src/lib/visible.ts';

/** RGBA and the width, or null when this is no PNG of 8 bits for each colour. */
export function pixels(data: Buffer): { rgba: Uint8Array; width: number } | null {
  if (data.length < 57 || data.toString('latin1', 1, 4) !== 'PNG' || data[24] !== 8 || (data[25] !== 6 && data[25] !== 2)) return null;
  const width = data.readUInt32BE(16), height = data.readUInt32BE(20), n = data[25] === 6 ? 4 : 3, row = width * n, parts: Buffer[] = [];
  if (Math.max(width, height) > LONGEST_SIDE) return null;
  for (let at = 8; at + 8 <= data.length;) { const size = data.readUInt32BE(at); if (data.toString('latin1', at + 4, at + 8) === 'IDAT') parts.push(data.subarray(at + 8, at + 8 + size)); at += size + 12; }
  let raw; try { raw = inflateSync(Buffer.concat(parts)); } catch { return null; }
  if (raw.length !== (row + 1) * height) return null;
  const out = new Uint8Array(row * height), rgba = new Uint8Array(width * height * 4).fill(255);
  for (let y = 0; y < height; y++) for (let x = 0; x < row; x++) {
    const a = x >= n ? out[y * row + x - n]! : 0, b = y ? out[(y - 1) * row + x]! : 0, c = x >= n && y ? out[(y - 1) * row + x - n]! : 0, how = raw[y * (row + 1)];
    const p = a + b - c, pa = Math.abs(p - a), pb = Math.abs(p - b), pc = Math.abs(p - c);
    out[y * row + x] = raw[y * (row + 1) + 1 + x]! + (how === 1 ? a : how === 2 ? b : how === 3 ? (a + b) >> 1 : how === 4 ? (pa <= pb && pa <= pc ? a : pb <= pc ? b : c) : 0);
  }
  for (let i = 0; i < width * height; i++) rgba.set(out.subarray(i * n, i * n + n), i * 4);
  return { rgba, width };
}
/** The code with which the server refuses the picture, or null. */
export function wrongPicture(base64: string): 'signature_unreadable' | 'signature_not_visible' | null {
  const data = Buffer.from(base64, 'base64'), p = data.length <= MOST_BYTES ? pixels(data) : null;
  return !p ? 'signature_unreadable' : canBeSeen(p.rgba, p.width) ? null : 'signature_not_visible';
}
