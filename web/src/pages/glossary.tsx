import { useFilter } from '../lib/useFind';
import { useState } from 'react';
import { atLeast } from '../lib/access';
import { del, post } from '../lib/api';
import { classificationName, LANGUAGE_CODES, languageName } from '../lib/format';
import { useT } from '../lib/i18n';
import { invalidate, useAction, usePaged } from '../lib/query';
import { useParam } from '../lib/router';
import { CLASSIFICATIONS, type Classification, type GlossaryTerm } from '../lib/types';
import { useDepartments } from '../ui/ai';
import { Button, ClassBadge, Confirm, Dialog, Empty, ErrorNote, Form, Loading, More, PageHead, SelectField, Table, TextField } from '../ui/kit';

const searchable = (x: GlossaryTerm) => [x.term, ...Object.values(x.translations), x.note].join(' ');

export default function Glossary() {
  const t = useT();
  const depts = useDepartments();
  const [asked, setAsked] = useParam('department');
  const mine = (depts.data?.items ?? []).filter((d) => d.my_role);
  const d = mine.find((x) => x.id === asked) ?? mine[0];
  const q = usePaged<GlossaryTerm>(d ? '/glossary?department_id=' + d.id : null);
  const [adding, setAdding] = useState(false);
  const [drop, setDrop] = useState<GlossaryTerm | null>(null);
  const [find, setFind] = useState('');
  const shown = useFilter(q.items, find, searchable);
  const can = atLeast(d?.my_role, 'operator');
  if (!depts.data) return <Loading />;
  const add = can && <Button kind="primary" icon="plus" onClick={() => setAdding(true)}>{t('Add a term', 'Tambah istilah')}</Button>;
  return (
    <div className="page">
      <PageHead title={t('Glossary', 'Glosari')} lead={t('Names, places and terms the AI should spell and translate your way.', 'Nama, tempat dan istilah yang perlu dieja dan diterjemah AI mengikut cara anda.')} actions={q.items?.length ? add : undefined} />
      {mine.length > 1 && <div className="filters"><SelectField label={t('Department', 'Jabatan')} value={d?.id} onChange={(e) => setAsked(e.target.value)}>{mine.map((x) => <option key={x.id} value={x.id}>{x.name}</option>)}</SelectField></div>}
      {!!q.items?.length && <TextField type="search" autoComplete="off" label={t('Find in loaded terms', 'Cari dalam istilah yang dimuatkan')} value={find} onChange={(e) => setFind(e.target.value)} />}
      {find && !shown.length && <p role="status">{t('Nothing matches.', 'Tiada yang sepadan.')}</p>}
      {q.error && <ErrorNote error={q.error} retry={q.reload} />}
      {!q.items ? !q.error && <Loading /> : q.items.length ? <><Table caption={t('Glossary', 'Glosari')} rows={shown} rowKey={(x) => x.id} columns={[
        { head: t('Term', 'Istilah'), main: true, cell: (x) => <span lang={x.language}>{x.term}</span> }, { head: t('Language', 'Bahasa'), cell: (x) => languageName(x.language) },
        { head: t('In other languages', 'Dalam bahasa lain'), cell: (x) => Object.entries(x.translations).map(([l, v]) => <span key={l} className="gloss"><span className="muted">{languageName(l)}:</span> <span lang={l}>{v}</span></span>) }, { head: t('Classification', 'Pengelasan'), cell: (x) => <ClassBadge c={x.classification} /> }, { head: t('Note', 'Nota'), cell: (x) => x.note ?? '' },
        ...(can ? [{ head: t('Change', 'Ubah'), cell: (x: GlossaryTerm) => <Button small onClick={() => setDrop(x)}>{t('Remove', 'Buang')}<span className="sr"> {x.term}</span></Button> }] : []) ]} /><More next={q.next} busy={q.busy} load={q.loadMore} /></>
        : <Empty title={t('No terms yet', 'Belum ada istilah')} action={add || undefined}>{t('Start with names the machine keeps getting wrong.', 'Mulakan dengan nama yang sering silap dieja mesin.')}</Empty>}
      {adding && d && <AddTerm department={d.id} onClose={() => setAdding(false)} />}
      {drop && <Confirm title={t('Remove this term', 'Buang istilah ini')} action={t('Remove', 'Buang')} danger onClose={() => setDrop(null)} onDone={async () => { await del('/glossary/' + drop.id); invalidate('/glossary'); }}><p>{t('Text already transcribed does not change.', 'Teks yang telah ditranskripsi tidak berubah.')}</p></Confirm>}
    </div>
  );
}
function AddTerm({ department, onClose }: { department: string; onClose: () => void }) {
  const t = useT();
  const [term, setTerm] = useState(''), [language, setLanguage] = useState('ms'), [note, setNote] = useState(''), [level, setLevel] = useState<Classification>('internal');
  const [tr, setTr] = useState<Record<string, string>>({});
  const save = useAction(async () => { await post('/glossary', { department_id: department, term: term.trim(), language, translations: Object.fromEntries(Object.entries(tr).filter(([l, v]) => v.trim() && l !== language).map(([l, v]) => [l, v.trim()])), note: note.trim() || null, classification: level }); invalidate('/glossary'); onClose(); });
  return (
    <Dialog title={t('Add a term', 'Tambah istilah')} onClose={onClose}>
      <Form busy={save.busy} onSubmit={(e) => { e.preventDefault(); void save.run(); }}>
        <TextField label={t('Term, spelled correctly', 'Istilah, dengan ejaan yang betul')} required lang={language} value={term} onChange={(e) => setTerm(e.target.value)} />
        <SelectField label={t('Language', 'Bahasa')} value={language} onChange={(e) => setLanguage(e.target.value)}>{LANGUAGE_CODES.map((l) => <option key={l} value={l}>{languageName(l)}</option>)}</SelectField>
        {['ms', 'en', 'zh', 'ta'].filter((l) => l !== language).map((l) => <TextField key={l} label={t('In ', 'Dalam bahasa ') + languageName(l) + t(' (optional)', ' (pilihan)')} lang={l} value={tr[l] ?? ''} onChange={(e) => setTr({ ...tr, [l]: e.target.value })} />)}
        <SelectField label={t('Classification', 'Pengelasan')} hint={t('Terms are sent to the AI together with the material. One that is more sensitive than your department lets AI have is left out.', 'Istilah dihantar kepada AI bersama bahan. Istilah yang lebih sensitif daripada yang dibenarkan jabatan untuk AI akan ditinggalkan.')} value={level} onChange={(e) => setLevel(e.target.value as Classification)}>{CLASSIFICATIONS.map((c) => <option key={c} value={c}>{classificationName(c)}</option>)}</SelectField>
        <TextField label={t('Note (optional)', 'Nota (pilihan)')} value={note} onChange={(e) => setNote(e.target.value)} />
        <ErrorNote error={save.error} />
        <div className="dialog-actions"><Button onClick={onClose}>{t('Cancel', 'Batal')}</Button><Button type="submit" kind="primary" busy={save.busy}>{t('Add', 'Tambah')}</Button></div>
      </Form>
    </Dialog>
  );
}
