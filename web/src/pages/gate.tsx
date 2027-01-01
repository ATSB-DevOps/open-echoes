import { useEffect, useState, type ReactNode } from 'react';
import { ApiError, BASE, post } from '../lib/api';
import { useT } from '../lib/i18n';
import { useAction } from '../lib/query';
import { Link, navigate } from '../lib/router';
import type { Ending } from '../lib/session';
import { setTheme, useShownTheme } from '../lib/theme';
import type { LoginResult, Status } from '../lib/types';
import { CodeInput, Resend, SentTo } from '../ui/code';
import { Icon, Mark } from '../ui/icons';
import { Button, Choice, ErrorNote, Form, Notice, TextField } from '../ui/kit';
import { PasswordPair } from '../ui/password';
import { EnrolHelp } from '../ui/qr';
import { LanguageSwitch } from '../ui/shell';

/** One spoken phrase, then the same phrase twice more, each time fainter. */
function Echo() {
  const bars = [6, 14, 26, 44, 30, 58, 76, 40, 64, 34, 50, 22, 36, 16, 8];
  return (
    <svg className="echo" viewBox="0 0 470 110" aria-hidden="true">
      {[0, 1, 2].map((e) => <g key={e} opacity={[1, 0.5, 0.22][e]}>{bars.map((h, i) => { const k = h * [1, 0.72, 0.48][e]!; return <rect key={i} x={e * 158 + i * 10} y={55 - k / 2} width="4" height={k} rx="2" fill="currentColor" />; })}</g>)}
    </svg>
  );
}
function Gate({ children, title }: { children: ReactNode; title: string }) {
  const t = useT();
  const theme = useShownTheme();
  useEffect(() => { document.title = title + ' - Echoes'; }, [title]);
  return (
    <div className="gate">
      <header className="gate-cover">
        <span className="wordmark"><Mark size={34} />Echoes</span>
        <Echo />
        <p>{t('What was said, written down, checked by a person, and traceable to the second it was spoken.', 'Apa yang dituturkan, ditulis, disemak oleh manusia, dan boleh dijejak hingga ke saat ia dituturkan.')}</p>
      </header>
      <main className="gate-sheet">
        <div className="gate-form"><h1>{title}</h1>{children}</div>
        <div className="gate-tools"><LanguageSwitch /><Button kind="quiet" icon="eye" onClick={() => setTheme(theme === 'dark' ? 'light' : 'dark')}>{theme === 'dark' ? t('Light colours', 'Warna cerah') : t('Dark colours', 'Warna gelap')}</Button></div>
      </main>
    </div>
  );
}

function CodeStep({ step, onIn, onBack }: { step: LoginResult; onIn: () => Promise<void>; onBack: () => void }) {
  const t = useT();
  const [code, setCode] = useState('');
  const [sentTo, setSentTo] = useState(step.sent_to);
  const act = useAction(async (c: string) => { await post('/auth/code', { ticket: step.ticket, code: c }); await onIn(); });
  const go = async (c: string) => { if (!(await act.run(c))) setCode(''); };
  const enrol = step.next === 'enrol_totp' && step.totp_uri && step.totp_secret ? { totp_uri: step.totp_uri, totp_secret: step.totp_secret } : null;
  const dead = act.error instanceof ApiError && act.error.code === 'ticket_expired';
  return (
    <Gate title={enrol ? t('Link your authenticator app', 'Pautkan aplikasi pengesah anda') : step.next === 'email_code' ? t('Check your email', 'Semak e-mel anda') : t('Enter your code', 'Masukkan kod anda')}>
      <form className="form" onSubmit={(e) => { e.preventDefault(); if (code.length === 6) void go(code); }}>
        {enrol ? <EnrolHelp enrol={enrol} /> : <SentTo method={step.next === 'email_code' ? 'email' : 'totp'} to={sentTo} />}
        <CodeInput value={code} onChange={setCode} onFull={(c) => void go(c)} disabled={act.busy || dead} />
        <ErrorNote error={act.error} />
        <div className="form-actions">
          <Button type="submit" kind="primary" busy={act.busy} disabled={code.length !== 6}>{t('Continue', 'Teruskan')}</Button>
          <Button kind="quiet" onClick={onBack}>{t('Start again', 'Mula semula')}</Button>
        </div>
        {step.next === 'email_code' && !dead && <Resend after={step.resend_after_s ?? 60} send={async () => {
          const r = await post<{ sent_to?: string; resend_after_s?: number }>('/auth/code/resend', { ticket: step.ticket });
          if (r.sent_to) setSentTo(r.sent_to);
          return r.resend_after_s ?? 60;
        }} />}
      </form>
    </Gate>
  );
}

/** After single sign-on the API may still ask for its own code. It returns here with the ticket after the #. */
function fromSso(): LoginResult | null {
  const h = new URLSearchParams(location.hash.slice(1));
  const ticket = h.get('ticket'), next = h.get('next');
  if (!ticket || (next !== 'email_code' && next !== 'totp' && next !== 'enrol_totp')) return null;
  history.replaceState(null, '', location.pathname);
  const opt = (k: 'sent_to' | 'totp_uri' | 'totp_secret') => { const v = h.get(k); return v ? { [k]: v } : {}; };
  return { next, ticket, ...opt('sent_to'), ...opt('totp_uri'), ...opt('totp_secret') };
}

/** `back` is the person whose page lies underneath; the way to other pages then opens beside it. */
export function SignInPage({ status, ended, back, onIn }: { status: Status; ended: Ending | null; back?: string; onIn: () => Promise<void> }) {
  const t = useT();
  const [step, setStep] = useState<LoginResult | null>(fromSso);
  const [email, setEmail] = useState('');
  const [password, setPassword] = useState('');
  const failed = new URLSearchParams(location.search).get('signin_error');
  const act = useAction(async () => { const r = await post<LoginResult>('/auth/login', { email, password }); setPassword(''); setStep(r); });
  if (step) return <CodeStep step={step} onIn={onIn} onBack={() => setStep(null)} />;
  const aside = back ? { target: '_blank', rel: 'noopener' } : {};
  return (
    <Gate title={t('Sign in', 'Log masuk')}>
      {ended && <Notice tone="warn">{ended === 'idle' ? t('This page was not used for half an hour, or had no connection to Echoes for that long. It closed itself so that nobody else can see what is on it. ', 'Halaman ini tidak digunakan selama setengah jam, atau tiada sambungan ke Echoes selama itu. Ia ditutup sendiri supaya orang lain tidak dapat melihat isinya. ')
        : ended === 'apart' ? t('Echoes cannot be reached to confirm what may be shown here, so this page closed itself. ', 'Echoes tidak dapat dihubungi untuk mengesahkan apa yang boleh dipaparkan di sini, jadi halaman ini ditutup sendiri. ')
        : t('Your session ended because it was idle or was closed elsewhere. ', 'Sesi anda tamat kerana tidak aktif atau ditutup di tempat lain. ')}
        {back ? t('Sign in again as ' + back + ' to carry on where you were; what you typed is still here. If someone else signs in, it is lost.', 'Log masuk semula sebagai ' + back + ' untuk menyambung; apa yang anda taip masih ada. Jika orang lain log masuk, ia akan hilang.') : t('Sign in to carry on.', 'Log masuk untuk menyambung.')}</Notice>}
      {failed === 'sso_again' ? <Notice>{t('Your authenticator app is set up. Please sign in once more.', 'Aplikasi pengesah anda telah disediakan. Sila log masuk sekali lagi.')}</Notice> : failed && <Notice tone="danger">{failed === 'sso_not_fresh' ? t('The sign-in service let you through without asking who you are, and Echoes does not accept that. Ask your administrator to have it ask again each time Echoes sends someone to it.', 'Perkhidmatan log masuk membenarkan anda masuk tanpa bertanya siapa anda, dan Echoes tidak menerimanya. Minta pentadbir anda menetapkan supaya ia bertanya semula setiap kali Echoes menghantar seseorang kepadanya.') : failed === 'sso_email_unverified' ? t("Your organisation's sign-in service does not say that your e-mail address is confirmed. Ask your administrator.", 'Perkhidmatan log masuk organisasi anda tidak menyatakan bahawa alamat e-mel anda telah disahkan. Tanya pentadbir anda.') : t('Sign-in with your work account did not finish. Try again, or ask your administrator whether your account is set up for Echoes.', 'Log masuk dengan akaun kerja tidak selesai. Cuba lagi, atau tanya pentadbir sama ada akaun anda disediakan untuk Echoes.')}</Notice>}
      {status.mail.configured && !status.mail.working && <Notice tone="warn">{t('Email is not working at the moment, so emailed codes cannot be sent. You can still sign in with an authenticator app.', 'E-mel tidak berfungsi buat masa ini, jadi kod melalui e-mel tidak dapat dihantar. Anda masih boleh log masuk dengan aplikasi pengesah.')}</Notice>}
      {status.oidc_enabled && <><a className="btn primary" href={BASE + '/auth/oidc/start'} {...aside}><Icon name="key" /><span>{t('Sign in with your work account', 'Log masuk dengan akaun kerja')}</span></a><p className="muted">{t('Or use an Echoes password:', 'Atau guna kata laluan Echoes:')}</p></>}
      <Form busy={act.busy} className="form" onSubmit={(e) => { e.preventDefault(); void act.run(); }}>
        <TextField label={t('Email', 'E-mel')} type="email" autoComplete="username" required value={email} onChange={(e) => setEmail(e.target.value)} />
        <TextField label={t('Password', 'Kata laluan')} type="password" autoComplete="current-password" required value={password} onChange={(e) => setPassword(e.target.value)} />
        <ErrorNote error={act.error} />
        <div className="form-actions"><Button type="submit" kind={status.oidc_enabled ? 'plain' : 'primary'} busy={act.busy}>{t('Sign in', 'Log masuk')}</Button></div>
      </Form>
      <p><Link className="alone" href="/forgot" {...aside}>{t('Forgotten your password?', 'Lupa kata laluan?')}</Link></p>
    </Gate>
  );
}

export function ForgotPage() {
  const t = useT();
  const [email, setEmail] = useState('');
  const [sent, setSent] = useState(false);
  const act = useAction(async () => { await post('/auth/reset/request', { email }); setSent(true); });
  return (
    <Gate title={t('Reset your password', 'Tetapkan semula kata laluan')}>
      {sent ? (
        <div className="stack">
          <p>{t('If this address has an Echoes account that uses an authenticator app, a reset link is on its way to it.', 'Jika alamat ini mempunyai akaun Echoes yang menggunakan aplikasi pengesah, pautan tetapan semula sedang dihantar kepadanya.')}</p>
          <p>{t('If you sign in with emailed codes, no link is sent. Ask your administrator for one: that way, someone who gets into your mailbox cannot take over your account.', 'Jika anda log masuk dengan kod melalui e-mel, tiada pautan dihantar. Minta daripada pentadbir anda: dengan cara itu, orang yang memasuki peti e-mel anda tidak dapat mengambil alih akaun anda.')}</p>
        </div>
      ) : (
        <Form busy={act.busy} className="form" onSubmit={(e) => { e.preventDefault(); void act.run(); }}>
          <TextField label={t('Your email', 'E-mel anda')} type="email" autoComplete="username" required value={email} onChange={(e) => setEmail(e.target.value)} />
          <ErrorNote error={act.error} />
          <div className="form-actions"><Button type="submit" kind="primary" busy={act.busy}>{t('Send reset link', 'Hantar pautan')}</Button></div>
        </Form>
      )}
      <p><Link className="alone" href="/">{t('Back to sign in', 'Kembali ke log masuk')}</Link></p>
    </Gate>
  );
}

export function ResetPage() {
  const t = useT();
  const [token] = useState(() => location.hash.slice(1));
  const [password, setPassword] = useState('');
  const [done, setDone] = useState(false);
  const act = useAction(async () => { await post('/auth/reset/complete', { token, password }); history.replaceState(null, '', '/reset'); setPassword(''); setDone(true); });
  return (
    <Gate title={done ? t('Password changed', 'Kata laluan telah ditukar') : t('Choose a new password', 'Pilih kata laluan baharu')}>
      {done ? <><p>{t('You are signed out everywhere. Sign in with the new password; you will be asked for a code as usual.', 'Anda telah dilog keluar di semua tempat. Log masuk dengan kata laluan baharu; kod akan diminta seperti biasa.')}</p><div className="form-actions"><a className="btn primary" href="/">{t('Sign in', 'Log masuk')}</a></div></>
        : !token ? <Notice tone="danger">{t('This reset link is not complete. Open the whole link you were given.', 'Pautan ini tidak lengkap. Buka pautan penuh yang diberikan.')}</Notice> : (
          <Form busy={act.busy} className="form" onSubmit={(e) => { e.preventDefault(); void act.run(); }}>
            <PasswordPair value={password} onChange={setPassword} />
            <ErrorNote error={act.error} />
            <div className="form-actions"><Button type="submit" kind="primary" busy={act.busy}>{t('Change password', 'Tukar kata laluan')}</Button></div>
          </Form>
        )}
    </Gate>
  );
}

export function InvitePage({ onIn }: { onIn: () => Promise<void> }) {
  const t = useT();
  const [token] = useState(() => location.hash.slice(1));
  const [password, setPassword] = useState('');
  const [step, setStep] = useState<LoginResult | null>(null);
  const act = useAction(async () => { const r = await post<LoginResult>('/auth/invite/accept', { token, password }); history.replaceState(null, '', '/invite'); setStep(r); });
  const enter = async () => { navigate('/', { replace: true, force: true }); await onIn(); };
  if (step) return <CodeStep step={step} onIn={enter} onBack={() => navigate('/', { force: true })} />;
  return (
    <Gate title={t('Welcome to Echoes', 'Selamat datang ke Echoes')}>
      {!token ? <Notice tone="danger">{t('This invitation link is not complete. Open the whole link your administrator gave you.', 'Pautan jemputan ini tidak lengkap. Buka pautan penuh yang diberikan pentadbir anda.')}</Notice> : (
        <Form busy={act.busy} className="form" onSubmit={(e) => { e.preventDefault(); void act.run(); }}>
          <p>{t('Choose a password. Then you will confirm it is you with a code.', 'Pilih kata laluan. Kemudian anda akan mengesahkan diri dengan kod.')}</p>
          <PasswordPair value={password} onChange={setPassword} />
          <ErrorNote error={act.error} />
          <div className="form-actions"><Button type="submit" kind="primary" busy={act.busy}>{t('Continue', 'Teruskan')}</Button></div>
        </Form>
      )}
    </Gate>
  );
}

export function SetupPage({ onIn }: { onIn: () => Promise<void> }) {
  const t = useT();
  const [f, setF] = useState({ setup_token: '', organisation: '', display_name: '', email: '', password: '', department: '' });
  const [both, setBoth] = useState<'yes' | 'no' | ''>('');
  const [step, setStep] = useState<LoginResult | null>(null);
  const act = useAction(async () => setStep(await post<LoginResult>('/setup', { ...f, department_admin: both === 'yes' })));
  const bind = (k: keyof typeof f) => ({ value: f[k], onChange: (e: { target: { value: string } }) => setF({ ...f, [k]: e.target.value }), required: true });
  if (step) return <CodeStep step={step} onIn={onIn} onBack={() => setStep(null)} />;
  return (
    <Gate title={t('Set up Echoes', 'Sediakan Echoes')}>
      <p>{t('This is done once. It creates the first administrator and the first department.', 'Ini dilakukan sekali sahaja. Ia mewujudkan pentadbir pertama dan jabatan pertama.')}</p>
      <Form busy={act.busy} className="form" onSubmit={(e) => { e.preventDefault(); void act.run(); }}>
        <TextField label={t('Setup code', 'Kod pemasangan')} hint={t('From the person who installed Echoes on the server.', 'Daripada orang yang memasang Echoes pada pelayan.')} autoComplete="off" {...bind('setup_token')} />
        <TextField label={t('Organisation', 'Organisasi')} autoComplete="organization" {...bind('organisation')} />
        <TextField label={t('Your name', 'Nama anda')} autoComplete="name" {...bind('display_name')} />
        <TextField label={t('Your email', 'E-mel anda')} type="email" autoComplete="username" {...bind('email')} />
        <PasswordPair value={f.password} onChange={(password) => setF({ ...f, password })} />
        <TextField label={t('First department', 'Jabatan pertama')} hint={t('For example Enforcement. You can add more later.', 'Contohnya Penguatkuasaan. Anda boleh menambah lagi kemudian.')} autoComplete="off" {...bind('department')} />
        <Choice<'yes' | 'no' | ''> label={t('Will you also run this department?', 'Adakah anda juga akan mengurus jabatan ini?')} value={both} onChange={setBoth} options={[{ value: 'yes', label: t('Yes, I will see its material and give others access', 'Ya, saya akan melihat bahannya dan memberi akses kepada orang lain') }, { value: 'no', label: t('No, I only look after the system', 'Tidak, saya hanya menjaga sistem') }]} />
        {both === 'no' && <p className="hint">{t('Afterwards, invite the person who will and make them the admin of the department. From then on, only the department gives access to its material.', 'Selepas ini, jemput orang yang akan mengurusnya dan jadikan mereka pentadbir jabatan. Mulai saat itu, hanya jabatan memberi akses kepada bahannya.')}</p>}
        <ErrorNote error={act.error} />
        <div className="form-actions"><Button type="submit" kind="primary" busy={act.busy} disabled={!both}>{t('Create administrator', 'Wujudkan pentadbir')}</Button></div>
      </Form>
    </Gate>
  );
}
