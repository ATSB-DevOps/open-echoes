import { useFilter } from '../lib/useFind';
import { useState } from 'react';
import { atLeast, departmentRole } from '../lib/access';
import { post } from '../lib/api';
import { groupBy } from '../lib/group';
import { useT } from '../lib/i18n';
import { invalidate, useAction, useGet } from '../lib/query';
import { Link, navigate } from '../lib/router';
import { useSession } from '../lib/session';
import type { Page, Workspace } from '../lib/types';
import { useDepartments } from '../ui/ai';
import { Icon } from '../ui/icons';
import { Button, Check, Choice, Dialog, Empty, ErrorNote, Form, Load, PageHead, Section, SelectField, TextField } from '../ui/kit';

const searchable = (x: Workspace) => x.name + ' ' + (x.reference ?? '');

export default function Workspaces() {
  const t = useT();
  const { me } = useSession();
  const q = useGet<Page<Workspace>>('/workspaces'), depts = useDepartments();
  const [open, setOpen] = useState(false);
  const [find, setFind] = useState('');
  const shown = useFilter(q.data?.items, find, searchable);
  const mine = (depts.data?.items ?? []).filter((d) => atLeast(departmentRole(me, d.id), 'operator'));
  const button = mine.length > 0 && <Button kind="primary" icon="plus" onClick={() => setOpen(true)}>{t('New case or project', 'Kes atau projek baharu')}</Button>;
  return (
    <div className="page">
      <PageHead title={t('Cases and projects', 'Kes dan projek')} actions={button} />
      <Load q={q}>{(d) => {
        if (!d.items.length) return <Empty title={t('No cases or projects yet', 'Belum ada kes atau projek')} action={button || undefined}>{t('A case or project holds recordings, documents and statements that belong together.', 'Kes atau projek menyimpan rakaman, dokumen dan pernyataan yang berkaitan.')}</Empty>;
        const groups = groupBy(shown, (w) => w.department_id);
        return (
          <>
            {d.items.length > 8 && <TextField label={t('Find by name or reference', 'Cari mengikut nama atau rujukan')} type="search" autoComplete="off" value={find} onChange={(e) => setFind(e.target.value)} />}
            {[...groups].map(([id, list]) => (
              <Section key={id} title={depts.data?.items.find((x) => x.id === id)?.name ?? t('Department', 'Jabatan')}>
                <ul className="ledger">{(find.trim() ? list : list.sort((a, b) => Number(a.closed) - Number(b.closed))).map((w) => (
                  <li key={w.id}><div className="ledger-main"><Link href={'/workspaces/' + w.id}>{w.name}</Link><p className="muted small-text">{[w.kind === 'case' ? t('Case', 'Kes') : t('Project', 'Projek'), w.reference].filter(Boolean).join(', ')}</p></div>
                    {w.sealed && <span className="tag"><Icon name="lock" size={14} />{t('Sealed', 'Dimeterai')}</span>}{w.closed && <span className="tag">{t('Closed', 'Ditutup')}</span>}<span className="muted tnum">{t(w.item_count + (w.item_count === 1 ? ' item' : ' items'), w.item_count + ' item')}</span></li>
                ))}</ul>
              </Section>
            ))}
            {!shown.length && <p>{t('Nothing matches.', 'Tiada yang sepadan.')}</p>}
          </>
        );
      }}</Load>
      {open && <NewWorkspace departments={mine} onClose={() => setOpen(false)} />}
    </div>
  );
}
function NewWorkspace({ departments, onClose }: { departments: { id: string; name: string }[]; onClose: () => void }) {
  const t = useT();
  const [f, setF] = useState({ department_id: departments[0]?.id ?? '', kind: 'case' as 'case' | 'project', name: '', reference: '', sealed: false });
  const save = useAction(async () => { const w = await post<Workspace>('/workspaces', { ...f, name: f.name.trim(), reference: f.reference.trim() || null }); invalidate('/workspaces'); navigate('/workspaces/' + w.id); });
  return (
    <Dialog title={t('New case or project', 'Kes atau projek baharu')} onClose={onClose}>
      <Form busy={save.busy} onSubmit={(e) => { e.preventDefault(); void save.run(); }}>
        <Choice label={t('Kind', 'Jenis')} value={f.kind} onChange={(kind) => setF({ ...f, kind })} options={[{ value: 'case', label: t('Case', 'Kes') }, { value: 'project', label: t('Project', 'Projek') }]} />
        <TextField label={t('Name', 'Nama')} required value={f.name} onChange={(e) => setF({ ...f, name: e.target.value })} />
        <TextField label={t('Reference number (optional)', 'Nombor rujukan (pilihan)')} value={f.reference} onChange={(e) => setF({ ...f, reference: e.target.value })} />
        {departments.length > 1 && <SelectField label={t('Department', 'Jabatan')} value={f.department_id} onChange={(e) => setF({ ...f, department_id: e.target.value })}>{departments.map((d) => <option key={d.id} value={d.id}>{d.name}</option>)}</SelectField>}
        <Check label={t('Seal it', 'Meteraikannya')} hint={t('Only people given access to this case can open it. Access to the department is not enough.', 'Hanya orang yang diberi akses kepada kes ini boleh membukanya. Akses jabatan tidak mencukupi.')} checked={f.sealed} onChange={(e) => setF({ ...f, sealed: e.target.checked })} />
        <ErrorNote error={save.error} />
        <div className="dialog-actions"><Button onClick={onClose}>{t('Cancel', 'Batal')}</Button><Button type="submit" kind="primary" busy={save.busy}>{t('Create', 'Wujudkan')}</Button></div>
      </Form>
    </Dialog>
  );
}
