import { useRef, useState } from 'react';
import { post } from '../lib/api';
import { groupBy } from '../lib/group';
import { useT } from '../lib/i18n';
import { useGet } from '../lib/query';
import { Link } from '../lib/router';
import { onLeave } from '../lib/session';
import { clock } from '../lib/timing';
import type { Page, SearchHit, Workspace } from '../lib/types';
import { useDepartments } from '../ui/ai';
import { Button, ErrorNote, Notice, PageHead, SelectField, TextField } from '../ui/kit';
import { Signs } from '../ui/signs';

function Marked({ text, find }: { text: string; find: string }) {
  const parts: { t: string; hit: boolean }[] = [];
  const low = text.toLowerCase(), f = find.toLowerCase();
  let at = 0;
  while (f) { const i = low.indexOf(f, at); if (i < 0) break; if (i > at) parts.push({ t: text.slice(at, i), hit: false }); parts.push({ t: text.slice(i, i + f.length), hit: true }); at = i + f.length; }
  parts.push({ t: text.slice(at), hit: false });
  return parts.map((p, i) => (p.hit ? <mark key={i}><Signs text={p.t} /></mark> : <span key={i}><Signs text={p.t} /></span>));
}
/** The server gives no more passages than this of one item. */
const FEW = 5;
interface Found { items: SearchHit[]; truncated: boolean; unsearched?: number }
interface Kept { workspace: string; typed: string; dept: string; asked: string; found: Found | null }
const NOTHING: Kept = { workspace: '', typed: '', dept: '', asked: '', found: null };
// Words that were looked for can name people. They stay in memory, for coming back from an item, and never enter the address.
let kept = NOTHING;
onLeave(() => { kept = NOTHING; });

export default function Search() {
  const t = useT();
  const [s, setS] = useState(kept);
  const [busy, setBusy] = useState(false), [error, setError] = useState<unknown>(null);
  const turn = useRef(0);
  const depts = useDepartments(), cases = useGet<Page<Workspace>>('/workspaces');
  const keep = (change: Partial<Kept>) => { kept = { ...kept, ...change }; setS(kept); };
  const find = async (words: string, dept: string, workspace = s.workspace) => {
    const mine = ++turn.current;
    setBusy(true); setError(null);
    try {
      const found = await post<Found>('/search', { q: words, ...(workspace ? { workspace_id: workspace } : {}), ...(dept ? { department_id: dept } : {}) });
      if (mine === turn.current) keep({ asked: words, found });
    } catch (e) { if (mine === turn.current) { keep({ asked: words, found: null }); setError(e); } }
    if (mine === turn.current) setBusy(false);
  };
  const d = s.found, groups = groupBy(d?.items ?? [], (h) => h.item_id), passages = (d?.items ?? []).filter((h) => h.segment_id).length;
  return (
    <div className="page">
      <PageHead title={t('Search', 'Cari')} lead={t('Looks through the titles and the original text of the items you may open, not through translations and statements.', 'Mencari dalam tajuk dan teks asal item yang boleh anda buka, bukan dalam terjemahan dan pernyataan.')} />
      <form className="search-form" role="search" onSubmit={(e) => { e.preventDefault(); if (s.typed.trim().length >= 2) void find(s.typed.trim(), s.dept); }}>
        <TextField label={t('Words to find', 'Perkataan yang dicari')} type="search" autoComplete="off" required minLength={2} autoFocus value={s.typed} onChange={(e) => keep({ typed: e.target.value })} />
        {(depts.data?.items.length ?? 0) > 1 && <SelectField label={t('Department', 'Jabatan')} value={s.dept} onChange={(e) => { keep({ dept: e.target.value, workspace: '' }); if (s.asked) void find(s.asked, e.target.value, ''); }}><option value="">{t('All', 'Semua')}</option>{depts.data!.items.map((x) => <option key={x.id} value={x.id}>{x.name}</option>)}</SelectField>}
        {!!cases.data?.items.length && <SelectField label={t('Case or project', 'Kes atau projek')} value={s.workspace} onChange={(e) => { keep({ workspace: e.target.value }); if (s.asked) void find(s.asked, s.dept, e.target.value); }}><option value="">{t('All', 'Semua')}</option>{cases.data.items.filter((w) => !s.dept || w.department_id === s.dept).map((w) => <option key={w.id} value={w.id}>{w.name}</option>)}</SelectField>}
        <Button type="submit" kind="primary" icon="search" busy={busy}>{t('Search', 'Cari')}</Button>
      </form>
      <ErrorNote error={error} />
      {d && (
        <div className="stack">
          <p role="status">{!d.items.length ? t('Nothing found. Try fewer words, or the spelling used in the recording.', 'Tiada yang ditemui. Cuba kurangkan perkataan, atau ejaan yang digunakan dalam rakaman.')
            : passages ? t('Found in ' + passages + (passages === 1 ? ' passage' : ' passages') + ' of ' + groups.size + (groups.size === 1 ? ' item.' : ' items.'), 'Ditemui dalam ' + passages + ' petikan daripada ' + groups.size + ' item.')
              : t('Found in the title of ' + groups.size + (groups.size === 1 ? ' item.' : ' items.'), 'Ditemui dalam tajuk ' + groups.size + ' item.')}</p>
          {!!d.unsearched && <Notice>{t(d.unsearched + ' older items were not searched. Choose a case to search less.', d.unsearched + ' item lama tidak dicari. Pilih kes untuk mengecilkan carian.')}</Notice>}
          {d.truncated && !d.unsearched && <Notice>{t('There is more than could be searched at once. Add a word or choose a department.', 'Terdapat lebih banyak daripada yang boleh dicari serentak. Tambah perkataan atau pilih jabatan.')}</Notice>}
          {[...groups.values()].some((all) => all.length >= FEW) && <p className="muted" data-testid="first-few">{t('Of each item, the first ' + FEW + ' passages are listed.', 'Bagi setiap item, ' + FEW + ' petikan pertama disenaraikan.')}</p>}
          {[...groups].map(([id, all]) => {
            const hits = all.filter((h) => h.segment_id);
            return (
              <section key={id} className="hits"><h2><Link href={'/items/' + id}>{all[0]!.title}</Link> {all[0]!.similar && <span className="tag">{t('similar spelling', 'ejaan serupa')}</span>}</h2>
                {hits.length ? <ul>{hits.map((h) => <li key={h.segment_id}><Link href={'/items/' + id + '?at=' + h.segment_id}>{h.start_ms !== null && <span className="tnum hit-time">{clock(h.start_ms)}</span>}<span><Marked text={h.snippet} find={s.asked} /></span></Link></li>)}</ul>
                  : <p className="muted">{t('Only the title matches', 'Hanya tajuk yang sepadan')}</p>}</section>
            );
          })}
        </div>
      )}
    </div>
  );
}
