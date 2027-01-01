import { useState } from 'react';
import { atLeast } from '../lib/access';
import { patch, post } from '../lib/api';
import { languageName } from '../lib/format';
import { useT } from '../lib/i18n';
import { invalidate, useGet } from '../lib/query';
import { useSave } from '../lib/typed';
import type { Department, HeaderField, Page, Template } from '../lib/types';
import { useDepartments } from '../ui/ai';
import { AreaField, Button, Check, Choice, Dialog, ErrorNote, Form, MoreTyped, Load, PageHead, Section, SelectField, Table, TextField } from '../ui/kit';

export default function Templates() {
  const t = useT();
  const q = useGet<Page<Template>>('/templates');
  const depts = useDepartments();
  const [open, setOpen] = useState<{ template: Template | null; copy: boolean } | null>(null);
  const mine = (depts.data?.items ?? []).filter((d) => atLeast(d.my_role, 'admin'));
  const add = mine.length > 0 && <Button kind="primary" icon="plus" onClick={() => setOpen({ template: null, copy: false })}>{t('New form', 'Borang baharu')}</Button>;
  const table = (rows: Template[], caption: string) => <Table caption={caption} rows={rows} rowKey={(x) => x.id} columns={[
    { head: t('Form', 'Borang'), main: true, cell: (x) => x.name }, { head: t('Language', 'Bahasa'), cell: (x) => languageName(x.language) }, { head: t('Layout', 'Susunan'), cell: (x) => (x.style === 'qa' ? t('Questions and answers', 'Soal jawab') : t('Continuous text', 'Teks berterusan')) },
    { head: t('Particulars', 'Butiran'), cell: (x) => x.header_fields.map((f) => f.label).join(', ') },
    { head: t('Change', 'Ubah'), cell: (x) => (x.built_in ? mine.length > 0 && <Button small onClick={() => setOpen({ template: x, copy: true })}>{t('Copy', 'Salin')}<span className="sr"> {x.name}</span></Button> : mine.some((d) => d.id === x.department_id) && <Button small onClick={() => setOpen({ template: x, copy: false })}>{t('Change', 'Ubah')}<span className="sr"> {x.name}</span></Button>) }]} />;
  return (
    <div className="page">
      <PageHead title={t('Statement forms', 'Borang pernyataan')} lead={t('The particulars, opening and closing words of a statement. A locked statement keeps the form it was made with.', 'Butiran, kata pembuka dan penutup pernyataan. Pernyataan yang dikunci mengekalkan borang asalnya.')} actions={add} />
      <Load q={q}>{(d) => { const own = d.items.filter((x) => !x.built_in); return <>{own.length > 0 && <Section title={t('Your forms', 'Borang anda')}>{table(own, t('Your forms', 'Borang anda'))}</Section>}<Section title={t('Built in', 'Terbina dalam')}>{table(d.items.filter((x) => x.built_in), t('Built in', 'Terbina dalam'))}</Section></>; }}</Load>
      {open && <Edit from={open.template} copy={open.copy} departments={mine} onClose={() => setOpen(null)} />}
    </div>
  );
}
function Edit({ from, copy, departments, onClose }: { from: Template | null; copy: boolean; departments: Department[]; onClose: () => void }) {
  const t = useT();
  const id = from && !copy ? from.id : null;
  const [f, setF] = useState(() => ({ department_id: from?.department_id ?? departments[0]!.id, name: from ? from.name + (copy ? t(' (copy)', ' (salinan)') : '') : '', language: from?.language ?? 'ms', style: from?.style ?? 'qa', opening: from?.opening ?? '', closing: from?.closing ?? '' }));
  const [fields, setFields] = useState<HeaderField[]>(from?.header_fields ?? [{ key: 'field_1', label: '', required: true }]);
  /** To take a particular away or add one is a change that no control shows. */
  const [was] = useState(fields);
  const save = useSave({ f, fields }, async () => {
    const body = { name: f.name.trim(), language: f.language, opening: f.opening, closing: f.closing, header_fields: fields.filter((x) => x.label.trim()).map((x) => ({ ...x, label: x.label.trim() })) };
    if (id) await patch('/templates/' + id, body); else await post('/templates', { ...body, department_id: f.department_id, style: f.style });
    invalidate('/templates');
  }, onClose);
  const next = () => { let n = fields.length + 1; while (fields.some((x) => x.key === 'field_' + n)) n++; return 'field_' + n; };
  return (
    <Dialog title={id ? t('Change the form', 'Ubah borang') : t('New form', 'Borang baharu')} onClose={onClose} wide held={JSON.stringify(fields) !== JSON.stringify(was)}>
      <Form busy={save.busy && !id} onSubmit={(e) => { e.preventDefault(); void save.run(); }}>
        <TextField label={t('Name', 'Nama')} required value={f.name} onChange={(e) => setF({ ...f, name: e.target.value })} />
        <div className="form-row">
          <SelectField label={t('Language', 'Bahasa')} value={f.language} onChange={(e) => setF({ ...f, language: e.target.value })}>{['ms', 'en', 'zh', 'ta'].map((l) => <option key={l} value={l}>{languageName(l)}</option>)}</SelectField>
          {departments.length > 1 && !id && <SelectField label={t('Department', 'Jabatan')} value={f.department_id} onChange={(e) => setF({ ...f, department_id: e.target.value })}>{departments.map((d) => <option key={d.id} value={d.id}>{d.name}</option>)}</SelectField>}
        </div>
        {id ? <p className="hint">{t('Layout: ', 'Susunan: ')}{f.style === 'qa' ? t('Questions and answers', 'Soal jawab') : t('Continuous text', 'Teks berterusan')}. {t('To use another layout, make a new form.', 'Untuk susunan lain, buat borang baharu.')}</p> : <Choice label={t('Layout', 'Susunan')} value={f.style} onChange={(style) => setF({ ...f, style })} options={[{ value: 'qa', label: t('Questions and answers', 'Soal jawab') }, { value: 'narrative', label: t('Continuous text', 'Teks berterusan') }]} />}
        <fieldset className="plain-set"><legend>{t('Particulars to fill in', 'Butiran untuk diisi')}</legend>
          <ul className="field-list">{fields.map((x, i) => <li key={x.key}><TextField label={t('Particular ', 'Butiran ') + (i + 1)} value={x.label} onChange={(e) => setFields(fields.map((y) => (y.key === x.key ? { ...y, label: e.target.value } : y)))} /><Button icon="trash" kind="quiet" aria-label={t('Remove particular ', 'Buang butiran ') + (i + 1)} onClick={() => setFields(fields.filter((y) => y.key !== x.key))} /><Check label={t('Must be filled in', 'Wajib diisi')} checked={x.required} onChange={(e) => setFields(fields.map((y) => (y.key === x.key ? { ...y, required: e.target.checked } : y)))} /></li>)}</ul>
          <Button small icon="plus" onClick={() => setFields([...fields, { key: next(), label: '', required: false }])}>{t('Add a particular', 'Tambah butiran')}</Button></fieldset>
        <AreaField label={t('Opening words', 'Kata pembuka')} value={f.opening} onChange={(e) => setF({ ...f, opening: e.target.value })} />
        <AreaField label={t('Closing words', 'Kata penutup')} value={f.closing} onChange={(e) => setF({ ...f, closing: e.target.value })} />
        <ErrorNote error={save.error} /><MoreTyped on={save.more} />
        <div className="dialog-actions"><Button onClick={onClose}>{t('Cancel', 'Batal')}</Button><Button type="submit" kind="primary" busy={save.busy}>{t('Save', 'Simpan')}</Button></div>
      </Form>
    </Dialog>
  );
}
