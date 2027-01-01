// Files that a person chose or dropped, also whole folders, and which of them a batch still waits for.
import { CLASSIFICATIONS, type BatchFile, type Classification } from './types';

export interface Picked { file: File; /** Where it lay in the folder that was chosen. The bare name when no folder was. */ path: string }
/** From here on the files are sent as one batch, with a page of its own. */
export const MANY = 10;
/** The server takes no more in one batch. */
export const MOST = 1000;

/** What the server reads, by the ending of the name (crates/api/src/routes/files.rs). */
const READS = new Set('mp3 wav m4a aac ogg oga opus flac wma amr webm mp4 m4v mov mkv avi mpg mpeg 3gp docx pptx xlsx pdf txt md markdown html htm srt vtt png jpg jpeg webp tif tiff bmp'.split(' '));
export const ACCEPT = 'audio/*,video/*,image/png,image/jpeg,' + [...READS].map((x) => '.' + x).join(',');
/** Notes that systems leave in folders. Nobody chose them, so nobody is told of them. */
const OWN = /^(\.|~\$|thumbs\.db$|desktop\.ini$)/i;
const ORDER = new Intl.Collator('en', { numeric: true });
export type LeftOut = { path: string; why: 'type' | 'empty' };
export function sortOut(list: readonly Picked[]): { good: Picked[]; left: LeftOut[] } {
  const good: Picked[] = [], left: LeftOut[] = [];
  for (const p of list) {
    if (list.length > 1 && OWN.test(p.file.name)) continue;
    const why = !READS.has(p.file.name.split('.').pop()!.toLowerCase()) ? 'type' : p.file.size === 0 ? 'empty' : null;
    if (why) left.push({ path: p.path, why }); else good.push(p);
  }
  // A folder comes in the order of the disk. People look for page 2 before page 10.
  if (good.some((p) => p.path.includes('/'))) good.sort((a, b) => ORDER.compare(a.path, b.path));
  return { good, left };
}
export const fromInput = (files: FileList | null): Picked[] => [...(files ?? [])].map((file) => ({ file, path: file.webkitRelativePath || file.name }));

/** Everything that was dropped, with what is inside folders. The entries have to be asked for before anything is awaited. */
export async function fromDrop(d: DataTransfer): Promise<Picked[]> {
  const entries = [...d.items].filter((x) => x.kind === 'file').map((x) => x.webkitGetAsEntry()), files = [...d.files];
  if (entries.some((e) => !e)) return files.map((file) => ({ file, path: file.name }));
  const out: Picked[] = [];
  const walk = async (e: FileSystemEntry): Promise<void> => {
    if (e.isFile) { const file = await new Promise<File>((ok, no) => { (e as FileSystemFileEntry).file(ok, no); }); out.push({ file, path: e.fullPath.replace(/^\//, '') }); return; }
    const r = (e as FileSystemDirectoryEntry).createReader();
    // It hands them out a hundred at a time, until it hands out none.
    for (;;) { const some = await new Promise<FileSystemEntry[]>((ok, no) => { r.readEntries(ok, no); }); if (!some.length) return; for (const x of some) await walk(x); }
  };
  for (const e of entries) await walk(e!);
  return out;
}

export const wants = (f: BatchFile) => f.state === 'missing' || f.send_again;
export interface Matched { send: { file: File; row: BatchFile }[]; /** They are in the batch and have arrived. */ there: number; /** Several in the batch have this name and size, and nothing says which one it is. */ unsure: string[]; /** They are not in the batch. */ others: number }
/** Under which classifications these files go. Each has that of its row in the batch, whatever is chosen on a page. */
export const levelsOf = (rows: readonly BatchFile[]): Classification[] => CLASSIFICATIONS.filter((c) => rows.some((r) => r.classification === c));
/**
 * Finds the files of a batch among those that were chosen again: by where they lay in the folder, otherwise by name and size, and then only
 * when no other file has the same. A file in the wrong place would be read as another one.
 */
export function match(rows: readonly BatchFile[], picked: readonly Picked[]): Matched {
  const byPath = new Map<string, BatchFile[]>(), byName = new Map<string, BatchFile[]>(), key = (name: string, size: number) => name + '/' + size;
  const put = (m: Map<string, BatchFile[]>, k: string, r: BatchFile) => { const l = m.get(k); if (l) l.push(r); else m.set(k, [r]); };
  for (const r of rows) if (r.filename !== null) { put(byName, key(r.filename, r.size), r); if (r.reference) put(byPath, key(r.reference, r.size), r); }
  const twins = new Map<string, number>(); for (const p of picked) { const k = key(p.file.name, p.file.size); twins.set(k, (twins.get(k) ?? 0) + 1); }
  const out: Matched = { send: [], there: 0, unsure: [], others: 0 }, used = new Set<string>();
  for (const p of picked) {
    const k = key(p.file.name, p.file.size), names = byName.get(k) ?? [], exact = p.path.includes('/') ? byPath.get(key(p.path, p.file.size)) ?? [] : [];
    const row = exact.length === 1 ? exact[0]! : names.length === 1 && twins.get(k) === 1 ? names[0]! : null;
    if (!names.length) out.others++;
    else if (!row) { if (names.some(wants)) out.unsure.push(p.path); else out.there++; }
    else if (used.has(row.id)) continue;
    else { used.add(row.id); if (wants(row)) out.send.push({ file: p.file, row }); else out.there++; }
  }
  // In the order of the batch, so that what was interrupted comes first and is finished, whatever order the disk gives.
  out.send.sort((a, b) => a.row.n - b.row.n);
  return out;
}
