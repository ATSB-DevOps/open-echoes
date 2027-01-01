import { afterEach, describe, expect, it, vi } from 'vitest';
import { ApiError, get, getAll, parseError, post, qs, setSessionHandlers } from '../../src/lib/api';
import { operations, shape } from '../../src/lib/openapi';
import { listen, StreamParser, type Message } from '../../src/lib/stream';

afterEach(() => { vi.unstubAllGlobals(); vi.useRealTimers(); });
const json = (status: number, body: unknown) => new Response(body === null ? null : JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } });

describe('errors', () => {
  it('keeps the code, the words and the reference', () => expect(parseError(409, '{"error":{"code":"revision_conflict","message":"Changed.","request_id":"r1"}}')).toMatchObject({ status: 409, code: 'revision_conflict', message: 'Changed.' }));
  it('survives a proxy that answers with a page', () => { const e = parseError(502, '<html>Bad gateway</html>'); expect(e).toBeInstanceOf(ApiError); expect(e.status).toBe(502); expect(e.message).not.toContain('<html>'); });
  it('reads how long to wait', () => expect(parseError(429, '{"error":{"code":"rate_limited","message":"","request_id":""}}', '30').retryAfter).toBe(30));
});
it('builds a query without empty values', () => expect(qs({ a: 1, b: '', c: null, d: undefined, e: 'x y&z', f: false })).toMatch(/^\?a=1&e=x(%20|\+)y%26z(&f=false)?$/));

describe('requests', () => {
  it('sends the header that protects against forged requests, and only to this origin', async () => {
    const f = vi.fn<(u: string, i: RequestInit) => Promise<Response>>(() => Promise.resolve(json(200, { ok: 1 }))); vi.stubGlobal('fetch', f);
    await post('/items', { a: 1 });
    const [url, init] = f.mock.calls[0]!;
    expect(url).toBe('/api/v1/items'); expect(new Headers(init.headers).get('X-Echoes')).toBe('1'); expect(init.credentials).toBe('same-origin'); expect(init.body).toBe('{"a":1}');
  });
  it('says offline when nothing answers', async () => { vi.stubGlobal('fetch', () => Promise.reject(new TypeError('x'))); await expect(get('/me')).rejects.toMatchObject({ offline: true }); });
  it('tells the app when the session has ended, but not for a wrong password', async () => {
    const out = vi.fn(), handed = vi.fn(); setSessionHandlers(out, handed);
    vi.stubGlobal('fetch', () => Promise.resolve(json(401, { error: { code: 'invalid_credentials', message: '', request_id: '' } })));
    await expect(post('/auth/login')).rejects.toBeInstanceOf(ApiError); expect(out).not.toHaveBeenCalled();
    vi.stubGlobal('fetch', () => Promise.resolve(json(401, { error: { code: 'unauthenticated', message: '', request_id: '' } })));
    await expect(get('/me')).rejects.toBeInstanceOf(ApiError); expect(out).toHaveBeenCalledOnce(); expect(handed).not.toHaveBeenCalled();
    vi.stubGlobal('fetch', () => Promise.resolve(json(403, { error: { code: 'handed_over', message: '', request_id: '' } })));
    await expect(get('/items')).rejects.toBeInstanceOf(ApiError); expect(handed).toHaveBeenCalledOnce(); expect(out).toHaveBeenCalledOnce();
  });
  it('reads every page of a list', async () => {
    vi.stubGlobal('fetch', (u: string) => Promise.resolve(json(200, u.includes('cursor=n%2F1') ? { items: [3], next: null } : { items: [1, 2], next: 'n/1' })));
    expect(await getAll('/x?a=1')).toEqual([1, 2, 3]);
  });
});

describe('the event stream', () => {
  const all = 'retry: 5\n: hello\nid: 7\nevent: job\ndata: {"a":\ndata: 1}\n\r\ndata: x\r\n\r\nid: 8\n\n';
  const read = (cut: number) => { const p = new StreamParser(), out: Message[] = []; for (let i = 0; i < all.length; i += cut) out.push(...p.push(all.slice(i, i + cut))); return out; };
  it.each([1, 2, 3, 5, 7, 1000])('reads the same whatever the pieces (%i)', (cut) => expect(read(cut)).toEqual([{ event: 'job', data: '{"a":\n1}', id: '7' }, { event: 'message', data: 'x', id: '7' }]));
  it('holds an unfinished event back', () => expect(new StreamParser().push('data: half')).toEqual([]));
  it('asks for what it missed after the line broke', async () => {
    vi.useFakeTimers(); vi.stubGlobal('window', globalThis); vi.stubGlobal('addEventListener', () => {}); vi.stubGlobal('removeEventListener', () => {});
    const asked: (string | null)[] = []; const got: string[] = []; const back = vi.fn();
    vi.stubGlobal('fetch', (_u: string, i: RequestInit) => {
      asked.push(new Headers(i.headers).get('Last-Event-ID'));
      const n = asked.length;
      if (n === 2) return Promise.resolve(new Response('Bad gateway', { status: 502 }));
      return Promise.resolve(new Response(new ReadableStream({ start(c) { c.enqueue(new TextEncoder().encode('id: ' + n + '\ndata: m' + n + '\n\n')); if (n === 1) c.close(); } })));
    });
    const stop = listen('/events', { message: (m) => got.push(m.data), back, refused: () => {} });
    await vi.advanceTimersByTimeAsync(10_000);
    expect(asked).toEqual([null, '1', '1']); expect(got).toEqual(['m1', 'm3']); expect(back).toHaveBeenCalledOnce();
    stop();
  });
});

describe('the API reference', () => {
  const doc = { components: { schemas: { Node: { type: 'object', required: ['id'], properties: { id: { type: 'string', format: 'uuid' }, next: { $ref: '#/components/schemas/Node' } } } } },
    paths: { '/api/v1/items/{id}': { parameters: [{ name: 'id', in: 'path', required: true, schema: { type: 'string' } }], get: { summary: 'One item', responses: { 200: { description: 'Found', content: { 'application/json': { schema: { $ref: '#/components/schemas/Node' } } } } } }, patch: { tags: ['items'], requestBody: { content: { 'application/json': { schema: { type: 'array', items: { type: ['integer', 'null'] } } } } }, responses: {} } } } };
  it('lists every call with its parts', () => {
    const o = operations(doc);
    expect(o.map((x) => [x.method, x.path, x.group])).toEqual([['GET', '/api/v1/items/{id}', 'items'], ['PATCH', '/api/v1/items/{id}', 'items']]);
    expect(o[0]!.params[0]).toMatchObject({ name: 'id', required: true, text: 'string' }); expect(o[1]!.body).toBe('application/json\n[integer or null]');
  });
  it('ends when a type contains itself', () => { const s = shape(doc, { $ref: '#/components/schemas/Node' }); expect(s).toContain('id: string (uuid)'); expect(s).toContain('next?: '); expect(s.length).toBeLessThan(400); });
  it('copes with a document that is not one', () => { expect(operations({})).toEqual([]); expect(shape({}, null)).toBe('any'); });
});
