import { Fragment, useState } from 'react';
import { isOutdated, put } from '../../lib/api';
import { atLeast } from '../../lib/access';
import { speakerRoleName } from '../../lib/format';
import { useT } from '../../lib/i18n';
import { invalidate, setCached } from '../../lib/query';
import { useSave } from '../../lib/typed';
import type { Item, Speaker, SpeakerRole } from '../../lib/types';
import { Button, Dialog, ErrorNote, Field, Form, MoreTyped, Notice, toast } from '../../ui/kit';
import { speakerName, speakerSlot } from './model';

const ROLES: SpeakerRole[] = ['officer', 'witness', 'interpreter', 'other'];

/** Names are given once here and change everywhere in the item. */
export function Speakers({ item, own }: { item: Item; own: (names: readonly Speaker[]) => void }) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const can = item.status === 'needs_review' && atLeast(item.my_role, 'operator');
  const unnamed = item.speakers.some((s) => !s.name);
  return (
    <div className="speakers">
      <ul aria-label={t('Speakers', 'Penutur')}>{item.speakers.map((s) => <li key={s.label}><span className={'who-dot s' + speakerSlot(item, s.label)} aria-hidden="true" /><span>{speakerName(item, s.label)}{s.role && <span className="muted"> ({speakerRoleName(s.role).toLocaleLowerCase()})</span>}</span></li>)}</ul>
      {can && <Button small icon="people" onClick={() => setOpen(true)}>{unnamed ? t('Name the speakers', 'Namakan penutur') : t('Change names', 'Tukar nama')}</Button>}
      {open && <SpeakerDialog item={item} own={own} onClose={() => setOpen(false)} />}
    </div>
  );
}
function SpeakerDialog({ item, own, onClose }: { item: Item; own: (names: readonly Speaker[]) => void; onClose: () => void }) {
  const t = useT();
  /** What was typed here, with the speaker as he was called then. Nobody else's change is written over without being seen. */
  const [mine, setMine] = useState<Readonly<Record<string, { name: string | null; role: SpeakerRole | null; seen: Speaker }>>>({});
  const list = item.speakers.map((s) => { const m = mine[s.label]; return m ? { ...s, name: m.name, role: m.role } : s; });
  const same = (a: Pick<Speaker, 'name' | 'role'>, b: Pick<Speaker, 'name' | 'role'>) => (a.name?.trim() || null) === b.name && a.role === b.role;
  const theirs = (s: Speaker) => { const m = mine[s.label], now = item.speakers.find((x) => x.label === s.label)!; return m && now.revision !== m.seen.revision && !same(m, now) ? now : null; };
  const set = (s: Speaker, c: Partial<Pick<Speaker, 'name' | 'role'>>) => setMine((was) => ({ ...was, [s.label]: { ...(was[s.label] ?? { name: s.name, role: s.role, seen: s }), ...c } }));
  const drop = (label: string) => setMine((was) => Object.fromEntries(Object.entries(was).filter(([k]) => k !== label)));
  const typed = Object.entries(mine).map(([label, m]) => [label, m.name, m.role] as const), open = list.some(theirs);
  const save = useSave(typed, async () => {
    let now: Item;
    try { now = await put<Item>('/items/' + item.id + '/speakers', list.map((s) => ({ label: s.label, name: s.name?.trim() || null, role: s.role, expected_revision: mine[s.label]?.seen.revision ?? s.revision }))); } catch (e) {
      if (isOutdated(e)) invalidate('/items/' + item.id);
      throw e;
    }
    const names = now.speakers;
    setMine((was) => Object.fromEntries(Object.entries(was).map(([k, m]) => [k, { ...m, seen: names.find((x) => x.label === k) ?? m.seen }])));
    own(names);
    setCached<Item>('/items/' + item.id, (d) => ({ ...d, speakers: names }));
    invalidate('/items/' + item.id);
    toast(t('Names saved', 'Nama disimpan'));
  }, onClose);
  return (
    <Dialog title={t('Who is speaking?', 'Siapa yang bercakap?')} onClose={onClose}>
      <Form onSubmit={(e) => { e.preventDefault(); if (!open) void save.run(); }}>
        <p>{t('Each name is used everywhere in this item.', 'Setiap nama digunakan di seluruh item ini.')}</p>
        {list.map((s) => { const now = theirs(s); return (
          <Fragment key={s.label}><div className="speaker-row">
            <span className={'who-dot s' + speakerSlot(item, s.label)} aria-hidden="true" />
            <Field label={speakerName({ speakers: [] }, s.label) ?? ''}>{(p) => <input {...p} autoComplete="off" value={s.name ?? ''} placeholder={t('Name', 'Nama')} onChange={(e) => set(s, { name: e.target.value })} />}</Field>
            <Field label={t('Role', 'Peranan')}>{(p) => <select {...p} value={s.role ?? ''} onChange={(e) => set(s, { role: (e.target.value || null) as SpeakerRole | null })}><option value="">{t('Not set', 'Belum ditetapkan')}</option>{ROLES.map((r) => <option key={r} value={r}>{speakerRoleName(r)}</option>)}</select>}</Field>
          </div>
          {now && <div data-testid="name-moved"><Notice tone="warn" live title={t('Somebody else changed this meanwhile', 'Orang lain telah mengubah ini sementara itu')} actions={<><Button small onClick={() => { save.clear(); drop(s.label); }}>{t('Use theirs', 'Guna yang mereka')}</Button><Button small kind="quiet" onClick={() => { save.clear(); setMine((was) => ({ ...was, [s.label]: { ...was[s.label]!, seen: now } })); }}>{t('Keep mine', 'Kekalkan yang saya')}</Button></>}>{t('It is now: ', 'Sekarang: ')}{speakerName({ speakers: [now] }, s.label)}{now.role && ' (' + speakerRoleName(now.role).toLocaleLowerCase() + ')'}</Notice></div>}</Fragment>
        ); })}
        <ErrorNote error={save.error} /><MoreTyped on={save.more} />
        <div className="dialog-actions"><Button onClick={onClose}>{t('Cancel', 'Batal')}</Button><Button type="submit" kind="primary" busy={save.busy} disabled={open}>{t('Save names', 'Simpan nama')}</Button></div>
      </Form>
    </Dialog>
  );
}
