/**
 * Whether somebody who reads the printed statement would see a signature in this picture. The server refuses the same
 * pictures by the same rule (contract, "The picture of a signature"), but by then the person has often gone.
 */
const FAINT = 205, CONTRAST = 50, FEWEST_DARK = 30, SHORTEST_STROKE = 12;
/** The most bytes and the longest side that the server takes. */
export const MOST_BYTES = 1024 * 1024, LONGEST_SIDE = 4096;

export function canBeSeen(rgba: ArrayLike<number>, width: number): boolean {
  const n = Math.floor(rgba.length / 4), height = width > 0 ? Math.floor(n / width) : 0;
  if (!height || height * width !== n) return false;
  const light = new Uint8Array(n), levels = new Uint32Array(256);
  for (let i = 0; i < n; i++) {
    const at = i * 4, a = rgba[at + 3]!, grey = Math.floor((299 * rgba[at]! + 587 * rgba[at + 1]! + 114 * rgba[at + 2]!) / 1000);
    levels[(light[i] = Math.floor((grey * a + 255 * (255 - a)) / 255))]!++;
  }
  // The ground is the brightness that only one pixel in a hundred exceeds. A photographed print lies on grey paper.
  let ground = 255;
  for (let above = 0; ground >= 0; ground--) { above += levels[ground]!; if (above * 100 > n) break; }
  const dark = Math.min(Math.max(0, ground - CONTRAST), FAINT), columns = new Uint8Array(width);
  let count = 0, rows = 0;
  for (let y = 0; y < height; y++) {
    let any = 0;
    for (let x = 0; x < width; x++) if (light[y * width + x]! < dark) { any = columns[x] = 1; count++; }
    rows += any;
  }
  return count >= FEWEST_DARK && Math.max(rows, columns.reduce((a, b) => a + b, 0)) >= Math.max(SHORTEST_STROKE, Math.floor(Math.max(width, height) / 40));
}
