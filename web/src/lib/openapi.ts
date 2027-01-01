/** Reads the parts of an OpenAPI 3.1 document that a person needs to call the API. */
type Json = Record<string, unknown>;
export interface Operation { id: string; method: string; path: string; summary: string; text: string; group: string; params: { name: string; where: string; required: boolean; text: string }[]; body: string | null; answers: { code: string; text: string }[] }

const obj = (x: unknown): Json => (x && typeof x === 'object' ? x as Json : {});
const str = (x: unknown) => (typeof x === 'string' ? x : '');
export function resolve(doc: Json, x: unknown): Json {
  let o = obj(x);
  for (let i = 0; i < 10 && typeof o.$ref === 'string'; i++) o = obj(o.$ref.replace(/^#\//, '').split('/').reduce<unknown>((a, k) => obj(a)[k.replaceAll('~1', '/').replaceAll('~0', '~')], doc));
  return o;
}
/** A schema as short text, such as { name: string, ids: [string] }. Stops after a few levels, so that loops end. */
export function shape(doc: Json, x: unknown, depth = 0): string {
  const s = resolve(doc, x);
  const type = Array.isArray(s.type) ? s.type.filter((v) => v !== 'null').map(String).join(' or ') : str(s.type);
  const or = Array.isArray(s.type) && s.type.includes('null') ? ' or null' : '';
  if (Array.isArray(s.enum)) return s.enum.map((v) => JSON.stringify(v)).join(' | ');
  const many = s.oneOf ?? s.anyOf;
  if (Array.isArray(many)) return many.map((v) => shape(doc, v, depth)).join(' | ');
  if (Array.isArray(s.allOf)) return s.allOf.map((v) => shape(doc, v, depth)).join(' & ');
  if (type === 'array') return '[' + shape(doc, s.items, depth) + ']' + or;
  if (s.properties) {
    if (depth > 3) return '{...}';
    const need = new Set(Array.isArray(s.required) ? s.required.map(String) : []);
    const pad = '  '.repeat(depth + 1);
    return '{\n' + Object.entries(obj(s.properties)).map(([k, v]) => pad + k + (need.has(k) ? '' : '?') + ': ' + shape(doc, v, depth + 1)).join('\n') + '\n' + '  '.repeat(depth) + '}' + or;
  }
  return (type || 'any') + (s.format ? ' (' + str(s.format) + ')' : '') + or;
}
export function operations(doc: Json): Operation[] {
  const out: Operation[] = [];
  for (const [path, item] of Object.entries(obj(doc.paths))) {
    for (const method of ['get', 'post', 'put', 'patch', 'delete']) {
      const raw = obj(item)[method];
      if (!raw) continue;
      const o = obj(raw);
      const params = [...(Array.isArray(obj(item).parameters) ? obj(item).parameters as unknown[] : []), ...(Array.isArray(o.parameters) ? o.parameters as unknown[] : [])].map((p) => resolve(doc, p));
      const content = Object.entries(obj(resolve(doc, o.requestBody).content))[0];
      out.push({
        id: method + ' ' + path, method: method.toUpperCase(), path, summary: str(o.summary), text: str(o.description), group: Array.isArray(o.tags) ? String(o.tags[0]) : path.replace(/^\/api\/v1/, '').split('/')[1] ?? '',
        params: params.map((p) => ({ name: str(p.name), where: str(p.in), required: p.required === true, text: str(p.description) || shape(doc, p.schema) })),
        body: content ? content[0] + '\n' + shape(doc, obj(content[1]).schema) : null,
        answers: Object.entries(obj(o.responses)).map(([code, r]) => { const a = resolve(doc, r); const c = Object.values(obj(a.content))[0]; return { code, text: [str(a.description), c ? shape(doc, obj(c).schema) : ''].filter(Boolean).join('\n') }; }),
      });
    }
  }
  return out;
}
