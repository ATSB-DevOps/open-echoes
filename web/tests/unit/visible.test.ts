import { describe, expect, it } from 'vitest';
import { wrongPicture } from '../../mock/png';
import { canBeSeen } from '../../src/lib/visible';
import { INK } from '../browser/steps';

type Dot = readonly [number, number, number, number];
const WHITE: Dot = [255, 255, 255, 255], CLEAR: Dot = [0, 0, 0, 0], PEN: Dot = [16, 32, 77, 255];
const picture = (w: number, h: number, color: (x: number, y: number) => Dot) => { const out = new Uint8Array(w * h * 4); for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) out.set(color(x, y), (y * w + x) * 4); return canBeSeen(out, w); };
const stroke = (ink: Dot, ground: Dot) => picture(600, 200, (x, y) => (x >= 100 && x < 400 && Math.abs(y - Math.floor(x / 3)) < 2 ? ink : ground));

// The same pictures as in the test of the server (picture.rs), so that page and server cannot drift apart unnoticed.
describe('a signature that a reader would see', () => {
  it('is a stroke on white, on nothing, or on grey paper', () => { for (const [i, g] of [[PEN, WHITE], [PEN, CLEAR], [[90, 90, 90, 255], [170, 165, 160, 255]]] as const) expect(stroke(i, g), String(i) + ' on ' + String(g)).toBe(true); });
  it('is not an empty, a faint or a full picture', () => { for (const [i, g] of [[WHITE, WHITE], [WHITE, CLEAR], [[240, 240, 240, 255], WHITE], [[0, 0, 0, 8], WHITE], [PEN, PEN], [WHITE, PEN]] as const) expect(stroke(i, g), String(i) + ' on ' + String(g)).toBe(false); });
  it('is not a dot or two', () => {
    expect(picture(600, 200, (x, y) => (Math.abs(y - 100) < 5 && (Math.abs(x - 50) < 4 || Math.abs(x - 500) < 4) ? PEN : WHITE))).toBe(false); expect(picture(1, 1, () => PEN)).toBe(false);
    expect(canBeSeen([], 0)).toBe(false); expect(canBeSeen([0, 0, 0, 255], 3)).toBe(false);
  });
  it('is told by the mock server with the codes of the real one', () => { expect(wrongPicture(INK)).toBeNull(); expect(wrongPicture('')).toBe('signature_unreadable'); expect(wrongPicture('aGVsbG8=')).toBe('signature_unreadable'); expect(wrongPicture('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==')).toBe('signature_not_visible'); });
});
