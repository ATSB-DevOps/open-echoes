// The Markdown that our own documents use: headings, paragraphs, lists, tables, code, bold and links. It makes a tree of plain
// objects, never HTML. A sign that it does not know stays as text, so nothing of a document is lost.

export type Inline = { t: 'text'; text: string } | { t: 'code'; text: string } | { t: 'bold'; of: Inline[] } | { t: 'link'; to: string; of: Inline[] };
export type Block =
  | { t: 'heading'; level: number; id: string; of: Inline[] } | { t: 'para'; of: Inline[] } | { t: 'code'; text: string }
  | { t: 'list'; start: number | null; items: Block[][] } | { t: 'table'; head: Inline[][]; rows: Inline[][][] };

export function inline(s: string): Inline[] {
  const out: Inline[] = []; let text = '', i = 0;
  const push = (x: Inline) => { if (text) out.push({ t: 'text', text }); text = ''; out.push(x); };
  while (i < s.length) {
    const rest = s.slice(i), tick = /^`+/.exec(rest)?.[0];
    if (tick) {
      const end = new RegExp('(?<!`)' + tick + '(?!`)').exec(rest.slice(tick.length));
      if (end) { push({ t: 'code', text: rest.slice(tick.length, tick.length + end.index).replace(/^ (.*[^ ].*) $/, '$1') }); i += tick.length * 2 + end.index; continue; }
      text += tick; i += tick.length; continue;
    }
    const bold = /^\*\*(?=\S)((?:`[^`]*`|[^`])+?)(?<=\S)\*\*/.exec(rest), link = /^\[((?:`[^`]*`|[^[\]`])+)\]\(([^()\s]+)\)/.exec(rest), plain = /^\\([\\`*_{}[\]()#+.!|<>-])/.exec(rest);
    if (bold) { push({ t: 'bold', of: inline(bold[1]!) }); i += bold[0].length; } else if (link) { push({ t: 'link', to: link[2]!, of: inline(link[1]!) }); i += link[0].length; } else if (plain) { text += plain[1]!; i += 2; } else { text += s[i]!; i++; }
  }
  if (text) out.push({ t: 'text', text });
  return out;
}
export const plainText = (of: readonly Inline[]): string => of.map((x) => ('text' in x ? x.text : plainText(x.of))).join('');
/** The address of a heading, as other places that show these files make it. */
const slug = (s: string) => s.toLowerCase().replace(/[^\p{L}\p{N}\s_-]/gu, '').trim().replace(/\s/g, '-');

const FENCE = /^( *)```/, HEAD = /^(#{1,6}) +(.*?)(?: +#+)? *$/, ITEM = /^( *)(-|\d{1,9}[.)])( +)(?=\S)/, RULE = /^ *\|(?: *:?-+:? *\|)+ *$/;
const cells = (l: string) => l.trim().replace(/^\|/, '').replace(/(?<!\\)\|$/, '').split(/(?<!\\)\|/).map((c) => inline(c.trim().replaceAll('\\|', '|')));
const indent = (l: string) => /^ */.exec(l)![0].length;

export function parse(source: string): Block[] {
  const used = new Map<string, number>();
  const id = (of: Inline[]) => { const s = slug(plainText(of)) || 'part', n = used.get(s) ?? 0; used.set(s, n + 1); return n ? s + '-' + n : s; };
  const blocks = (lines: string[]): Block[] => {
    const out: Block[] = []; let i = 0;
    const isTable = (n: number) => /^ *\|/.test(lines[n] ?? '') && RULE.test(lines[n + 1] ?? '');
    while (i < lines.length) {
      const l = lines[i]!, fence = FENCE.exec(l), head = HEAD.exec(l), item = ITEM.exec(l);
      if (!l.trim()) i++;
      else if (fence) {
        const code: string[] = []; i++;
        while (i < lines.length && !/^ *``` *$/.test(lines[i]!)) { code.push(lines[i]!.slice(Math.min(indent(lines[i]!), fence[1]!.length))); i++; }
        i++; out.push({ t: 'code', text: code.join('\n') });
      } else if (head) { const of = inline(head[2]!); out.push({ t: 'heading', level: head[1]!.length, id: id(of), of }); i++; } else if (isTable(i)) {
        const rows: Inline[][][] = [], first = cells(l); i += 2;
        while (i < lines.length && /^ *\|/.test(lines[i]!)) rows.push(cells(lines[i++]!));
        out.push({ t: 'table', head: first, rows });
      } else if (item) {
        const items: Block[][] = [], ordered = item[2] !== '-', same = (m: RegExpExecArray | null) => !!m && (m[2] !== '-') === ordered; let m: RegExpExecArray | null = item;
        while (m && same(m) && i < lines.length) {
          const from: number = m[0].length, own: string[] = [lines[i]!.slice(from)]; i++;
          for (; i < lines.length; i++) {
            const x = lines[i]!;
            if (!x.trim()) { let k = i; while (k < lines.length && !lines[k]!.trim()) k++; if (k === lines.length || indent(lines[k]!) < from) break; own.push(''); continue; }
            if (indent(x) >= from) own.push(x.slice(from));
            // A line that only goes on with the sentence need not be indented.
            else if (!ITEM.test(x) && !HEAD.test(x) && !FENCE.test(x) && !isTable(i)) own.push(x.trimStart()); else break;
          }
          items.push(blocks(own));
          let k = i; while (k < lines.length && !lines[k]!.trim()) k++;
          m = ITEM.exec(lines[k] ?? ''); if (same(m)) i = k;
        }
        out.push({ t: 'list', start: ordered ? parseInt(item[2]!, 10) : null, items });
      } else {
        const para = [l.trim()]; i++;
        // A number begins a list inside a paragraph only when it is 1: other lines that begin with one are part of a sentence.
        for (let x = lines[i]; x?.trim() && !HEAD.test(x) && !FENCE.test(x) && !isTable(i) && !/^ *(-|1[.)]) +\S/.test(x); x = lines[i]) { para.push(x.trim()); i++; }
        out.push({ t: 'para', of: inline(para.join(' ')) });
      }
    }
    return out;
  };
  return blocks(source.replace(/\r\n?/g, '\n').split('\n'));
}

/** Where the files of the documents are in the app. */
const PAGES: Readonly<Record<string, string>> = { 'PILOT.md': 'pilot', 'OPERATIONS.md': 'operation', 'DEVELOPMENT.md': 'developers', 'CONTRACT.md': 'contract' };
export const placeIn = (id: string, at: string) => '/docs/' + id + (at ? '?at=' + encodeURIComponent(at) : '');
/** The page of a link in a document, an address outside, or null when the file is not in the app. */
export function target(to: string, id: string): { page: string } | { outside: string } | null {
  if (/^https:\/\//.test(to)) return { outside: to };
  const [path = '', at = ''] = to.split('#');
  if (!path) return { page: placeIn(id, at) };
  const found = /^(?:\.\.?\/)*(?:docs\/)?([A-Z]+\.md)$/.exec(path)?.[1];
  return found && PAGES[found] ? { page: placeIn(PAGES[found], at) } : null;
}
