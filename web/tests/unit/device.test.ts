import 'fake-indexeddb/auto';
import { createHash } from 'node:crypto';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Source } from '../../src/lib/hash';

const dest = { workspace_id: 'w', title: 'T', classification: 'confidential' as const, language_hints: ['ms'], translate_to: [], second_opinion: true };

const words = (b: ArrayBuffer) => new TextDecoder().decode(b);
describe('SHA-256 of a file in pieces', () => {
  // The page's side and the worker's side, joined without a browser.
  const run = async (b: Blob | Source, signal?: AbortSignal) => {
    const said: number[] = [], me: { postMessage: (m: object) => void; onmessage?: (e: { data: ArrayBuffer | null }) => void } = { postMessage: (data) => { w?.onmessage?.({ data }); } }; let w: Joined | null = null;
    class Joined { onmessage?: (e: { data: object }) => void; constructor() { w = this; } postMessage(data: ArrayBuffer | null) { me.onmessage!({ data }); } terminate() { w = null; } } // eslint-disable-line @typescript-eslint/no-this-alias
    vi.stubGlobal('self', me); vi.stubGlobal('Worker', Joined); vi.resetModules(); await import('../../src/lib/hash.worker'); const { hashFile } = await import('../../src/lib/hash');
    try { return { hash: await hashFile(b, (p) => said.push(p), signal), said }; } finally { vi.unstubAllGlobals(); }
  };
  it('gives the published answers', async () => {
    expect((await run(new Blob(['abc']))).hash).toBe('ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad');
    expect((await run(new Blob([]))).hash).toBe('e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855');
  });
  it.each([55, 56, 64, 4_194_303, 4_194_304, 4_194_305, 9_000_001])('agrees with another implementation at %i bytes', async (n) => {
    const b = new Uint8Array(n).map((_, i) => (i * 31 + (i >> 8)) & 255), r = await run(new Blob([b]));
    expect(r.hash).toBe(createHash('sha256').update(b).digest('hex')); expect(r.said.at(-1)).toBe(1);
  });
  it('reads one piece at a time, leaves nothing on the signal, and passes on a failure to read', async () => {
    let open = 0, most = 0; const stop = new AbortController(), on = vi.spyOn(stop.signal, 'addEventListener'), off = vi.spyOn(stop.signal, 'removeEventListener');
    await run({ size: 30_000_000, read: async (from, to) => { most = Math.max(most, ++open); await new Promise((r) => setTimeout(r, 1)); open--; return new ArrayBuffer(to - from); } }, stop.signal);
    expect(most).toBe(1); expect(off).toHaveBeenCalledTimes(on.mock.calls.length);
    await expect(run({ size: 5, read: () => Promise.reject(new Error('Part 3 of this recording is missing')) })).rejects.toThrow('Part 3');
  });
});

describe('recordings kept on the device', () => {
  beforeEach(() => { vi.resetModules(); });
  /** The storage, with this person signed in. */
  const load = async (who = 'me') => { (await import('../../src/lib/owner')).rememberOwner(who); return import('../../src/lib/vault'); };
  it('puts the pieces together again, in order', async () => {
    const v = await load(), id = await v.createRecording('me', 'audio/webm');
    for (const [n, s] of ['one ', 'two ', 'three'].entries()) await v.addChunk('me', id, n, new Blob([s]), (n + 1) * 5000);
    await v.markReady('me', id);
    expect(await (await v.readRecording('me', id)).text()).toBe('one two three'); expect(await v.getRecording('me', id)).toMatchObject({ chunks: 3, duration_ms: 15_000, state: 'ready', bytes: 13 });
  });
  it('writes nothing readable: not the sound, the title or the case', async () => {
    const v = await load(), id = await v.createRecording('me', 'audio/webm');
    await v.addChunk('me', id, 0, new Blob(['SECRET-SOUND']), 5000); await v.setDestination('me', id, { ...dest, title: 'SECRET-TITLE' });
    const db = await new Promise<IDBDatabase>((r) => { const q = indexedDB.open('echoes-recordings'); q.onsuccess = () => r(q.result); });
    let text = '';
    for (const s of db.objectStoreNames) for (const row of await new Promise<unknown[]>((r) => { const q = db.transaction(s).objectStore(s).getAll(); q.onsuccess = () => r(q.result); })) {
      if (row instanceof CryptoKey) { expect(row.extractable).toBe(false); continue; }
      text += JSON.stringify(row, (_k, x: unknown) => (x instanceof ArrayBuffer || ArrayBuffer.isView(x) ? Buffer.from(x instanceof ArrayBuffer ? new Uint8Array(x) : new Uint8Array(x.buffer)).toString('latin1') : x));
    }
    db.close();
    expect(text.length).toBeGreaterThan(50); expect(text).not.toContain('SECRET'); expect((await v.getRecording('me', id))!.destination!.title).toBe('SECRET-TITLE');
  });
  it('shows each person only their own, and says that others exist', async () => {
    const v = await load(); const a = await v.createRecording('anna', 'audio/webm'); await v.addChunk('anna', a, 0, new Blob(['x']), 1); const b = await v.createRecording('ben', 'audio/webm'); await v.addChunk('ben', b, 0, new Blob(['x']), 1);
    const got = await v.listRecordings('anna'); expect(got.mine.map((r) => r.id)).toEqual([a]); expect(got.others).toBeGreaterThan(0);
  });
  it('leaves a recording alone while it is being made, in whichever tab that is', async () => {
    const v = await load('live'), { hold } = await import('../../src/lib/held'), id = await v.createRecording('live', 'audio/webm'); await v.addChunk('live', id, 0, new Blob(['x']), 1);
    const h = (await hold(id))!; expect(await hold(id, 20)).toBeNull();
    expect((await v.recover('live')).map((r) => [r.state, r.held])).toEqual([['recording', true]]); expect((await v.getRecording('live', id))!.state).toBe('recording');
    // The tab has gone, and its lock with it: what it saved is a whole recording up to there.
    h.release(); await vi.waitFor(async () => expect((await v.recover('live')).map((r) => [r.state, r.held])).toEqual([['ready', false]])); const dead = (await v.getRecording('live', id))!; expect(dead.stopped).toEqual({ why: 'crashed', at: dead.last_at, seen: false });
    expect(await v.unseenStop('live')).toMatchObject({ id, why: 'crashed' }); await v.noteSeen('live', id); expect(await v.unseenStop('live')).toBeNull();
  });
  describe('what was only in memory when the page went away', () => {
    const store = new Map<string, string>(); beforeEach(() => { store.clear(); vi.stubGlobal('localStorage', { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, x: string) => void store.set(k, x), removeItem: (k: string) => void store.delete(k) }); }); afterEach(() => { vi.unstubAllGlobals(); });
    const life = (o: object) => JSON.stringify({ at: '2026-12-26T01:00:30.000Z', passed: 30_000, paused: 400, failing: true, ...o });
    const crashed = async (owner: string, o: object, chunks = 1) => { const v = await load(owner), id = await v.createRecording(owner, 'audio/webm'); if (chunks) await v.addChunk(owner, id, 0, new Blob(['x']), 13_200); store.set('echoes.alive.' + id, life(o)); const at = Date.now(); vi.spyOn(Date, 'now').mockReturnValue(at + 120_000); try { await v.recover(owner); } finally { vi.restoreAllMocks(); } return { v, id, r: await v.getRecording(owner, id) }; };
    it('is a missing stretch from the last stored piece to the last sign of life', async () => {
      const { r, id } = await crashed('m1', {}); expect(r).toMatchObject({ gaps: [{ at_ms: 13_200, ms: 16_800, reason: 'storing_behind' }], paused_ms: 400, stopped: { why: 'crashed', at: '2026-12-26T01:00:30.000Z', seen: false } }); expect(store.has('echoes.alive.' + id)).toBe(false);
      const { captureOf } = await import('../../src/lib/capture'); expect(captureOf(r!)).toMatchObject({ ended_at: '2026-12-26T01:00:30.000Z', ended_by: 'itself', reason: 'crashed', missing: [{ start_ms: 13_200, end_ms: 30_000, reason: 'storing_behind' }], paused_ms: 400 });
    });
    it('is not made up from the piece that is always under way, nor from words that nobody can read', async () => { expect((await crashed('m2', { passed: 14_900, failing: false })).r!.gaps).toBeUndefined(); expect((await crashed('m3', { passed: null })).r!.gaps).toBeUndefined(); });
    it('is told even when nothing at all was stored, and then goes', async () => {
      const { v, id, r } = await crashed('m4', {}, 0); expect(r).toMatchObject({ chunks: 0, state: 'ready' }); expect(await v.unseenStop('m4')).toMatchObject({ id, kept_ms: 0 }); await v.noteSeen('m4', id); expect(await v.getRecording('m4', id)).toBeNull();
    });
  });
  it('never removes a row that is still being recorded', async () => {
    const v = await load(), id = await v.createRecording('me', 'audio/webm'); await v.addChunk('me', id, 0, new Blob(['x']), 1); await v.removeRecording('me', id); expect(await v.getRecording('me', id)).not.toBeNull();
  });
  it('clears away a recording that never got a sound, but not one that has just begun', async () => {
    const v = await load('empty'), id = await v.createRecording('empty', 'audio/webm'); expect(await v.recover('empty')).toMatchObject([{ id, chunks: 0 }]); expect(await v.getRecording('empty', id)).not.toBeNull();
    const now = Date.now(); vi.spyOn(Date, 'now').mockReturnValue(now + 120_000); try { expect(await v.recover('empty')).toEqual([]); expect(await v.getRecording('empty', id)).toBeNull(); } finally { vi.restoreAllMocks(); }
    const next = await v.createRecording('empty', 'audio/webm'); await v.dropBegun('empty', next); expect(await v.getRecording('empty', next)).toBeNull(); const full = await v.createRecording('empty', 'audio/webm'); await v.addChunk('empty', full, 0, new Blob(['x']), 1); await v.dropBegun('empty', full); expect(await v.getRecording('empty', full)).not.toBeNull();
  });
  it('remembers what is missing and that it stopped by itself, until somebody has seen it', async () => {
    const v = await load('gap'), id = await v.createRecording('gap', 'audio/webm'), gap = { at_ms: 1000, ms: 9000, noticed: '' }; await Promise.all([v.addChunk('gap', id, 0, new Blob(['x']), 1000), v.noteGaps('gap', id, [gap])]); await v.addChunk('gap', id, 1, new Blob(['y']), 2000);
    expect(await v.getRecording('gap', id)).toMatchObject({ chunks: 2, gaps: [gap] }); await v.closeRecording('gap', id, [gap], { why: 'microphone', at: '2026-01-01T00:00:00Z', seen: false });
    expect(await v.unseenStop('gap')).toMatchObject({ id, why: 'microphone', kept_ms: 2000 }); expect(await v.unseenStop('other')).toBeNull(); await v.noteSeen('gap', id); expect(await v.unseenStop('gap')).toBeNull(); expect((await v.getRecording('gap', id))!.stopped!.why).toBe('microphone');
  });
  it('removes every piece', async () => {
    const v = await load(), id = await v.createRecording('me', 'audio/webm'); await v.addChunk('me', id, 0, new Blob(['x']), 1); await v.markReady('me', id); await v.removeRecording('me', id);
    expect(await v.getRecording('me', id)).toBeNull(); await expect(v.readRecording('me', id)).rejects.toBeTruthy(); await expect(v.openRecording('me', id)).rejects.toBeTruthy();
  });
  it('opens, changes and deletes nothing of somebody else, whatever id it is given', async () => {
    const v = await load('anna'), id = await v.createRecording('anna', 'audio/webm'); await v.addChunk('anna', id, 0, new Blob(['ANNA']), 1); await v.setDestination('anna', id, { ...dest, title: 'ANNAS TITLE' }); await v.markReady('anna', id);
    await v.savePending({ id: 'p-anna', owner: 'anna', started_at: '', name: 'a.wav', size: 1, sha256: 'h', destination: dest });
    (await import('../../src/lib/owner')).rememberOwner('ben');
    expect(await v.whose('ben', id)).toBe('other'); expect(await v.whose('ben', 'nowhere')).toBe('none'); expect(await v.getRecording('ben', id)).toBeNull();
    await expect(v.openRecording('ben', id)).rejects.toBeTruthy(); await expect(v.readRecording('ben', id)).rejects.toBeTruthy(); await expect(v.readPieces('ben', id, { n: 0, at: 0 }, 0, 4)).rejects.toBeTruthy();
    await expect(v.setDestination('ben', id, dest)).rejects.toMatchObject({ code: 'recording_gone' }); await expect(v.addChunk('ben', id, 1, new Blob(['x']), 2)).rejects.toBeTruthy();
    expect(await v.setSending('ben', id, { item_id: 'i9' })).toBe(false); await v.removeRecording('ben', id); await v.dropBegun('ben', id); await v.noteSeen('ben', id); await v.removePending('ben', 'p-anna');
    // Nor does it help to name the owner: she is not the one who is signed in.
    await expect(v.getRecording('anna', id)).rejects.toMatchObject({ code: 'other_account' }); await expect(v.openRecording('anna', id)).rejects.toMatchObject({ code: 'other_account' }); await expect(v.setDestination('anna', id, dest)).rejects.toMatchObject({ code: 'other_account' });
    (await import('../../src/lib/owner')).rememberOwner('anna'); expect(await v.getRecording('anna', id)).toMatchObject({ chunks: 1, item_id: null, destination: { title: 'ANNAS TITLE' } }); expect(await (await v.readRecording('anna', id)).text()).toBe('ANNA'); expect(await v.listPending('anna')).toHaveLength(1);
  });
  describe('when the key of the device cannot be kept', () => {
    /** Another storage each time, whose first writes of a key fail with these errors. */
    const broken = async (names: string[]) => {
      const { IDBFactory } = await import('fake-indexeddb'); vi.stubGlobal('indexedDB', new IDBFactory()); let tries = 0; const add = Object.getOwnPropertyDescriptor(IDBObjectStore.prototype, 'add')!.value as (this: IDBObjectStore, x: unknown, k?: IDBValidKey) => IDBRequest<IDBValidKey>;
      vi.spyOn(IDBObjectStore.prototype, 'add').mockImplementation(function (this: IDBObjectStore, x: unknown, k?: IDBValidKey) { const name = names[tries++]; if (name) throw new DOMException('no', name); return add.call(this, x, k); });
      return { v: await load(), tries: () => tries };
    };
    afterEach(() => { vi.restoreAllMocks(); vi.unstubAllGlobals(); });
    it.each(['QuotaExceededError', 'InvalidStateError', 'DataCloneError', 'UnknownError'])('tells %s, tries once, and begins no recording', async (name) => {
      const { v, tries } = await broken([name, name, name, name]); await expect(v.createRecording('me', 'audio/webm')).rejects.toMatchObject({ name }); expect(tries()).toBe(1); expect((await v.listRecordings('me')).mine).toEqual([]);
    });
    it('works again once there is room', async () => { const { v } = await broken(['QuotaExceededError']); await expect(v.createRecording('me', 'audio/webm')).rejects.toBeTruthy(); const id = await v.createRecording('me', 'audio/webm'); await v.addChunk('me', id, 0, new Blob(['x']), 1); expect(await (await v.readRecording('me', id)).text()).toBe('x'); });
    it('uses the key of the tab that was first', async () => {
      const { v } = await broken([]); const [a, b] = [await load(), (vi.resetModules(), await load())]; const [x, y] = await Promise.all([a.createRecording('me', 'audio/webm'), b.createRecording('me', 'audio/webm')]);
      await a.addChunk('me', x, 0, new Blob(['ax']), 1); await b.addChunk('me', y, 0, new Blob(['by']), 1); expect(await (await b.readRecording('me', x)).text()).toBe('ax'); expect(await (await a.readRecording('me', y)).text()).toBe('by'); expect(v).toBeTruthy();
    });
  });
  it('is read in any slices, also from an earlier place again, and says when a piece is missing', async () => {
    const v = await load(), id = await v.createRecording('me', 'audio/webm'); let all = ''; for (let n = 0; n < 150; n++) { const s = String(n).padStart(3, '0') + (n % 2 ? 'odd' : ''); all += s; await v.addChunk('me', id, n, new Blob([s]), n * 1000); }
    const src = await v.openRecording('me', id); expect(src.size).toBe(all.length); let got = ''; for (let at = 0; at < src.size; at += 7) got += words(await src.read(at, Math.min(src.size, at + 7))); expect(got).toBe(all);
    for (const [a, b] of [[0, 1], [500, 612], [499, 500], [2, 3], [0, all.length]] as const) expect(words(await src.read(a, b))).toBe(all.slice(a, b)); expect(await (await v.readRecording('me', id)).text()).toBe(all);
    await expect((await v.openRecording('me', id)).read(0, all.length + 1)).rejects.toThrow('Part 151');
  });
});

describe('sending in parts', () => {
  const calls: string[] = [];
  let received: number[] = [], breakAt = -1, serverHash = 'h-good', gone = false, slow = false, loseNext = '', complete = false, keys: string[] = [], refuse = false, captures: unknown[] = [], signedIn = 'me', asked = 0;
  beforeEach(() => { vi.resetModules(); calls.length = 0; received = []; breakAt = -1; serverHash = 'h-good'; gone = slow = false; loseNext = ''; complete = false; keys = []; refuse = false; captures = []; signedIn = 'me'; asked = 0; vi.useRealTimers(); vi.stubGlobal('window', { addEventListener: () => {}, removeEventListener: () => {}, setTimeout: (f: () => void) => setTimeout(f, 5) }); });
  const load = async () => {
    vi.doMock('../../src/lib/hash', () => ({ fromFile: (f: Blob) => ({ size: f.size, read: (a: number, b: number) => f.slice(a, b).arrayBuffer() }), hashFile: async (x: ArrayBuffer | Source) => { const s = words(x instanceof ArrayBuffer ? x : await x.read(0, x.size)); return s.startsWith('other') ? 'h-other' : s.length === 10 ? 'h-good' : 'p' + s; } }));
    vi.doMock('../../src/lib/api', async (orig) => {
      const real = await orig<typeof import('../../src/lib/api')>();
      return { ...real,
        get: (p: string) => { if (p === '/me') { asked++; return Promise.resolve({ user: { id: signedIn } }); } calls.push('GET ' + p); if (gone && p.startsWith('/items/')) return Promise.reject(new real.ApiError(404, 'not_found', '')); if (slow && p === '/items/i1') return Promise.resolve({ id: 'i1', status: 'uploaded', stage: 'checking', sha256: '' }); return Promise.resolve(p.startsWith('/uploads/') ? complete ? { state: 'complete', item_id: 'i1' } : { id: 'u1', state: 'receiving', part_size: 4, size: 10, received: [...received], expires_at: '' } : { id: 'i1', status: 'processing', stage: null, sha256: serverHash }); },
        post: (p: string, b?: { client_sha256?: string; capture?: unknown }, head?: Record<string, string>) => { calls.push('POST ' + p + (b?.client_sha256 ? ' ' + b.client_sha256 : '')); if (head?.['Idempotency-Key']) keys.push(head['Idempotency-Key']); if (p.endsWith('/complete')) complete = true; if (p === '/uploads') { captures.push(b?.capture); if (refuse) return Promise.reject(new real.ApiError(400, 'invalid_request', 'capture is not valid')); } if (p === loseNext) { loseNext = ''; return Promise.reject(new real.ApiError(0, 'offline', '')); } return Promise.resolve(p === '/uploads' ? { id: 'u1', part_size: 4, received: [] } : { item: { id: 'i1' } }); },
        del: (p: string) => { calls.push('DELETE ' + p); return Promise.resolve(); },
        sendPart: (p: string, b: ArrayBuffer, sum: string) => { const n = Number(p.split('/').at(-1)); if (n === breakAt) { breakAt = -1; return Promise.reject(new real.ApiError(0, 'offline', '')); } calls.push('PUT ' + n + ' ' + words(b) + ' ' + sum); received.push(n); return Promise.resolve({ received }); },
      };
    });
    const owner = await import('../../src/lib/owner'); owner.rememberOwner('me');
    return { up: await import('../../src/lib/uploads'), vault: await import('../../src/lib/vault'), owner };
  };
  const settled = (done: () => boolean) => vi.waitFor(() => { if (!done()) throw new Error('not yet: ' + calls.join(' | ')); }, 3000);
  it('works out which parts are missing', async () => {
    const { up } = await load();
    expect(up.partsLeft(10, 4, [])).toEqual([{ n: 0, from: 0, to: 4 }, { n: 1, from: 4, to: 8 }, { n: 2, from: 8, to: 10 }]);
    expect(up.partsLeft(10, 4, [0, 2])).toEqual([{ n: 1, from: 4, to: 8 }]); expect(up.partsLeft(8, 4, [0, 1])).toEqual([]);
  });
  it('sends every part with its own hash, then asks for the server\'s hash', async () => {
    const { up } = await load(); up.uploadFile('me', new File(['0123456789'], 'a.wav'), dest);
    await settled(() => calls.includes('GET /items/i1'));
    expect(calls).toEqual(['POST /uploads h-good', 'PUT 0 0123 p0123', 'PUT 1 4567 p4567', 'PUT 2 89 p89', 'POST /uploads/u1/complete', 'GET /items/i1']);
  });
  it('carries on from the part that was lost', async () => {
    breakAt = 1; const { up } = await load(); up.uploadFile('me', new File(['0123456789'], 'a.wav'), dest);
    await settled(() => calls.includes('GET /items/i1'));
    expect(calls.filter((c) => c.startsWith('PUT'))).toEqual(['PUT 0 0123 p0123', 'PUT 1 4567 p4567', 'PUT 2 89 p89']); expect(calls.filter((c) => c.startsWith('POST /uploads h'))).toHaveLength(1);
  });
  it('refuses another file before sending anything, and leaves the half on the server alone', async () => {
    received = [0]; const { up, vault } = await load();
    const p = { id: 'u1', owner: 'me', started_at: '', name: 'a.wav', size: 10, sha256: 'h-good', destination: dest }; await vault.savePending(p);
    const id = up.resumeFile('me', p, new File(['other file'], 'b.wav'))!; await new Promise((r) => setTimeout(r, 60)); up.dropUpload(id); await new Promise((r) => setTimeout(r, 20));
    expect(calls).toEqual([]); expect(await vault.listPending('me')).toHaveLength(1);
    up.resumeFile('me', p, new File(['0123456789'], 'a.wav')); await settled(() => calls.includes('GET /items/i1'));
    expect(calls.filter((c) => c.startsWith('PUT')).map((c) => c[4])).toEqual(['1', '2']); expect(await vault.listPending('me')).toHaveLength(0);
  });
  it('keeps the recording when the server\'s hash is different', async () => {
    serverHash = 'h-bad'; const { up, vault } = await load();
    const id = await vault.createRecording('me', 'audio/webm'); await vault.addChunk('me', id, 0, new Blob(['0123456789']), 1000); await vault.markReady('me', id);
    up.uploadRecording('me', (await vault.getRecording('me', id))!, dest); await settled(() => calls.includes('GET /items/i1')); await new Promise((r) => setTimeout(r, 50));
    expect(await (await vault.readRecording('me', id)).text()).toBe('0123456789');
    serverHash = 'h-good'; up.uploadRecording('me', (await vault.getRecording('me', id))!, dest); await vi.waitFor(async () => { if (await vault.getRecording('me', id)) throw new Error('still there'); }, 3000);
  });
  it('sends what the device knows about it, and keeps the recording when that is refused', async () => {
    refuse = true; const { up, vault } = await load(), id = await vault.createRecording('me', 'audio/webm'); await vault.addChunk('me', id, 0, new Blob(['0123456789']), 1000); await vault.closeRecording('me', id, [{ at_ms: 500, ms: 4000, noticed: '', reason: 'device_asleep' }], { why: 'microphone', at: new Date().toISOString(), seen: true }, { ended_at: new Date().toISOString(), mutes: [] });
    const task = up.uploadRecording('me', (await vault.getRecording('me', id))!, dest); await settled(() => !up.isSending()); expect(captures).toEqual([expect.objectContaining({ ended_by: 'itself', reason: 'microphone_lost', missing: [{ start_ms: 500, end_ms: 4500, reason: 'device_asleep' }] })]); expect(calls).toEqual(['POST /uploads h-good']); expect(await (await vault.readRecording('me', id)).text()).toBe('0123456789');
    refuse = false; up.retryUpload(task!); await vi.waitFor(async () => { if (await vault.getRecording('me', id)) throw new Error('still there'); }, 3000); expect(captures).toHaveLength(2); expect(captures[1]).toEqual(captures[0]);
  });
  it('sends nothing while the recording goes on, and keeps what the server does not have', async () => {
    const { up, vault } = await load(), { hold } = await import('../../src/lib/held');
    const id = await vault.createRecording('me', 'audio/webm'); await vault.addChunk('me', id, 0, new Blob(['0123456789']), 1000);
    up.uploadRecording('me', (await vault.getRecording('me', id))!, dest); await new Promise((r) => setTimeout(r, 60)); expect(calls).toEqual([]);
    const h = (await hold(id))!; await vault.markReady('me', id); up.uploadRecording('me', (await vault.getRecording('me', id))!, dest); await new Promise((r) => setTimeout(r, 1200)); expect(calls).toEqual([]); h.release();
    // The server confirmed the first ten bytes; the recording on the device is longer.
    await vault.addChunk('me', id, 1, new Blob(['ABCD']), 2000); await vault.setSending('me', id, { sha256: 'h-good', item_id: 'i1' });
    up.uploadRecording('me', (await vault.getRecording('me', id))!, dest); await settled(() => calls.includes('GET /items/i1')); await new Promise((r) => setTimeout(r, 60));
    expect(await (await vault.readRecording('me', id)).text()).toBe('0123456789ABCD');
  });
  it('sends anew when what arrived is no longer on the server', async () => {
    const { up, vault } = await load(), id = await vault.createRecording('me', 'audio/webm'); await vault.addChunk('me', id, 0, new Blob(['0123456789']), 1000); await vault.markReady('me', id); await vault.setSending('me', id, { sha256: 'h-good', upload_id: 'u-old', item_id: 'i-old' });
    gone = true; const task = up.uploadRecording('me', (await vault.getRecording('me', id))!, dest); await settled(() => !up.isSending()); expect(calls).toEqual(['GET /items/i-old']); expect(await vault.getRecording('me', id)).toMatchObject({ upload_id: null, item_id: null, sha256: 'h-good' });
    gone = false; up.retryUpload(task!); await vi.waitFor(async () => { if (await vault.getRecording('me', id)) throw new Error('still there: ' + calls.join(' | ')); }, 3000); expect(calls).toContain('POST /uploads h-good'); expect(calls.at(-1)).toBe('GET /items/i1');
  });
  it('sends the next file while the server is still checking the one before', async () => {
    slow = true; const { up } = await load(); up.uploadFile('me', new File(['0123456789'], 'a.wav'), dest); await settled(() => calls.includes('GET /items/i1')); complete = false; received = []; calls.length = 0;
    up.uploadFile('me', new File(['0123456789'], 'b.wav'), dest); await settled(() => calls.includes('POST /uploads h-good')); up.clearUploads();
  });
  it('goes by what is written on the device, not by what a tab remembers', async () => {
    const { up, vault } = await load(), id = await vault.createRecording('me', 'audio/webm'); await vault.addChunk('me', id, 0, new Blob(['0123456789']), 1000); await vault.markReady('me', id); const old = (await vault.getRecording('me', id))!;
    await vault.setSending('me', id, { sha256: 'h-good', item_id: 'i1' }); up.uploadRecording('me', { ...old, sha256: 'h-stale', upload_id: 'u-stale' }, dest); await vi.waitFor(async () => { if (await vault.getRecording('me', id)) throw new Error('still there: ' + calls.join(' | ')); }, 3000); expect(calls).toEqual(['GET /items/i1']);
  });
  it('sends nothing of one person under the session of another, and forgets even the name', async () => {
    const { up, vault, owner } = await load(), id = await vault.createRecording('me', 'audio/webm'); await vault.addChunk('me', id, 0, new Blob(['0123456789']), 1000); await vault.markReady('me', id); const r = (await vault.getRecording('me', id))!;
    expect(up.uploadRecording('ben', r, dest)).toBeNull(); expect(up.resumeFile('ben', { id: 'u1', owner: 'me', started_at: '', name: 'a.wav', size: 10, sha256: 'h-good', destination: dest }, new File(['0123456789'], 'a.wav'))).toBeNull(); up.resumeRecordings('ben', [{ ...r, destination: dest, upload_id: 'u1' }]);
    // Another tab signed in as somebody else, and this one has not heard of it: only the server knows.
    signedIn = 'ben'; up.uploadRecording('me', r, dest); await settled(() => !up.isSending() && asked === 1); up.uploadFile('me', new File(['0123456789'], 'a.wav'), dest); await settled(() => !up.isSending() && asked === 2); expect(calls).toEqual([]);
    // It has heard of it.
    owner.rememberOwner('ben'); up.uploadRecording('me', r, dest); await settled(() => !up.isSending()); expect(asked).toBe(2); expect(calls).toEqual([]);
    owner.rememberOwner('me'); signedIn = 'me'; expect(await vault.getRecording('me', id)).toMatchObject({ sha256: null, upload_id: null, item_id: null }); up.uploadRecording('me', r, dest); await vi.waitFor(async () => { if (await vault.getRecording('me', id)) throw new Error('still there'); }, 3000);
  });
  it('sends from a device that is too full to note how far it got', async () => {
    const { up, vault } = await load(), id = await vault.createRecording('me', 'audio/webm'); await vault.addChunk('me', id, 0, new Blob(['0123456789']), 1000); await vault.markReady('me', id); const r = (await vault.getRecording('me', id))!;
    const put = vi.spyOn(IDBObjectStore.prototype, 'put').mockImplementation(() => { throw new DOMException('full', 'QuotaExceededError'); });
    try { up.uploadRecording('me', r, dest); await vi.waitFor(async () => { if (await vault.getRecording('me', id)) throw new Error('still there: ' + calls.join(' | ')); }, 3000); } finally { put.mockRestore(); }
    expect(calls.filter((c) => c === 'POST /uploads/u1/complete')).toHaveLength(1);
  });
  it('asks under the same key again, and takes the item the server already made', async () => {
    const { up } = await load(); loseNext = '/uploads/u1/complete'; up.uploadFile('me', new File(['0123456789'], 'a.wav'), dest); await settled(() => calls.includes('GET /items/i1'));
    expect(calls.filter((c) => c === 'POST /uploads/u1/complete')).toHaveLength(1);
    calls.length = 0; received = []; complete = false; loseNext = '/uploads'; up.uploadFile('me', new File(['0123456789'], 'b.wav'), dest); await settled(() => calls.includes('GET /items/i1'));
    expect(keys.slice(-2)[0]).toBe(keys.slice(-1)[0]); expect(new Set(keys).size).toBe(2);
  });
});
