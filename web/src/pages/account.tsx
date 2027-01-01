import { useState } from 'react';
import { ApiError, del, post, put } from '../lib/api';
import { ago, dateTime, roleName, scopeName } from '../lib/format';
import { useLang, useT } from '../lib/i18n';
import { invalidate, useAction, useGet } from '../lib/query';
import { useSession } from '../lib/session';
import { setTheme, useThemeChoice, type ThemeChoice } from '../lib/theme';
import type { Enrolment, Page, Session, StepUpProof, Workspace } from '../lib/types';
import { useDepartments } from '../ui/ai';
import { CodeInput, StepUp } from '../ui/code';
import { Button, Choice, Dialog, ErrorNote, Facts, Form, Load, Loading, Notice, PageHead, Section, Table, TextField, toast } from '../ui/kit';
import { PasswordPair } from '../ui/password';
import { EnrolHelp } from '../ui/qr';

/** "Chrome on Windows" out of a user-agent string; good enough to recognise a device by. */
export function deviceName(ua: string): string {
  const b = /Edg\//.test(ua) ? 'Edge' : /Firefox\//.test(ua) ? 'Firefox' : /Chrome\//.test(ua) ? 'Chrome' : /Safari\//.test(ua) ? 'Safari' : ua.split('/')[0]!.slice(0, 30);
  const o = /Android/.test(ua) ? 'Android' : /iPhone|iPad/.test(ua) ? 'iOS' : /Windows/.test(ua) ? 'Windows' : /Mac OS/.test(ua) ? 'macOS' : /Linux/.test(ua) ? 'Linux' : '';
  return o ? b + ', ' + o : b;
}
export default function Account() {
  const t = useT();
  const { me, signOut } = useSession();
  const { lang, setLang } = useLang();
  const theme = useThemeChoice();
  const depts = useDepartments(), spaces = useGet<Page<Workspace>>('/workspaces');
  const [pass, setPass] = useState(false);
  const out = useAction(signOut);
  const parts = [{ id: 'look', label: t('Language and look', 'Bahasa dan paparan') }, ...(me.sso ? [] : [{ id: 'password', label: t('Password', 'Kata laluan') }, { id: 'second-step', label: t('Second step of sign-in', 'Langkah kedua log masuk') }]), { id: 'devices', label: t('Where you are signed in', 'Di mana anda log masuk') }, { id: 'about', label: t('Who you are and what you can do', 'Siapa anda dan apa yang boleh anda lakukan') }];
  return (
    <div className="page narrow">
      <PageHead title={t('My account', 'Akaun saya')} lead={me.user.display_name + ', ' + me.user.email} actions={<Button icon="leave" busy={out.busy} onClick={() => void out.run()}>{t('Sign out', 'Log keluar')}</Button>}>
        <nav className="on-page" aria-label={t('On this page', 'Di halaman ini')}><ul>{parts.map((p) => <li key={p.id}><a href={'#' + p.id} onClick={(e) => { e.preventDefault(); const at = document.getElementById(p.id); at?.scrollIntoView(); at?.focus({ preventScroll: true }); }}>{p.label}</a></li>)}</ul></nav>
      </PageHead>
      <Section id="look" title={parts[0]!.label}>
        <Choice label={t('Language', 'Bahasa')} value={lang} onChange={setLang} options={[{ value: 'en', label: 'English' }, { value: 'ms', label: 'Bahasa Malaysia' }]} />
        <Choice<ThemeChoice> label={t('Brightness', 'Kecerahan')} value={theme} onChange={setTheme} options={[{ value: 'system', label: t('Same as this device', 'Sama seperti peranti ini') }, { value: 'light', label: t('Light', 'Cerah') }, { value: 'dark', label: t('Dark', 'Gelap') }]} />
      </Section>
      {!me.sso && <><Section id="password" title={t('Password', 'Kata laluan')}><div><Button onClick={() => setPass(true)}>{t('Change password', 'Tukar kata laluan')}</Button></div></Section><SecondStep /></>}
      <Devices />
      <Section id="about" title={t('Who you are and what you can do', 'Siapa anda dan apa yang boleh anda lakukan')} lead={t('An administrator sets this.', 'Ini ditetapkan oleh pentadbir.')}>
        <div className="panel"><Facts rows={[[t('Name', 'Nama'), me.user.display_name], [t('Email', 'E-mel'), me.user.email], [t('What you can do', 'Apa yang boleh anda lakukan'), me.grants.length ? <ul key="g">{me.grants.map((g, i) => <li key={i}>{roleName(g.role)}: {g.scope === 'platform' ? scopeName('platform') : g.scope === 'department' ? depts.data?.items.find((d) => d.id === g.department_id)?.name ?? scopeName('department') : spaces.data?.items.find((w) => w.id === g.workspace_id)?.name ?? scopeName('workspace')}</li>)}</ul> : t('Nothing yet. Ask your department admin.', 'Belum ada. Tanya pentadbir jabatan anda.')]]} /></div>
      </Section>
      {pass && <ChangePassword onClose={() => setPass(false)} />}
    </div>
  );
}
function SecondStep() {
  const t = useT();
  const { me, refresh } = useSession();
  const [stage, setStage] = useState<{ enrol: Enrolment; code: string; prove: boolean; wrong: boolean } | null>(null);
  const begin = useAction(async () => setStage({ enrol: await post<Enrolment>('/me/mfa/totp/begin'), code: '', prove: false, wrong: false }));
  const app = me.user.mfa_method === 'totp';
  return (
    <Section id="second-step" title={t('Second step of sign-in', 'Langkah kedua log masuk')}>
      {app ? <p>{t('You use an authenticator app. If you lose your phone, ask an administrator to reset it.', 'Anda menggunakan aplikasi pengesah. Jika telefon anda hilang, minta pentadbir menetapkannya semula.')}</p> : <>
        <p>{t('A code is sent to your email. An authenticator app is safer: it works when email is down, and someone who gets into your mailbox still cannot sign in.', 'Kod dihantar ke e-mel anda. Aplikasi pengesah lebih selamat: ia berfungsi walaupun e-mel tergendala, dan orang yang memasuki peti mel anda tetap tidak boleh log masuk.')}</p>
        <div><Button kind="primary" icon="shield" busy={begin.busy} onClick={() => void begin.run()}>{t('Use an authenticator app', 'Guna aplikasi pengesah')}</Button></div></>}
      <ErrorNote error={begin.error} />
      {stage && !stage.prove && (
        <Dialog title={t('Use an authenticator app', 'Guna aplikasi pengesah')} onClose={() => setStage(null)}>
          <form onSubmit={(e) => { e.preventDefault(); setStage({ ...stage, prove: true }); }}>
            <EnrolHelp enrol={stage.enrol} />
            {stage.wrong && <Notice tone="danger" live title={t('The code from the new app was not right', 'Kod daripada aplikasi baharu tidak betul')}>{t('Type the code the app shows now. Your old method still works.', 'Taip kod yang dipaparkan aplikasi sekarang. Cara lama anda masih berfungsi.')}</Notice>}
            <p>{t('Then type the code the app shows:', 'Kemudian taip kod yang dipaparkan aplikasi:')}</p>
            <CodeInput value={stage.code} onChange={(code) => setStage({ ...stage, code })} onFull={() => {}} />
            <div className="dialog-actions"><Button onClick={() => setStage(null)}>{t('Cancel', 'Batal')}</Button><Button type="submit" kind="primary" disabled={stage.code.length !== 6}>{t('Continue', 'Teruskan')}</Button></div>
          </form>
        </Dialog>
      )}
      {stage?.prove && <StepUp title={t('Confirm with your old method', 'Sahkan dengan cara lama anda')} action={t('Switch to the app', 'Tukar kepada aplikasi')} held onClose={() => setStage((s) => (s?.prove ? null : s))} onProof={async (step_up: StepUpProof) => {
        try { await put('/me/mfa', { method: 'totp', code: stage.code, step_up }); } catch (e) {
          // The app's code changes every 30 seconds, so it may be the one that went stale.
          if (e instanceof ApiError && e.code === 'invalid_totp') { setStage({ ...stage, code: '', prove: false, wrong: true }); return; }
          throw e;
        }
        toast(t('From now on, sign in with the app', 'Mulai sekarang, log masuk dengan aplikasi')); await refresh();
      }} />}
    </Section>
  );
}
function Devices() {
  const t = useT();
  const q = useGet<Page<Session>>('/me/sessions');
  const [error, setError] = useState<unknown>(null);
  return (
    <Section id="devices" title={t('Where you are signed in', 'Di mana anda log masuk')} lead={t('If you do not recognise one, sign it out and change your password.', 'Jika ada yang tidak dikenali, log keluarkannya dan tukar kata laluan anda.')}>
      <ErrorNote error={error} />
      {!q.data && q.loading ? <Loading /> : <Load q={q}>{(d) => <Table caption={t('Devices', 'Peranti')} rows={d.items} rowKey={(s) => s.id} columns={[{ head: t('Device', 'Peranti'), main: true, cell: (s) => deviceName(s.user_agent) }, { head: t('Address', 'Alamat'), cell: (s) => s.ip }, { head: t('Signed in', 'Log masuk'), cell: (s) => dateTime(s.created_at) }, { head: t('Last used', 'Terakhir digunakan'), cell: (s) => ago(s.last_seen_at) },
        { head: t('Change', 'Ubah'), cell: (s) => (s.current ? <span className="muted">{t('This device', 'Peranti ini')}</span> : <Button small onClick={() => void del('/me/sessions/' + s.id).then(() => invalidate('/me/sessions'), setError)}>{t('Sign out', 'Log keluar')}<span className="sr"> {deviceName(s.user_agent)}</span></Button>) }]} />}</Load>}
    </Section>
  );
}
function ChangePassword({ onClose }: { onClose: () => void }) {
  const t = useT();
  const [current, setCurrent] = useState(''), [next, setNext] = useState('');
  const save = useAction(async () => { await post('/me/password', { current, new: next }); toast(t('Password changed', 'Kata laluan ditukar')); invalidate('/me/sessions'); onClose(); });
  return (
    <Dialog title={t('Change password', 'Tukar kata laluan')} onClose={onClose}>
      <Form busy={save.busy} onSubmit={(e) => { e.preventDefault(); void save.run(); }}>
        <TextField label={t('Password you use now', 'Kata laluan sekarang')} type="password" autoComplete="current-password" required value={current} onChange={(e) => setCurrent(e.target.value)} />
        <PasswordPair value={next} onChange={setNext} />
        <Notice>{t('Your other devices are signed out.', 'Peranti anda yang lain akan dilog keluar.')}</Notice>
        <ErrorNote error={save.error} />
        <div className="dialog-actions"><Button onClick={onClose}>{t('Cancel', 'Batal')}</Button><Button type="submit" kind="primary" busy={save.busy}>{t('Change password', 'Tukar kata laluan')}</Button></div>
      </Form>
    </Dialog>
  );
}
