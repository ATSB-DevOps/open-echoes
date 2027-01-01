// How much sound is in the pieces a recorder gave. The clock on the wall cannot say: it goes on when the recorder stands still.

const text = (b: Uint8Array, at: number) => String.fromCharCode(b[at]!, b[at + 1]!, b[at + 2]!, b[at + 3]!);
const u32 = (b: Uint8Array, at: number) => ((b[at]! << 24) >>> 0) + (b[at + 1]! << 16) + (b[at + 2]! << 8) + b[at + 3]!;

/** Milliseconds in one Opus packet, from its first two bytes (RFC 6716, section 3.1). */
export function opusMs(first: number, second: number): number {
  const c = first >> 3, frame = c < 12 ? [10, 20, 40, 60][c & 3]! : c < 16 ? [10, 20][c & 1]! : [2.5, 5, 10, 20][c & 3]!;
  return frame * [1, 2, 2, second & 63][first & 3]!;
}

/** Reads a stream that is cut anywhere: what is not complete yet waits for the next piece. */
abstract class Reader {
  ms = 0;
  private rest = new Uint8Array(0);
  private skip = 0;
  add(piece: Uint8Array) {
    const gone = Math.min(this.skip, piece.length);
    this.skip -= gone;
    if (gone === piece.length) return;
    let b = new Uint8Array(this.rest.length + piece.length - gone);
    b.set(this.rest); b.set(piece.subarray(gone), this.rest.length);
    for (;;) {
      const used = this.read(b);
      if (!used) break;
      if (used > b.length) { this.skip = used - b.length; b = new Uint8Array(0); break; }
      b = b.subarray(used);
    }
    if (b.length > 4_000_000) throw new Error('No end of an element');
    this.rest = b.slice();
  }
  /** Bytes that are dealt with, which may be more than there are; 0 when more is needed. */
  protected abstract read(b: Uint8Array): number;
}

const INTO = new Set([0x18538067, 0x1f43b675, 0xa0]), KNOWN = new Set([...INTO, 0x1a45dfa3, 0x1549a966, 0x1654ae6b, 0x114d9b74, 0x1c53bb6b, 0x1254c367, 0xe7, 0xa3, 0xa1, 0xec, 0xbf, 0xab, 0xa7, 0x9b, 0xfb, 0x75a2]);
/** WebM: each block of a cluster is one Opus packet. */
class WebM extends Reader {
  protected read(b: Uint8Array): number {
    if (!b.length) return 0;
    const idLen = Math.clz32(b[0]!) - 23;
    if (idLen > 4) throw new Error('Not WebM');
    if (b.length <= idLen) return 0;
    let id = 0;
    for (let i = 0; i < idLen; i++) id = id * 256 + b[i]!;
    if (!KNOWN.has(id)) throw new Error('Not WebM');
    const sizeLen = Math.clz32(b[idLen]!) - 23, head = idLen + sizeLen;
    if (sizeLen > 8) throw new Error('Not WebM');
    if (b.length < head) return 0;
    if (INTO.has(id)) return head;
    let size = b[idLen]! & (0xff >> sizeLen);
    for (let i = 1; i < sizeLen; i++) size = size * 256 + b[idLen + i]!;
    if (id === 0xa3 || id === 0xa1) {
      // Track number, time and flags are four bytes; then the packet itself.
      if (b.length < head + Math.min(size, 6)) return 0;
      if (size > 4) this.ms += opusMs(b[head + 4]!, b[head + 5] ?? 0);
    }
    return head + size;
  }
}

/** MP4 in fragments, as Safari records: every fragment says how long its samples are. */
class Mp4 extends Reader {
  private scale = 0;
  private usual = 0;
  protected read(b: Uint8Array): number {
    if (b.length < 8) return 0;
    const size = u32(b, 0), kind = text(b, 4);
    if (!/^[a-z0-9 ]{4}$/i.test(kind) || size < 8) throw new Error('Not MP4');
    if (kind !== 'moov' && kind !== 'moof') return size;
    if (b.length < size) return 0;
    this.boxes(b, 8, size, 0);
    return size;
  }
  private boxes(b: Uint8Array, from: number, to: number, usual: number) {
    for (let at = from; at + 8 <= to;) {
      const size = u32(b, at), kind = text(b, at + 4), end = at + size, flags = u32(b, at + 8) & 0xffffff;
      if (size < 8) throw new Error('Not MP4');
      if (['trak', 'mdia', 'mvex', 'traf'].includes(kind)) this.boxes(b, at + 8, end, this.usual);
      else if (kind === 'mdhd') this.scale = u32(b, at + (b[at + 8] === 1 ? 28 : 20));
      else if (kind === 'trex') this.usual = u32(b, at + 20);
      else if (kind === 'tfhd' && flags & 8) usual = u32(b, at + 16 + (flags & 1 ? 8 : 0) + (flags & 2 ? 4 : 0));
      else if (kind === 'trun') {
        const count = u32(b, at + 12), step = [0x100, 0x200, 0x400, 0x800].filter((f) => flags & f).length * 4;
        let sum = flags & 0x100 ? 0 : count * usual;
        if (flags & 0x100) for (let i = 0, p = at + 16 + (flags & 1 ? 4 : 0) + (flags & 4 ? 4 : 0); i < count; i++, p += step) sum += u32(b, p);
        if (this.scale) this.ms += (sum / this.scale) * 1000;
      }
      at = end;
    }
  }
}

/**
 * The length of the sound in all pieces so far. For a format it cannot read it goes by the clock, but never counts a pause of the recorder:
 * a piece that comes late counts in full only if it is as much larger as it is late.
 */
export class SoundLength {
  ms = 0;
  private reader: Reader | null = null;
  private bytes = 0;
  private begun = false;
  private start = new Uint8Array(0);
  add(piece: Uint8Array, sinceLast: number): number {
    if (!this.begun) {
      // The first few bytes name the format.
      const all = new Uint8Array(this.start.length + piece.length); all.set(this.start); all.set(piece, this.start.length);
      this.start = all;
      if (all.length < 8) return this.ms;
      this.begun = true; this.start = new Uint8Array(0); piece = all;
      if (u32(piece, 0) === 0x1a45dfa3) this.reader = new WebM(); else if (text(piece, 4) === 'ftyp') this.reader = new Mp4();
    }
    if (this.reader) {
      const before = this.reader.ms;
      try { this.reader.add(piece); this.ms += this.reader.ms - before; this.bytes += piece.length; return this.ms; } catch { this.reader = null; }
    }
    const usual = this.ms > 0 ? this.bytes / this.ms : 0;
    this.ms += sinceLast > 2500 && usual ? Math.min(sinceLast, Math.max(1000, piece.length / usual)) : Math.max(0, sinceLast);
    this.bytes += piece.length;
    return this.ms;
  }
}
