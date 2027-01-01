import { useEffect, useMemo, useRef, useState } from 'react';
import { atLeast } from '../lib/access';
import { post } from '../lib/api';
import { filesOf, sendBatch, unsentBatches } from '../lib/batch';
import { classificationName, dateTime, languageName, MAIN_TARGETS, num, otherTargets, targetAdvice } from '../lib/format';
import { groupBy } from '../lib/group';
import { newId } from '../lib/id';
import { fromDrop, levelsOf, MANY, match, MOST, sortOut, type Matched, type Picked } from '../lib/picked';
import { useT } from '../lib/i18n';
import { invalidate, useAction, useGet } from '../lib/query';
import { navigate, useParam } from '../lib/router';
import { recorder } from '../lib/recorder';
import { useSession } from '../lib/session';
import { clock } from '../lib/timing';
import { CLASSIFICATIONS, type Batch, type Classification, type Item, type Page, type Workspace } from '../lib/types';
import { missingIn } from '../lib/capture';
import { uploadFile, uploadRecording, useUploads } from '../lib/uploads';
import { ApiError } from '../lib/api';
import { getRecording, setDestination, whose, type Destination, type Recording } from '../lib/vault';
import { AiNotice, useDepartments, useVerdict } from '../ui/ai';
import { Destined } from '../ui/batches';
import { Flaws, OnThisDevice } from '../ui/device';
import { Button, Check, Choice, Empty, ErrorNote, Form, LinkButton, Load, Notice, PageHead, SelectField, TextField, toast } from '../ui/kit';
import { LanguagePick } from '../ui/languages';
import { PickButtons, PickedList } from '../ui/pick';
import { RecorderPanel, useRecorder } from '../ui/recorder';

const NONE: readonly Picked[] = [];
type How = 'file' | 'record' | 'web';
export default function Add() {
  const q = useGet<Page<Workspace>>('/workspaces');
  return <Load q={q}>{(d) => <AddForm spaces={d.items.filter((w) => atLeast(w.my_role, 'operator') && !w.closed)} />}</Load>;
}

type Found = Matched & { batch: Batch };
const NOTHING: readonly Found[] = [];
/** Somebody comes back after the browser was closed and chooses the same files again: then only what has not arrived is offered. Names and sizes
    can be the same in every case, so only the batches of the case that is chosen are looked at, and without a case none. */
function useKnown(picked: readonly Picked[], workspace: string) {
  const [known, setKnown] = useState<{ found: readonly Found[]; of: readonly Picked[]; at: string } | null>(null);
  useEffect(() => {
    if (!picked.length || !workspace) return;
    let live = true;
    void (async () => {
      // All of them are asked, because the oldest may be the one that was left. Which one it is when several fit, only the person knows.
      const found: Found[] = [];
      for (const batch of await unsentBatches()) {
        if (batch.workspace_id !== workspace) continue;
        const m = match(await filesOf(batch.id), picked); if (!live) return;
        if (m.send.length) found.push({ ...m, batch });
      }
      if (live) setKnown({ found: found.sort((a, b) => b.send.length - a.send.length), of: picked, at: workspace });
    })().catch(() => { if (live) setKnown({ found: NOTHING, of: picked, at: workspace }); /* The files can be sent as new ones. */ });
    return () => { live = false; };
  }, [picked, workspace]);
  return known?.of === picked && known.at === workspace ? { looking: false, known: known.found } : { looking: picked.length > 0 && !!workspace, known: NOTHING };
}
function AddForm({ spaces }: { spaces: Workspace[] }) {
  const t = useT();
  const { me } = useSession();
  const [how, setHow] = useParam('how', 'file');
  const [wanted] = useParam('workspace');
  const [recId, setRecId] = useParam('recording');
  const depts = useDepartments();
  const rec = useRecorder();
  const [saved, setSaved] = useState<Recording | null>(null);
  /** Why the recording that the address names is not here: it waits for somebody else, it is gone, or this device could not be asked. */
  const [absent, setAbsent] = useState<'other' | 'none' | { error: unknown } | null>(null), [tries, setTries] = useState(0);
  const filled = useRef<string | null>(null);
  const [workspace, setWorkspace] = useState(() => (spaces.some((s) => s.id === wanted) ? wanted : spaces.length === 1 ? spaces[0]!.id : ''));
  const [title, setTitle] = useState('');
  const [picked, setPicked] = useState<Classification | null>(null), [missing, setMissing] = useState(false);
  const [langs, setLangs] = useState<string[]>(['ms', 'en']);
  const [second, setSecond] = useState<boolean | null>(null);
  const [into, setInto] = useState<string[]>([]);
  const [began, setBegan] = useState(0);
  const [chosen, setChosen] = useState<readonly Picked[]>([]), { good: list, left } = useMemo(() => sortOut(chosen), [chosen]), files = useMemo(() => list.map((p) => p.file), [list]);
  // Many files go as one batch. Its name is that of the folder, until somebody types another.
  const many = how === 'file' && list.length >= MANY, over1000 = many && list.length > MOST, [named, setNamed] = useState<string | null>(null);
  const folder = list[0]?.path.split('/')[0] ?? '', name = named ?? (many && list.every((p) => p.path.startsWith(folder + '/')) ? folder : t(num(list.length) + ' files, ', num(list.length) + ' fail, ') + dateTime(new Date(began).toISOString()));
  const { known, looking } = useKnown(how === 'file' ? list : NONE, workspace);
  const pick = (p: readonly Picked[]) => { setBegan(Date.now()); setChosen(p); };
  /** The same request is sent under the same number, so a lost answer never makes a second batch. */
  const number = useRef({ for: '', id: '' });
  const [url, setUrl] = useState('');
  const [over, setOver] = useState(false), [unread, setUnread] = useState(false);
  const space = spaces.find((s) => s.id === workspace);
  const dept = depts.data?.items.find((d) => d.id === space?.department_id);
  // The person decides how sensitive it is. Nothing is chosen for them unless their department said so.
  const c = picked ?? dept?.settings.default_classification ?? null;
  const translation = useVerdict(space?.department_id ?? null, c ?? 'public', 'translate');
  const verdict = useVerdict(space?.department_id ?? null, c ?? 'public');
  const secondOn = second ?? dept?.settings.second_opinion ?? false;
  const sound = how === 'record' || files.length === 0 || files.some((f) => /^(audio|video)\//.test(f.type));

  const flawed = !!saved && (!!saved.stopped || missingIn(saved).length > 0);
  const finished = rec.state === 'done' ? rec.id : null;
  const recording = ['starting', 'recording', 'paused', 'saving'].includes(rec.state);
  // One that stopped by itself stands here instead of a fresh start, until somebody has said that they have seen it.
  const ups = useUploads(), halted = !recording && rec.stopped && !ups.some((u) => u.recordingId === rec.stopped!.id) ? rec.stopped.id : null;
  const loadId = recId || finished || halted;
  useEffect(() => {
    setSaved((x) => (x && x.id === loadId ? x : null));
    if (!loadId) return;
    let live = true;
    // The address may come from a time when somebody else was signed in here: only a recording of this account is opened, and nothing is told of another.
    void getRecording(me.user.id, loadId).then(async (r) => {
      const found = r ? null : await whose(me.user.id, loadId);
      if (!live) return;
      setAbsent(recId && !r?.chunks ? (found === 'other' ? 'other' : 'none') : null);
      if (recId && !r?.chunks) setRecId('');
      setSaved(r?.chunks ? r : null);
      // Once only: the list of cases is loaded again now and then, and what was typed meanwhile stays.
      if (r?.destination && filled.current !== r.id) { filled.current = r.id; const d = r.destination; if (spaces.some((s) => s.id === d.workspace_id)) setWorkspace(d.workspace_id); setTitle(d.title); setPicked(d.classification); setLangs(d.language_hints); setInto(d.translate_to); setSecond(d.second_opinion); }
    }).catch((error: unknown) => { if (live) setAbsent({ error }); });
    return () => { live = false; };
  }, [loadId, recId, setRecId, me.user.id, spaces, tries]);

  const send = useAction(async () => {
    if (!c) { setMissing(true); document.querySelector<HTMLInputElement>('.level-choice input')?.focus(); return; }
    const dest: Destination = { workspace_id: workspace, title: title.trim(), classification: c, language_hints: langs, translate_to: into, second_opinion: secondOn };
    if (how === 'web') {
      const item = await post<Item>('/items/url', { workspace_id: workspace, url: url.trim(), classification: c });
      invalidate('/items');
      navigate('/items/' + item.id);
      return;
    }
    if (how === 'record') {
      if (!saved) return;
      // Where it goes is noted for after a reload. A device that is too full for that must still be able to send, because that is what makes room.
      await setDestination(me.user.id, saved.id, dest).catch((e: unknown) => { if (e instanceof ApiError) throw e; });
      if (!uploadRecording(me.user.id, saved, dest)) throw new ApiError(403, 'other_account', '');
      recorder.reset();
    } else if (many) {
      const body = { workspace_id: workspace, name: name.trim(), classification: c, language_hints: langs, options: { diarize: true, second_opinion: secondOn, translate_to: into }, files: list.map((p) => ({ filename: p.file.name, size: p.file.size, ...(p.path.includes('/') && p.path.length <= 200 ? { reference: p.path } : {}) })) }, same = JSON.stringify(body);
      if (number.current.for !== same) number.current = { for: same, id: newId() };
      const b = await post<Batch>('/batches', { ...body, reference: number.current.id }), rows = await filesOf(b.id);
      sendBatch(me.user.id, b, rows.filter((r) => r.state === 'missing').map((row) => ({ row, file: files[row.n - 1]! })));
      invalidate('/batches'); navigate('/batches/' + b.id, { force: true });
      return;
    } else files.forEach((f) => uploadFile(me.user.id, f, files.length > 1 ? { ...dest, title: '' } : dest));
    toast(t('Sending. You can carry on working.', 'Sedang dihantar. Anda boleh terus bekerja.'));
    navigate('/workspaces/' + workspace, { force: true });
  });
  const ready = !!workspace && !recording && (how === 'file' ? files.length > 0 && !looking && !over1000 && (!many || !!name.trim()) : how === 'record' ? !!saved : /^https:\/\/./.test(url.trim()));
  const groups = useMemo(() => groupBy(spaces, (s) => s.department_id), [spaces]);

  if (!spaces.length) {
    return <div className="page narrow"><PageHead title={t('Add a recording or file', 'Tambah rakaman atau fail')} /><Empty title={t('There is no open case or project to add to', 'Tiada kes atau projek terbuka untuk ditambah')} action={<LinkButton href="/workspaces">{t('Cases and projects', 'Kes dan projek')}</LinkButton>}>{t('Create one first, or ask your department admin.', 'Wujudkan dahulu, atau minta pentadbir jabatan anda.')}</Empty></div>;
  }
  return (
    <div className="page narrow">
      <PageHead title={t('Add a recording or file', 'Tambah rakaman atau fail')} />
      <Form busy={send.busy} held={how === 'file' && chosen.length > 0} className="form roomy" onSubmit={(e) => { e.preventDefault(); void send.run(); }}>
        <div data-now=""><Choice<How> label={t('What do you have?', 'Apa yang anda ada?')} value={how as How} disabled={recording} onChange={(v) => { setHow(v); if (v !== 'record') setRecId(''); }}
          options={[{ value: 'file', label: t('A file', 'Fail') }, { value: 'record', label: t('Record now', 'Rakam sekarang') }, { value: 'web', label: t('A web page', 'Laman web') }]} /></div>
        {how === 'file' && (
          <div className={'drop' + (over ? ' over' : '')} onDragOver={(e) => { e.preventDefault(); setOver(true); }} onDragLeave={() => setOver(false)} onDrop={(e) => { e.preventDefault(); setOver(false); void fromDrop(e.dataTransfer).then(pick, () => setUnread(true)); setUnread(false); }}>
            <PickButtons label={files.length ? t('Choose other files', 'Pilih fail lain') : t('Choose files', 'Pilih fail')} onPick={(p) => { setUnread(false); pick(p); }} />
            {unread && <p className="field-error" role="alert">{t('This browser could not read what was dropped. Choose the files with the button.', 'Pelayar ini tidak dapat membaca apa yang diletakkan. Pilih fail dengan butang.')}</p>}
            {chosen.length ? <PickedList picked={list} left={left} /> : <p className="muted">{t('Or drop them here. Audio, video, PDF, Word, Excel, PowerPoint, images and text.', 'Atau letakkan di sini. Audio, video, PDF, Word, Excel, PowerPoint, imej dan teks.')}</p>}
          </div>
        )}
        {over1000 && <Notice tone="warn" title={t('These are more than ' + num(MOST) + ' files', 'Ini lebih daripada ' + num(MOST) + ' fail')}>{t('Send them in several batches, for example folder by folder.', 'Hantarnya dalam beberapa kelompok, contohnya folder demi folder.')}</Notice>}
        {how === 'record' && absent && !saved && !recording && <div data-testid="absent">{typeof absent === 'object' ? <ErrorNote error={absent.error} retry={() => { setAbsent(null); setTries((n) => n + 1); }} />
          : absent === 'other' ? <Notice tone="warn" title={t('This recording belongs to someone else', 'Rakaman ini milik orang lain')}>{t('It is kept on this device and waits for them. Only they can send it, after signing in here.', 'Ia disimpan pada peranti ini dan menunggu pemiliknya. Hanya mereka boleh menghantarnya, selepas log masuk di sini.')}</Notice>
            : <Notice tone="warn">{t('This recording is no longer on this device. It may have been sent already.', 'Rakaman ini tiada lagi pada peranti ini. Ia mungkin telah dihantar.')}</Notice>}</div>}
        {how === 'record' && (saved && !recording ? <Notice tone={flawed ? 'warn' : 'good'} title={(saved.stopped ? t('This recording stopped by itself. Kept on this device: ', 'Rakaman ini terhenti sendiri. Disimpan pada peranti ini: ') : t('Recording kept on this device: ', 'Rakaman disimpan pada peranti ini: ')) + clock(saved.duration_ms)} actions={!recId && <Button small onClick={() => { if (saved.stopped) { setSaved(null); void recorder.again(me.user.id); } else recorder.reset(); }}>{saved.stopped ? t('Continue with a new recording', 'Teruskan dengan rakaman baharu') : t('Record another', 'Rakam lagi')}</Button>}><Flaws r={saved} />{t('Fill in the rest and send it.', 'Isi yang selebihnya dan hantar.')}</Notice> : <RecorderPanel owner={me.user.id} />)}
        {how === 'web' && <TextField label={t('Address of the page', 'Alamat laman')} type="url" inputMode="url" placeholder="https://" required value={url} onChange={(e) => setUrl(e.target.value)} hint={dept ? (dept.settings.url_import_hosts.length ? t('This department allows: ', 'Jabatan ini membenarkan: ') + dept.settings.url_import_hosts.join(', ') : t('This department has not allowed any websites yet. An admin can add them under Departments.', 'Jabatan ini belum membenarkan mana-mana laman. Pentadbir boleh menambahnya di Jabatan.')) : t('Starts with https://', 'Bermula dengan https://')} />}

        <SelectField label={t('Case or project', 'Kes atau projek')} required value={workspace} onChange={(e) => setWorkspace(e.target.value)}>
          <option value="">{t('Choose where it belongs', 'Pilih tempatnya')}</option>
          {[...groups].map(([d, list]) => <optgroup key={d} label={depts.data?.items.find((x) => x.id === d)?.name ?? t('Department', 'Jabatan')}>{list.map((s) => <option key={s.id} value={s.id}>{s.name}{s.reference ? ' (' + s.reference + ')' : ''}</option>)}</optgroup>)}
        </SelectField>
        {many && <TextField label={t('Name of this batch', 'Nama kelompok ini')} hint={t('The files are sent together and get a page where you can follow them. Do not use names of persons.', 'Fail dihantar bersama dan mendapat satu halaman untuk anda memantaunya. Jangan guna nama orang.')} required maxLength={200} value={name} onChange={(e) => setNamed(e.target.value)} />}
        {how !== 'web' && files.length < 2 && <TextField label={t('Title', 'Tajuk')} hint={t('Leave empty to use the file name.', 'Biarkan kosong untuk menggunakan nama fail.')} value={title} onChange={(e) => setTitle(e.target.value)} />}
        <div className="level-choice"><Choice<Classification> label={t('Classification', 'Pengelasan')} value={c ?? ''} onChange={setPicked} options={CLASSIFICATIONS.map((x) => ({ value: x, label: classificationName(x) }))} error={missing && !c ? t('Choose how sensitive this is.', 'Pilih tahap kerahsiaannya.') : null} /></div>
        {how !== 'web' && sound && <LanguagePick value={langs} onChange={setLangs} />}
        {how !== 'web' && (
          <details className="again"><summary>{t('More choices', 'Pilihan lain')}</summary>
            <div className="form more-choices">
              {sound && <Check label={t('Have a second model check the first', 'Minta model kedua menyemak yang pertama')} hint={t('Costs about twice as much. Words they hear differently are marked for you.', 'Kos kira-kira dua kali ganda. Perkataan yang didengar berbeza ditandakan untuk anda.')} checked={secondOn} onChange={(e) => setSecond(e.target.checked)} />}
              <fieldset className="choice targets"><legend>{t('Also translate into', 'Terjemah juga ke')}</legend>
                <div>{[...MAIN_TARGETS, ...into.filter((l) => !MAIN_TARGETS.includes(l))].map((l) =>
                  <label key={l}><input type="checkbox" checked={into.includes(l)} disabled={into.length >= 8 && !into.includes(l)} onChange={() => setInto(into.includes(l) ? into.filter((x) => x !== l) : [...into, l])} /><span>{languageName(l)}</span></label>)}
                  <select className="more-langs" aria-label={t('Other', 'Lain-lain')} value="" disabled={into.length >= 8} onChange={(e) => { if (e.target.value) setInto([...into, e.target.value]); }}>
                    <option value="">{t('Other', 'Lain-lain')}</option>
                    {otherTargets().filter((l) => !into.includes(l)).map((l) => <option key={l} value={l}>{languageName(l)}</option>)}
                  </select>
                </div>
                {into.some((l) => !MAIN_TARGETS.includes(l)) && <p className="hint">{targetAdvice()}</p>}
                {into.length >= 8 && <p className="hint">{t('You can choose up to eight languages.', 'Anda boleh memilih sehingga lapan bahasa.')}</p>}
              </fieldset>
            </div>
          </details>
        )}
        {/* Beside the button that would send them as new ones, and after the choices that it depends on. */}
        {looking && <p className="muted" role="status">{t('Checking whether these files belong to a batch that was interrupted.', 'Menyemak sama ada fail ini milik kelompok yang terganggu.')}</p>}
        {known.length > 0 && <div data-testid="known" className="known">
          {known.length > 1 && <p><strong>{t('These files fit ' + num(known.length) + ' batches that were interrupted. Choose the one they belong to.', 'Fail ini sepadan dengan ' + num(known.length) + ' kelompok yang terganggu. Pilih kelompok yang betul.')}</strong></p>}
          {known.map((k) => { const levels = levelsOf(k.send.map((x) => x.row)), n = k.send.length; return (
            <Notice key={k.batch.id} live={known.length === 1} title={n === 1 ? t('1 of these files is still missing in the batch ', '1 daripada fail ini belum sampai dalam kelompok ') + k.batch.name : t(num(n) + ' of these files are still missing in the batch ', num(n) + ' daripada fail ini belum sampai dalam kelompok ') + k.batch.name}
              actions={<Button small kind={known.length === 1 ? 'primary' : undefined} aria-label={known.length > 1 ? t('Send only what is missing', 'Hantar yang belum sampai sahaja') + ': ' + k.batch.name + ', ' + dateTime(k.batch.created_at) : undefined} onClick={() => { sendBatch(me.user.id, k.batch, k.send); navigate('/batches/' + k.batch.id, { force: true }); }}>{t('Send only what is missing', 'Hantar yang belum sampai sahaja')}</Button>}>
              <Destined workspace={k.batch.workspace_id} levels={levels} />
              {c && levels.some((x) => x !== c) && <p><strong>{t('This is not the classification that you have chosen above.', 'Ini bukan pengelasan yang anda pilih di atas.')}</strong></p>}
              <p>{t('Begun on ', 'Dimulakan pada ') + dateTime(k.batch.created_at) + '.'}{k.there > 0 && ' ' + t(num(k.there) + ' have arrived and are not sent again.', num(k.there) + ' telah sampai dan tidak dihantar semula.')}</p>
            </Notice>); })}
        </div>}
        {space && c && into.length > 0 && <AiNotice verdict={translation} c={c} what={t('Text for translation', 'Teks untuk terjemahan')} />}
        {space && c && <AiNotice verdict={verdict} c={c} what={how === 'record' ? t('This recording', 'Rakaman ini') : how === 'web' ? t('The page', 'Laman ini') : files.length > 1 ? t('These files', 'Fail-fail ini') : t('This file', 'Fail ini')} />}
        <ErrorNote error={send.error} />
        {send.error instanceof ApiError && send.error.file !== null && list[send.error.file - 1] && <p className="field-error">{t('It is about the file ', 'Ini tentang fail ')}{list[send.error.file - 1]!.path}</p>}
        <div className="form-actions"><Button type="submit" kind="primary" icon="upload" busy={send.busy} disabled={!ready}>{how === 'web' ? t('Fetch the page', 'Ambil laman') : t('Send', 'Hantar')}</Button></div>
      </Form>
      {how === 'record' && !recording && !saved && !recId && <OnThisDevice owner={me.user.id} />}
    </div>
  );
}
