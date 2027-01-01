import { useFilter } from '../lib/useFind';
import { useEffect, useState } from 'react';
import { atLeast } from '../lib/access';
import { patch, qs } from '../lib/api';
import { classificationName, itemStatusName, kindName } from '../lib/format';
import { useT } from '../lib/i18n';
import { invalidate, useGet, usePaged } from '../lib/query';
import { useSave } from '../lib/typed';
import { Link, navigate, useParam } from '../lib/router';
import { onLeave } from '../lib/session';
import { CLASSIFICATIONS, type Batch, type ItemKind, type ItemStatus, type ItemSummary, type Page, type Workspace } from '../lib/types';
import { useDepartments } from '../ui/ai';
import { BatchList } from '../ui/batches';
import { GrantTable } from '../ui/grants';
import { Icon } from '../ui/icons';
import { ItemList } from '../ui/items';
import { Button, Check, Dialog, Empty, ErrorNote, Form, MoreTyped, LinkButton, Load, Loading, More, Notice, PageHead, Section, SelectField, TextField, toast } from '../ui/kit';

const STATUSES: ItemStatus[] = ['needs_review', 'certified', 'processing', 'uploaded', 'failed', 'disposed'];
const KINDS: ItemKind[] = ['audio', 'video', 'document', 'image', 'web'];
// Typed words can name people, so they are kept in memory, not in the address, and are never sent to the server.
const typedFor = new Map<string, string>();
onLeave(() => typedFor.clear());

const searchable = (x: ItemSummary) => x.title;

export default function WorkspacePage({ params }: { params: Record<string, string> }) {
  const t = useT();
  const q = useGet<Page<Workspace>>('/workspaces');
  return <Load page q={q}>{(d) => { const w = d.items.find((x) => x.id === params.id); return w ? <View key={w.id} w={w} /> : <div className="page"><PageHead title={t('Nothing to open here', 'Tiada apa-apa untuk dibuka di sini')} back={{ href: '/workspaces', label: t('Cases and projects', 'Kes dan projek') }} /><Notice>{t('This does not exist, or you do not have access to it.', 'Ini tidak wujud, atau anda tiada akses kepadanya.')}</Notice></div>; }}</Load>;
}
function View({ w }: { w: Workspace }) {
  const t = useT();
  const depts = useDepartments();
  const [status, setStatus] = useParam('status'), [kind, setKind] = useParam('kind'), [c, setC] = useParam('class'), [batch, setBatch] = useParam('batch');
  const from = useGet<Batch>(batch ? '/batches/' + batch : null);
  const [typed, setTyped] = useState(typedFor.get(w.id) ?? ''), [partly, setPartly] = useState<unknown>(null);
  const text = typed.trim().toLowerCase(), type = (v: string) => { typedFor.set(w.id, v); setTyped(v); setPartly(null); };
  const [edit, setEdit] = useState(false);
  const list = usePaged<ItemSummary>('/items' + qs({ workspace_id: w.id, status, kind, classification: c, batch_id: batch }));
  // Titles are compared here, so the rest of the list is needed first.
  useEffect(() => { if (text && list.next && !list.busy && !partly) list.loadMore().catch(setPartly); }, [text, list, partly]);
  const matches = useFilter(list.items, text, searchable);
  const shown = text ? matches : list.items, looking = !!text && !!list.next && !partly;
  const admin = atLeast(w.my_role, 'admin'), operator = atLeast(w.my_role, 'operator') && !w.closed;
  const filtered = !!(status || kind || c || text || batch);
  const add = operator && <LinkButton kind="primary" icon="plus" href={'/add?workspace=' + w.id}>{t('Add a recording or file', 'Tambah rakaman atau fail')}</LinkButton>;
  return (
    <div className="page">
      <PageHead title={w.name} tab={t('Case or project', 'Kes atau projek')} back={{ href: '/workspaces', label: t('Cases and projects', 'Kes dan projek') }} actions={<>{add}{admin && <Button icon="edit" onClick={() => setEdit(true)}>{t('Change', 'Ubah')}</Button>}<LinkButton icon="chart" href={'/dashboard?workspace=' + w.id}>{t('Dashboard', 'Papan pemuka')}</LinkButton></>}>
        <div className="item-facts"><span className="muted">{[w.kind === 'case' ? t('Case', 'Kes') : t('Project', 'Projek'), w.reference, depts.data?.items.find((d) => d.id === w.department_id)?.name].filter(Boolean).join(', ')}</span>{w.sealed && <span className="tag"><Icon name="lock" size={14} />{t('Sealed', 'Dimeterai')}</span>}{w.closed && <span className="tag">{t('Closed', 'Ditutup')}</span>}</div>
      </PageHead>
      {(w.item_count > 0 || filtered) && (
        <form className="filters" role="search" onSubmit={(e) => e.preventDefault()}>
          <TextField label={t('Title contains', 'Tajuk mengandungi')} type="search" autoComplete="off" value={typed} onChange={(e) => type(e.target.value)} />
          <SelectField label={t('State', 'Status')} value={status} onChange={(e) => setStatus(e.target.value)}><option value="">{t('All', 'Semua')}</option>{STATUSES.map((s) => <option key={s} value={s}>{itemStatusName(s)}</option>)}</SelectField>
          <SelectField label={t('Kind', 'Jenis')} value={kind} onChange={(e) => setKind(e.target.value)}><option value="">{t('All', 'Semua')}</option>{KINDS.map((s) => <option key={s} value={s}>{kindName(s)}</option>)}</SelectField>
          <SelectField label={t('Classification', 'Pengelasan')} value={c} onChange={(e) => setC(e.target.value)}><option value="">{t('All', 'Semua')}</option>{CLASSIFICATIONS.map((s) => <option key={s} value={s}>{classificationName(s)}</option>)}</SelectField>
        </form>
      )}
      {batch ? <div className="actions" data-testid="of-batch"><span>{t('Only items of the batch ', 'Hanya item daripada kelompok ')}<Link href={'/batches/' + batch}>{from.data?.name ?? '…'}</Link></span><Button small onClick={() => setBatch('')}>{t('Show all items', 'Papar semua item')}</Button></div> : <BatchList workspace={w.id} />}
      {list.error && <ErrorNote error={list.error} retry={list.reload} />}
      {!!partly && <ErrorNote error={partly} retry={() => setPartly(null)} />}
      {!shown ? !list.error && <Loading /> : shown.length ? <><ItemList items={shown} />{looking ? <Loading /> : <More next={text ? null : list.next} busy={list.busy} load={list.loadMore} />}</>
        : looking ? <Loading />
        : filtered ? <Empty title={t('Nothing matches', 'Tiada yang sepadan')} action={<Button onClick={() => { type(''); navigate('/workspaces/' + w.id, { replace: true }); }}>{t('Show everything', 'Papar semua')}</Button>} />
          : <Empty title={t('Nothing here yet', 'Belum ada apa-apa di sini')} action={add || undefined}>{t('Add a recording, a video or a document. Echoes turns it into text you can check.', 'Tambah rakaman, video atau dokumen. Echoes menukarnya kepada teks yang boleh anda semak.')}</Empty>}
      {admin && <Section title={t('Who has access to this', 'Siapa ada akses kepada ini')} lead={w.sealed ? t('Sealed: only the people listed here can open it.', 'Dimeterai: hanya orang yang disenaraikan di sini boleh membukanya.') : t('People with access to the department can open it too.', 'Orang yang ada akses kepada jabatan juga boleh membukanya.')}><GrantTable scope="workspace" id={w.id} canEdit /></Section>}
      {edit && <EditWorkspace w={w} onClose={() => setEdit(false)} />}
    </div>
  );
}
const formOf = (w: Workspace) => ({ name: w.name, reference: w.reference ?? '', sealed: w.sealed, closed: w.closed });
function EditWorkspace({ w, onClose }: { w: Workspace; onClose: () => void }) {
  const t = useT();
  const [f, setF] = useState(() => formOf(w)), [base, setBase] = useState(f), [moved, setMoved] = useState(false);
  // Somebody else saved it meanwhile. What nobody touched here follows, so that saving never opens a case that they have sealed.
  const now = formOf(w), news = (Object.keys(now) as (keyof typeof now)[]).filter((k) => now[k] !== base[k]);
  if (news.length) {
    const follow = news.filter((k) => f[k] === base[k]);
    setBase(now); setF({ ...f, ...Object.fromEntries(follow.map((k) => [k, now[k]])) });
    if (follow.some((k) => k === 'sealed' || k === 'closed')) setMoved(true);
  }
  const save = useSave(f, async (x) => { await patch('/workspaces/' + w.id, { ...(x.name !== base.name ? { name: x.name.trim() } : {}), ...(x.reference !== base.reference ? { reference: x.reference.trim() || null } : {}), ...(x.sealed !== base.sealed ? { sealed: x.sealed } : {}), ...(x.closed !== base.closed ? { closed: x.closed } : {}) }); invalidate('/workspaces'); toast(t('Saved', 'Disimpan')); }, onClose);
  return (
    <Dialog title={t('Change this case or project', 'Ubah kes atau projek ini')} onClose={onClose}>
      <Form onSubmit={(e) => { e.preventDefault(); void save.run(); }}>
        <TextField label={t('Name', 'Nama')} required value={f.name} onChange={(e) => setF({ ...f, name: e.target.value })} />
        <TextField label={t('Reference number (optional)', 'Nombor rujukan (pilihan)')} value={f.reference} onChange={(e) => setF({ ...f, reference: e.target.value })} />
        {moved && <Notice tone="warn" live title={t('Somebody else changed this meanwhile', 'Orang lain telah mengubah ini sementara itu')}>{t('The boxes below show how it is now.', 'Kotak di bawah menunjukkan keadaannya sekarang.')}</Notice>}
        <Check label={t('Sealed', 'Dimeterai')} hint={t('Only people given access to this case can open it.', 'Hanya orang yang diberi akses kepada kes ini boleh membukanya.')} checked={f.sealed} onChange={(e) => setF({ ...f, sealed: e.target.checked })} />
        <Check label={t('Closed', 'Ditutup')} hint={t('Nothing new can be added. Everything stays readable.', 'Tiada yang baharu boleh ditambah. Semuanya masih boleh dibaca.')} checked={f.closed} onChange={(e) => setF({ ...f, closed: e.target.checked })} />
        <ErrorNote error={save.error} /><MoreTyped on={save.more} />
        <div className="dialog-actions"><Button onClick={onClose}>{t('Cancel', 'Batal')}</Button><Button type="submit" kind="primary" busy={save.busy}>{t('Save', 'Simpan')}</Button></div>
      </Form>
    </Dialog>
  );
}
