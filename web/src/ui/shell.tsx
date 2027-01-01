import { useEffect, useRef, useState, useSyncExternalStore, type ReactNode } from 'react';
import { ApiError, post } from '../lib/api';
import { anyDepartmentRole, atLeast, canAdd, hasContentAccess, platformRole } from '../lib/access';
import { dateTime, errorText } from '../lib/format';
import { useLang, useT } from '../lib/i18n';
import { useAction, useGet } from '../lib/query';
import { Link, useLocation } from '../lib/router';
import { useSession } from '../lib/session';
import { clock } from '../lib/timing';
import type { AlertPage } from '../lib/types';
import { useBatches } from '../lib/batch';
import { BatchUploads } from './batches';
import { dropUpload, retryUpload, useUploads } from '../lib/uploads';
import { RecordingAlarm, useRecorder } from './alarm';
import { Icon, Mark, type IconName } from './icons';
import { Button, LinkButton, Progress } from './kit';
import { Asides } from './kept';
import { ObjectButton } from './noadmin';
import { useResetName } from './restore';

interface Entry { href: string; label: string; icon: IconName }

function useNav(): { title: string; items: Entry[] }[] {
  const t = useT();
  const { me } = useSession();
  const dept = anyDepartmentRole(me), plat = platformRole(me), content = hasContentAccess(me);
  const on = (yes: boolean, href: string, label: string, icon: IconName): Entry[] => (yes ? [{ href, label, icon }] : []);
  return [
    { title: t('Work', 'Kerja'), items: [
      { href: '/', label: t('My work', 'Kerja saya'), icon: 'home' as const },
      ...on(canAdd(me), '/add', t('Add a recording or file', 'Tambah rakaman atau fail'), 'plus'),
      ...on(content, '/workspaces', t('Cases and projects', 'Kes dan projek'), 'folder'),
      ...on(content, '/search', t('Search', 'Cari'), 'search'),
      { href: '/check', label: t('Check a file', 'Semak fail'), icon: 'filecheck' as const },
    ] },
    { title: t('Oversight', 'Pengawasan'), items: [
      ...on(content || !!plat, '/dashboard', t('Dashboard', 'Papan pemuka'), 'chart'),
      ...on(!!dept || !!plat, '/reports', t('Reports', 'Laporan'), 'report'),
      ...on(!!dept || !!plat, '/governance', t('Governance', 'Tadbir urus'), 'shield'),
      ...on(atLeast(dept, 'admin') || !!plat, '/ai-use', t('AI use', 'Penggunaan AI'), 'cloud'),
      ...on(atLeast(dept, 'admin') || !!plat, '/audit', t('Audit log', 'Log audit'), 'list'),
    ] },
    { title: t('Set-up', 'Persediaan'), items: [
      ...on(atLeast(dept, 'admin') || !!plat, '/people', t('People and access', 'Pengguna dan akses'), 'people'),
      ...on(!!dept, '/glossary', t('Glossary', 'Glosari'), 'book'),
      ...on(!!dept, '/templates', t('Statement forms', 'Borang pernyataan'), 'edit'),
      ...on(!!plat || atLeast(dept, 'admin'), '/departments', t('Departments', 'Jabatan'), 'building'),
      ...on(!!plat || atLeast(dept, 'admin'), '/integrations', t('Integrations', 'Integrasi'), 'plug'),
      ...on(!!plat, '/settings', t('Settings', 'Tetapan'), 'gear'),    ] },
    { title: t('System', 'Sistem'), items: [
      ...on(!!plat || atLeast(dept, 'admin'), '/monitoring', plat ? t('Monitoring', 'Pemantauan') : t('Alerts', 'Amaran'), 'pulse'),
      ...on(!!plat, '/system-log', t('System log', 'Log sistem'), 'terminal'),
      ...on(atLeast(plat, 'admin'), '/emergency', t('Emergency access', 'Akses kecemasan'), 'key'),
    ] },
  ].filter((g) => g.items.length);
}
const isHere = (href: string, path: string) => (href === '/' ? path === '/' : path === href || path.startsWith(href + '/') || (href === '/workspaces' && /^\/(items|statements)\//.test(path)));

function Nav({ onGo }: { onGo?: () => void }) {
  const t = useT();
  const { path } = useLocation();
  const { me, signOut } = useSession();
  const out = useAction(signOut);
  const go = onGo ? { onClick: onGo } : {};
  return (
    <>
      <nav aria-label={t('Main menu', 'Menu utama')}>
        {useNav().map((g) => (
          <div className="nav-group" key={g.title}>
            <h2>{g.title}</h2>
            {g.items.map((i) => <Link key={i.href} href={i.href} aria-current={isHere(i.href, path) ? 'page' : undefined} {...go}><Icon name={i.icon} />{i.label}</Link>)}
          </div>
        ))}
      </nav>
      {/* For everybody, and in sight however long the menu above it is. */}
      <nav className="help" aria-label={t('Help', 'Bantuan')}><Link className="who-row" href="/docs" aria-current={isHere('/docs', path) ? 'page' : undefined} {...go}><Icon name="help" size={22} />{t('Documentation', 'Dokumentasi')}</Link></nav>
      <nav className="who" aria-label={t('Your account', 'Akaun anda')}>
        <div className="who-is"><p className="who-name"><span className="sr">{t('Signed in as ', 'Log masuk sebagai ')}</span>{me.user.display_name}</p><p className="who-org">{me.organisation}</p></div>
        <Link className="who-row" href="/account" aria-current={path === '/account' ? 'page' : undefined} {...go}><Icon name="user" /><span>{t('My account', 'Akaun saya')}<span className="who-what">{me.sso ? t('Language and look, devices', 'Bahasa dan paparan, peranti') : t('Sign-in, password, language and look, devices', 'Log masuk, kata laluan, bahasa dan paparan, peranti')}</span></span></Link>        <button type="button" className="who-row" aria-disabled={out.busy || undefined} onClick={() => { if (!out.busy) void out.run(); }}><Icon name="leave" />{t('Sign out', 'Log keluar')}</button>
      </nav>
    </>
  );
}

/** Says at all times where content goes. It never claims Google when the address is a test stand-in, or the reverse. */
function AiStrip() {
  const t = useT();
  const { status: { ai }, me } = useSession();
  if (ai.enabled && me.text_ai?.length) {
    const google = ai.configured ? (ai.is_google ? 'Google' : ai.provider_host) : t('Google key needed', 'Kunci Google diperlukan');
    const jobs = [['translate', t('Translation', 'Terjemahan')], ['summary', t('Summary', 'Ringkasan')], ['extract', t('Extraction', 'Pengekstrakan')], ['statement_draft', t('Statement draft', 'Draf pernyataan')]] as const;
    return <p className="ai-strip sent" data-testid="ai-strip">{jobs.map(([job, label]) => {
      const e = me.text_ai?.find((x) => x.purposes.includes(job));
      return label + ' → ' + (e ? e.name + (e.local ? t(' (own network)', ' (rangkaian sendiri)') : t(' (outside)', ' (luar)')) : google);
    }).join(' · ')} · {t('Speech, second readings, scans and pictures', 'Pertuturan, bacaan kedua, imbasan dan gambar')} → {google}</p>;
  }
  const s = !ai.enabled ? ['off', t('AI is off. No content leaves this system.', 'AI dimatikan. Tiada kandungan keluar dari sistem ini.')]
    : !ai.configured ? ['off', t('AI is not set up. No content leaves this system.', 'AI belum disediakan. Tiada kandungan keluar dari sistem ini.')]
      : ai.is_google ? ['sent', t('Content you process with AI is sent to Google.', 'Kandungan yang anda proses dengan AI dihantar kepada Google.')]
        : ['stub', t('AI goes to a test server (' + ai.provider_host + '), not to Google.', 'AI pergi ke pelayan ujian (' + ai.provider_host + '), bukan Google.')];
  return <p className={'ai-strip ' + s[0]} data-testid="ai-strip"><Icon name={s[0] === 'off' ? 'lock' : 'cloud'} size={18} /><span>{s[1]}</span></p>;
}

function Countdown({ until }: { until: string }) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => { const i = setInterval(() => setNow(Date.now()), 1000); return () => clearInterval(i); }, []);
  return <span className="tnum">{clock(Date.parse(until) - now)}</span>;
}
function EmergencyStrip() {
  const t = useT();
  const { me, refresh } = useSession();
  const end = useAction(async (id: string) => { await post('/break-glass/' + id + '/end'); await refresh(); });
  return me.break_glass.map((b) => (
    <div className="strip" role="status" key={b.id}>
      <Icon name="key" />
      <span>{t('Emergency access to ', 'Akses kecemasan kepada ')}{b.department_name}{t(' is open. Every item you open is recorded. Ends in ', ' sedang dibuka. Setiap item yang anda buka direkodkan. Tamat dalam ')}<Countdown until={b.expires_at} /></span>
      <Button small busy={end.busy} onClick={() => void end.run(b.id)}>{t('End now', 'Tamatkan sekarang')}</Button>
      {end.error ? <span>{errorText(end.error)}</span> : null}
    </div>
  ));
}
/** Tells the person themselves, on every page, why their work is gone and who can bring it back. */
function SuspendedStrip() {
  const t = useT();
  const { me, refresh } = useSession();
  const why = useResetName();
  const again = useAction(refresh);
  return me.suspended.map((s) => (
    <div className="strip offline" role="status" key={s.department_id}>
      <Icon name="lock" />
      <span>{t('Your access to ' + s.department + ' is paused, because your ' + why(s.reason) + ' on ' + dateTime(s.since) + '. Your work is safe. Ask an admin of ' + s.department + ' to restore it; they will want to make sure it is you.',
        'Akses anda kepada ' + s.department + ' dijeda, kerana ' + why(s.reason) + ' pada ' + dateTime(s.since) + '. Kerja anda selamat. Minta pentadbir ' + s.department + ' memulihkannya; mereka perlu memastikan ia benar-benar anda.')}</span>
      <Button small busy={again.busy} onClick={() => void again.run()}>{t('Check again', 'Semak semula')}</Button>
    </div>
  ));
}
/** A department without an admin may be handed to someone. Everyone in it is told in time to object. */
function ProposalStrip() {
  const t = useT();
  const { me, refresh } = useSession();
  return me.admin_proposals.map((p) => (
    <div className="strip offline" role="status" key={p.id}>
      <Icon name="people" />
      <span>{t(p.proposed_by.name + ' proposes ' + p.user.display_name + ' as the admin of ' + p.department + ', who could then open everything in it. ', p.proposed_by.name + ' mencadangkan ' + p.user.display_name + ' sebagai pentadbir ' + p.department + ', yang kemudian boleh membuka semua di dalamnya. ')
        + (p.takes_effect_at ? t('It takes effect on ' + dateTime(p.takes_effect_at) + ' unless someone objects.', 'Ia berkuat kuasa pada ' + dateTime(p.takes_effect_at) + ' kecuali ada bantahan.') : t('Another system administrator has to approve it.', 'Pentadbir sistem lain perlu meluluskannya.'))}</span>
      <ObjectButton p={p} onDone={refresh} />
    </div>
  ));
}
const watchNetwork = (f: () => void) => { addEventListener('online', f); addEventListener('offline', f); return () => { removeEventListener('online', f); removeEventListener('offline', f); }; };
function OfflineStrip() {
  const t = useT();
  const online = useSyncExternalStore(watchNetwork, () => navigator.onLine);
  return online ? null : <div className="strip offline" role="status">{t('No network. You can keep recording; it is sent when the network is back.', 'Tiada rangkaian. Anda boleh terus merakam; ia dihantar apabila rangkaian pulih.')}</div>;
}
function RecordingStrip() {
  const t = useT();
  const { path } = useLocation();
  const r = useRecorder();
  if (path === '/add' || !['recording', 'paused', 'saving'].includes(r.state)) return null;
  return <div className="strip offline" role="status"><Icon name="mic" /><span>{r.state === 'paused' ? t('Recording is paused at ', 'Rakaman dijeda pada ') : r.state === 'saving' ? t('Saving the recording ', 'Menyimpan rakaman ') : r.stalled ? t('Stored until it stood still: ', 'Disimpan sehingga ia terhenti: ') : t('Recording ', 'Sedang merakam ')}<span className="tnum">{clock(r.saved_ms)}</span></span><LinkButton small href="/add?how=record">{t('Go to the recording', 'Pergi ke rakaman')}</LinkButton></div>;
}

function Bell() {
  const t = useT();
  const { me } = useSession();
  const allowed = !!platformRole(me) || atLeast(anyDepartmentRole(me), 'admin');
  const q = useGet<AlertPage>(allowed ? '/alerts' : null);
  if (!allowed) return null;
  const n = q.data?.unacknowledged ?? (q.data?.items ?? []).filter((a) => !a.acknowledged_at && !a.resolved_at).length;
  return (
    <Link className="btn quiet only bell" href="/monitoring" aria-label={n ? t(n + (n === 1 ? ' alert needs attention' : ' alerts need attention'), n + ' amaran perlu perhatian') : t('Alerts: none', 'Amaran: tiada')}>
      <Icon name="bell" />{n > 0 && <span className="dot" aria-hidden="true">{n > 99 ? '99+' : n}</span>}
    </Link>
  );
}
export function LanguageSwitch() {
  const { lang, setLang } = useLang();
  return <Button kind="quiet" icon="globe" className="lang-switch" lang={lang === 'en' ? 'ms' : 'en'} onClick={() => setLang(lang === 'en' ? 'ms' : 'en')}>{lang === 'en' ? 'Bahasa Malaysia' : 'English'}</Button>;
}

function Uploads() {
  const t = useT();
  const list = useUploads(), batches = useBatches();
  if (!list.length && !batches.length) return null;
  return (
    <div className="uploads" aria-label={t('Files being sent', 'Fail sedang dihantar')} role="region">
      <BatchUploads />
      {list.map((u) => (
        <div key={u.id} className={'upload ' + u.phase}>
          <div className="upload-main">
            <p className="upload-name">{u.name}</p>
            {u.phase === 'reading' && <Progress value={u.progress} label={t('Taking its fingerprint', 'Mengira cap jari digitalnya')} />}
            {u.phase === 'sending' && <Progress value={u.progress} label={t('Sending', 'Menghantar')} />}
            {u.phase === 'waiting' && <Progress value={u.progress} label={t('Connection lost. It carries on by itself from', 'Sambungan terputus. Ia akan bersambung sendiri dari')} />}
            {u.phase === 'checking' && <Progress value={null} label={t('Sent. The server is checking that it arrived whole', 'Dihantar. Pelayan sedang memeriksa ia diterima dengan lengkap')} />}
            {u.phase === 'done' && <p>{t('Received and checked. The server has the same file.', 'Diterima dan disemak. Pelayan mempunyai fail yang sama.')}{u.recordingId ? ' ' + t('The copy on this device is removed.', 'Salinan pada peranti ini telah dibuang.') : ''}</p>}
            {u.phase === 'failed' && <p>{errorText(u.error)}{u.recordingId ? ' ' + t('The recording is still safe on this device.', 'Rakaman masih selamat pada peranti ini.') : ''}</p>}
          </div>
          <div className="actions">
            {u.phase === 'done' && u.item && <LinkButton small kind="primary" href={'/items/' + u.item.id}>{t('Open', 'Buka')}</LinkButton>}
            {u.phase === 'failed' && !(u.error instanceof ApiError && u.error.code === 'different_file') && <Button small onClick={() => retryUpload(u.id)}>{t('Send again', 'Hantar semula')}</Button>}
            <Button small kind="quiet" onClick={() => dropUpload(u.id)}>{u.phase === 'done' || u.phase === 'failed' ? t('Hide', 'Sembunyi') : t('Stop', 'Henti')}</Button>
          </div>
        </div>
      ))}
    </div>
  );
}

export function Shell({ children }: { children: ReactNode }) {
  const t = useT();
  const { path } = useLocation();
  const { me } = useSession();
  const [open, setOpen] = useState(false);
  const sheet = useRef<HTMLDialogElement>(null);
  useEffect(() => { if (open) sheet.current?.showModal(); else sheet.current?.close(); }, [open]);
  // The witness signs on this screen: nothing else may be within reach.
  if (/^\/statements\/[^/]+\/sign$/.test(path)) return <>{children}</>;
  const dock: Entry[] = [
    { href: '/', label: t('My work', 'Kerja saya'), icon: 'home' },
    canAdd(me) ? { href: '/add', label: t('Add', 'Tambah'), icon: 'plus' } : { href: '/check', label: t('Check file', 'Semak fail'), icon: 'filecheck' },
    hasContentAccess(me) ? { href: '/workspaces', label: t('Cases', 'Kes'), icon: 'folder' } : { href: '/monitoring', label: t('Monitoring', 'Pantau'), icon: 'pulse' },
  ];
  return (
    <div className={'shell' + (/^\/items\//.test(path) ? ' has-player' : '')}>
      <a className="skip" href="#main" onClick={(e) => { e.preventDefault(); document.getElementById('main')?.focus(); }}>{t('Skip to content', 'Terus ke kandungan')}</a>
      <aside className="cabinet" aria-label="Echoes"><Link className="wordmark" href="/"><Mark />Echoes</Link><Nav /></aside>
      <header className="topbar">
        <Link className="wordmark" href="/"><Mark size={26} />Echoes</Link>
        <AiStrip />
        <span className="spacer" />
        <Bell />
        <LanguageSwitch />
      </header>
      <div className="alarm-bar"><RecordingAlarm /></div>
      <aside className="strips" aria-label={t('What is happening now', 'Apa yang sedang berlaku')}><AiStrip /><EmergencyStrip /><SuspendedStrip /><ProposalStrip /><OfflineStrip /><RecordingStrip /></aside>
      <main className="main" id="main" tabIndex={-1}><Uploads /><Asides />{children}</main>
      <nav className="dock" aria-label={t('Quick menu', 'Menu pantas')}>
        {dock.map((d) => <Link key={d.href} href={d.href} aria-current={isHere(d.href, path) ? 'page' : undefined}><Icon name={d.icon} size={22} />{d.label}</Link>)}
        <button type="button" onClick={() => setOpen(true)} aria-haspopup="dialog"><Icon name="menu" size={22} />{t('Menu', 'Menu')}</button>
      </nav>
      <dialog className="sheet" ref={sheet} aria-label={t('Menu', 'Menu')} onClose={() => setOpen(false)}>
        {open && <><div className="sheet-head"><span className="wordmark"><Mark />Echoes</span><Button kind="quiet" icon="close" aria-label={t('Close', 'Tutup')} onClick={() => setOpen(false)} /></div><RecordingAlarm where="dialog" /><Nav onGo={() => setOpen(false)} /></>}
      </dialog>
    </div>
  );
}
