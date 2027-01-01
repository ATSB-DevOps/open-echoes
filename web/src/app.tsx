import { Component, lazy, Suspense, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type ComponentType, type ReactNode } from 'react';
import { useActivity } from './lib/active';
import { ApiError, get, isSignedOut, post, setSessionHandlers } from './lib/api';
import { useLiveEvents } from './lib/events';
import { useT } from './lib/i18n';
import * as idle from './lib/idle';
import { OWNER, ownerLeft, rememberOwner } from './lib/owner';
import { byItself, clearCache, invalidate, sessionBack } from './lib/query';
import { recorder } from './lib/recorder';
import { matchPath, navigate, ownEntries, useLocation } from './lib/router';
import { forgetAll, SessionCtx, type Ending } from './lib/session';
import type { Handover, Me, Status } from './lib/types';
import { forgetSigner, forgetSignerOfOthers } from './lib/awaited';
import { resumeBatches } from './lib/batch';
import { resumeUploads } from './lib/uploads';
import { ForgotPage, InvitePage, ResetPage, SetupPage, SignInPage } from './pages/gate';
import { OfflinePage } from './pages/offline';
import { RecordingAlarm } from './ui/alarm';
import { Cover, RecordingNote } from './ui/cover';
import { Button, Empty, ErrorNote, LinkButton, Loading, PageHead, Toasts } from './ui/kit';
import { beforeLeaving, SignOutDialog, unfinished, type Unfinished } from './ui/leave';
import { Shell } from './ui/shell';

/** A part of the app that is loaded when it is first shown. A failed load is kept by React for good, so after a failure the next look gets a new one. */
interface Part<P> { Now: ComponentType<P>; renew: () => void }
function part<P>(load: () => Promise<{ default: ComponentType<P> }>): Part<P> {
  const fresh = () => lazy(load) as unknown as ComponentType<P>;
  const p: Part<P> = { Now: fresh(), renew: () => { p.Now = fresh(); } };
  return p;
}
interface Lent { handover: Handover; onBack: () => Promise<void> }
const signing = part<Lent>(() => import('./pages/sign').then((m) => ({ default: m.HandedScreen })));
type Params = Record<string, string>;
const page = (load: () => Promise<{ default: ComponentType<{ params: Params }> }>) => part(load);
const routes: [string, Part<{ params: Params }>][] = [
  ['/', page(() => import('./pages/home'))],
  ['/add', page(() => import('./pages/add'))],
  ['/workspaces', page(() => import('./pages/workspaces'))],
  ['/workspaces/:id', page(() => import('./pages/workspace'))],
  ['/items/:id', page(() => import('./pages/item/item'))],
  ['/statements/:id', page(() => import('./pages/statement'))],
  ['/statements/:id/sign', page(() => import('./pages/sign'))],
  ['/search', page(() => import('./pages/search'))],
  ['/batches/:id', page(() => import('./pages/batch'))],
  ['/check', page(() => import('./pages/check'))],
  ['/dashboard', page(() => import('./pages/dashboard'))],
  ['/reports', page(() => import('./pages/reports'))],
  ['/glossary', page(() => import('./pages/glossary'))],
  ['/templates', page(() => import('./pages/templates'))],
  ['/governance', page(() => import('./pages/governance'))],
  ['/ai-use', page(() => import('./pages/aiuse'))],
  ['/audit', page(() => import('./pages/audit'))],
  ['/people', page(() => import('./pages/people'))],
  ['/departments', page(() => import('./pages/departments'))],
  ['/monitoring', page(() => import('./pages/monitoring'))],
  ['/integrations', page(() => import('./pages/integrations'))],
  ['/settings', page(() => import('./pages/settings'))],
  ['/system-log', page(() => import('./pages/systemlog'))],
  ['/emergency', page(() => import('./pages/emergency'))],
  ['/docs', page(() => import('./pages/docs'))],
  ['/docs/:id', page(() => import('./pages/doc'))],
  ['/account', page(() => import('./pages/account'))],
];

function NotFound() {
  const t = useT();
  return (
    <div className="page narrow">
      <PageHead title={t('Page not found', 'Halaman tidak ditemui')} />
      <Empty title={t('Nothing is at this address', 'Tiada apa-apa di alamat ini')} action={<LinkButton href="/" kind="primary">{t('Go to my work', 'Pergi ke kerja saya')}</LinkButton>}>
        {t('It may have been moved, or the link may be cut short.', 'Ia mungkin telah dipindahkan, atau pautannya tidak lengkap.')}
      </Empty>
    </div>
  );
}

/** Something could not be loaded or shown. It is tried again in place first, because a recording may be running, and on the next visit in any case. */
class Catch extends Component<{ children: () => ReactNode; renew: () => void; /** Nothing else is on the screen. */ alone?: boolean }, { failed: boolean }> {
  override state = { failed: false };
  static getDerivedStateFromError() { return { failed: true }; }
  override componentDidCatch() { this.props.renew(); }
  override render() {
    if (!this.state.failed) return this.props.children();
    const told = <NotLoaded again={() => this.setState({ failed: false })} />;
    return this.props.alone ? <main className="main">{told}</main> : told;
  }
}
function NotLoaded({ again }: { again: () => void }) {
  const t = useT();
  return (
    <div className="page narrow">
      <PageHead title={t('This page could not be shown', 'Halaman ini tidak dapat dipaparkan')} lead={t('The network may have been interrupted. If trying again does not help, reload the page.', 'Rangkaian mungkin terputus. Jika cubaan semula tidak membantu, muat semula halaman ini.')} />
      <div className="row"><Button kind="primary" onClick={again}>{t('Try again', 'Cuba lagi')}</Button><Button onClick={() => location.reload()}>{t('Reload', 'Muat semula')}</Button></div>
    </div>
  );
}
const waiting = <main className="main"><Loading /></main>;
/** What a witness or an interpreter sees while they have the device. */
function Handed(props: Lent) {
  return <Catch renew={signing.renew} alone>{() => <Suspense fallback={waiting}><signing.Now {...props} /></Suspense>}</Catch>;
}

function Routes() {
  const { path } = useLocation();
  for (const [pattern, shown] of routes) {
    const params = matchPath(pattern, path);
    if (params) {
      return (
        <Catch key={path} renew={shown.renew}>
          {() => <Suspense fallback={<Loading />}><shown.Now key={path} params={params} /></Suspense>}
        </Catch>
      );
    }
  }
  return <NotFound />;
}

/** Why the page is out of sight: the session ended, or a witness has the device. */
type Over = { why: 'ended'; how: Ending } | { why: 'handed'; handover: Handover };
type Stage = { at: 'loading' } | { at: 'offline' } | { at: 'error'; error: unknown } | { at: 'setup'; status: Status } | { at: 'out'; status: Status; ended: Ending | null }
  | { at: 'handed'; status: Status; handover: Handover } | { at: 'in'; status: Status; me: Me; over: Over | null };

/** Nothing of one person's work stays in this page for the next. A recording is stopped and kept: it is theirs to send. */
function clean() {
  document.querySelectorAll<HTMLMediaElement>('audio, video').forEach((m) => m.pause());
  if (recorder.active) void recorder.keep().then(() => recorder.reset(true), () => {}); else recorder.reset(true);
  forgetAll(); forgetSigner();
  navigate('/', { replace: true, force: true });
}

/** Loads the page again when a witness gets the device, so that nothing the officer had open stays in this browser. The server then answers with the signing screen. */
function anew() { forgetAll(); location.reload(); }

export function App() {
  const { path } = useLocation();
  const [stage, setStage] = useState<Stage>({ at: 'loading' });
  const [leaving, setLeaving] = useState<{ why: Unfinished; failed: unknown } | null>(null);
  const now = useRef(stage);
  useLayoutEffect(() => { now.current = stage; });
  /** Closes the page over what is open, without asking anybody. What was typed stays underneath, and a recording goes on. */
  const shut = useCallback((how: Ending) => setStage((s) => (s.at === 'in' ? (s.over?.why === 'ended' ? s : { ...s, over: { why: 'ended', how } }) : s.at === 'handed' ? { at: 'out', status: s.status, ended: how } : s)), []);
  /** Asks the server who is here, and shows what follows from the answer. The page stays mounted as long as it is the same person. */
  const start = useCallback(async (own?: 'by itself') => {
    let status: Status | null = null;
    try {
      const st = status = await get<Status>('/status');
      if (st.setup_required) { setStage({ at: 'setup', status: st }); return; }
      const asked = idle.nowBoth();
      const who = await get<Me | { handover: Handover }>('/me', undefined, own === 'by itself');
      if (!('user' in who)) {
        const { handover } = who, busy = beforeLeaving();
        idle.openFor(null, true);
        // A tab with something unfinished is covered instead: loading it anew would lose that.
        if (now.current.at === 'in' && !busy.recording && !busy.unsaved && !busy.sending) { anew(); setStage({ at: 'loading' }); return; }
        setStage((s) => (s.at === 'in' ? { ...s, over: { why: 'handed', handover } } : { at: 'handed', status: st, handover }));
        return;
      }
      const was = now.current;
      // The page has counted this session out. An answer that came because the page itself asked does not open it again: somebody has to sign in.
      if (own === 'by itself' && was.at === 'in' && was.me.user.id === who.user.id && idle.over()) { shut('idle'); return; }
      if (was.at === 'in' && was.me.user.id !== who.user.id) clean(); else if (was.at === 'in' && was.over) { sessionBack(); if (own === 'by itself') byItself(() => invalidate('')); else invalidate(''); }
      // Emergency access that has ended leaves nothing of the department on the screen or in this page.
      if (was.at === 'in' && was.me.user.id === who.user.id && was.me.break_glass.some((b) => !who.break_glass.some((x) => x.id === b.id))) {
        const busy = beforeLeaving();
        if (!busy.recording && !busy.unsaved && !busy.sending) { clearCache(); setStage({ at: 'loading' }); location.replace('/emergency'); return; }
        invalidate('');
      }
      rememberOwner(who.user.id); idle.openFor(who.user.id); if (own !== 'by itself') idle.used(asked, '/me');
      ownEntries(who.user.id); forgetSignerOfOthers(who.user.id);
      setStage({ at: 'in', status: st, me: who, over: null });
      resumeUploads(); resumeBatches();
      void recorder.recall(who.user.id);
    } catch (e) {
      const st = status;
      if (st && isSignedOut(e)) { setStage((s) => (s.at === 'in' ? (s.over?.why === 'ended' ? s : { ...s, over: { why: 'ended', how: 'said' } }) : { at: 'out', status: st, ended: s.at === 'handed' ? 'said' : s.at === 'out' ? s.ended : null })); return; }
      if (now.current.at === 'in' || now.current.at === 'handed') throw e;
      setStage(e instanceof ApiError && (e.offline || e.status === 502 || e.status === 503 || e.status === 504) ? { at: 'offline' } : { at: 'error', error: e });
    }
  }, [shut]);
  /** The same, where nobody waits for the answer: without a connection everything stays as it is. */
  const look = useCallback(() => { start('by itself').catch(() => {}); }, [start]);
  useEffect(() => { start().catch(() => {}); }, [start]);
  useEffect(() => {
    setSessionHandlers(
      () => shut('said'),
      () => { const s = now.current; if (s.at === 'in' && s.over?.why !== 'handed') look(); },
    );
  }, [look, shut]);
  // Someone may have signed in, out or as another person in another tab.
  useEffect(() => {
    const back = () => { if (document.visibilityState === 'visible' && now.current.at === 'in') look(); };
    const kept = (e: PageTransitionEvent) => { if (e.persisted) back(); };
    // What another tab writes about the account arrives at once, also in a window that stands beside it: the page is closed until the server has said who is here.
    const told = (e: StorageEvent) => {
      const s = now.current;
      if (s.at === 'in' && ((e.key === OWNER && e.newValue !== s.me.user.id) || (e.key === idle.USED && e.newValue === null) || e.key === null)) { shut('said'); look(); }
    };
    document.addEventListener('visibilitychange', back); window.addEventListener('pageshow', kept); window.addEventListener('online', back); window.addEventListener('storage', told);
    return () => { document.removeEventListener('visibilitychange', back); window.removeEventListener('pageshow', kept); window.removeEventListener('online', back); window.removeEventListener('storage', told); };
  }, [look, shut]);
  const over = stage.at === 'in' ? stage.over : null;
  const handover = stage.at === 'handed' ? stage.handover : over?.why === 'handed' ? over.handover : null;
  const glass = stage.at === 'in' && !over ? stage.me.break_glass : null;
  /** When something ends that the server allowed only until then: a forgotten handover, or emergency access. */
  const until = handover ? Date.parse(handover.ends_at) + 500 : glass?.length ? Math.min(...glass.map((b) => Date.parse(b.expires_at))) : null;
  const open = stage.at === 'in' || stage.at === 'handed';
  // Looked at every second and whenever somebody comes back to it, and never left to one long timer: those stand still while a device sleeps.
  useEffect(() => {
    if (!open) return;
    let asked = -Infinity;
    const check = () => {
      if (idle.over()) { shut('idle'); return; }
      if (until === null || Date.now() < until + 1000 || performance.now() - asked < 15_000) return;
      asked = performance.now();
      // Without an answer nobody can say that it may still be seen.
      start('by itself').catch(() => shut('apart'));
    };
    const i = setInterval(check, 1000), on = ['pointerdown', 'keydown', 'focus', 'pageshow'] as const;
    for (const e of on) window.addEventListener(e, check, true);
    for (const e of ['visibilitychange', 'resume']) document.addEventListener(e, check);
    return () => { clearInterval(i); for (const e of on) window.removeEventListener(e, check, true); for (const e of ['visibilitychange', 'resume']) document.removeEventListener(e, check); };
  }, [open, until, start, shut]);
  useLiveEvents(stage.at === 'in' && !over, stage.at === 'in' ? stage.me.user.id : undefined, look);
  useActivity(stage.at === 'in' && !over);

  const leave = useCallback(async () => {
    const s = now.current;
    if (s.at !== 'in') return;
    try { await post('/auth/logout'); } catch (e) { if (!isSignedOut(e)) throw e; }
    clean(); ownerLeft(); ownEntries(null); idle.closed();
    setLeaving(null);
    setStage({ at: 'out', status: s.status, ended: null });
  }, []);
  const session = useMemo(() => (stage.at !== 'in' ? null : {
    me: stage.me, status: stage.status, refresh: start,
    signOut: async () => {
      const why = await unfinished(stage.me.user.id);
      if (why.recording || why.unsaved || why.sending || why.stopped || why.kept !== 0) { setLeaving({ why, failed: null }); return; }
      try { await leave(); } catch (failed) { setLeaving({ why, failed }); }
    },
    handOver: () => { anew(); setStage({ at: 'loading' }); },
  }), [stage, start, leave]);

  let body: ReactNode;
  // While a witness has the device nothing opens but the statement. Until the server has said so, nothing opens either.
  const free = stage.at !== 'loading' && !handover;
  if (path === '/invite' && free) body = <InvitePage onIn={start} />;
  else if (path === '/reset' && free) body = <ResetPage />;
  else if (stage.at === 'loading') body = waiting;
  else if (stage.at === 'offline') body = <OfflinePage retry={start} />;
  else if (stage.at === 'error') body = <main className="main page narrow"><ErrorNote error={stage.error} retry={() => { start().catch(() => {}); }} /></main>;
  else if (stage.at === 'setup') body = <SetupPage onIn={start} />;
  else if (stage.at === 'out') body = path === '/forgot' ? <ForgotPage /> : <SignInPage status={stage.status} ended={stage.ended} onIn={start} />;
  else if (stage.at === 'handed') body = <Handed handover={stage.handover} onBack={async () => { navigate('/statements/' + stage.handover.statement_id, { replace: true, force: true }); await start(); }} />;
  else {
    body = (
      <SessionCtx value={session}>
        <div className={over ? 'covered' : undefined} inert={!!over}>
          <Shell key={stage.me.user.id}><Routes /></Shell>
          {leaving && <SignOutDialog {...leaving} leave={leave} onClose={() => setLeaving(null)} />}
        </div>
        {over && (
          <Cover key={over.why}>
            <RecordingAlarm where={over.why === 'ended' ? 'dialog' : 'witness'} />
            {over.why === 'ended' ? <><RecordingNote /><SignInPage status={stage.status} ended={over.how} back={stage.me.user.display_name} onIn={start} /></>
              : <Handed handover={over.handover} onBack={start} />}
          </Cover>
        )}
      </SessionCtx>
    );
  }
  return <>{body}{!over && <Toasts />}</>;
}
