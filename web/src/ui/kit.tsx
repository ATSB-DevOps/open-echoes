import { createContext, useCallback, useContext, useEffect, useId, useLayoutEffect, useRef, useState, useSyncExternalStore, type ButtonHTMLAttributes, type FormEvent, type FormHTMLAttributes, type InputHTMLAttributes, type MouseEvent, type ReactNode, type SelectHTMLAttributes, type TextareaHTMLAttributes } from 'react';
import { ApiError } from '../lib/api';
import { setAside, spotNow } from '../lib/aside';
import { classificationName, errorText, itemStatusName, num } from '../lib/format';
import { useT } from '../lib/i18n';
import type { TextState } from '../lib/editing';
import { Link, mayLeave, useUnsaved } from '../lib/router';
import { onLeave } from '../lib/session';
import { lockForm } from '../lib/typed';
import type { Classification, ItemStatus } from '../lib/types';
import { RecordingAlarm } from './alarm';
import { Icon, type IconName } from './icons';

type Kind = 'primary' | 'plain' | 'quiet' | 'danger';
interface BtnProps extends ButtonHTMLAttributes<HTMLButtonElement> { kind?: Kind; icon?: IconName; busy?: boolean; small?: boolean }
export function Button({ kind = 'plain', icon, busy, small, children, className = '', disabled, type = 'button', ...rest }: BtnProps) {
  const only = !children;
  return (
    <button type={type} className={'btn ' + kind + (small ? ' small' : '') + (only ? ' only' : '') + ' ' + className} disabled={disabled || busy} aria-busy={busy || undefined} {...rest}>
      {busy ? <span className="spin" aria-hidden="true" /> : icon && <Icon name={icon} size={small ? 18 : 20} />}
      {children && <span>{children}</span>}
    </button>
  );
}
export function LinkButton({ href, kind = 'plain', icon, small, download, children }: { href: string; kind?: Kind; icon?: IconName; small?: boolean; download?: boolean; children: ReactNode }) {
  const cls = 'btn ' + kind + (small ? ' small' : '');
  const inner = <>{icon && <Icon name={icon} size={small ? 18 : 20} />}<span>{children}</span></>;
  return download ? <a className={cls} href={href} download>{inner}</a> : <Link className={cls} href={href}>{inner}</Link>;
}

export function Field({ label, hint, error, children, className = '' }: { label: string; hint?: ReactNode; error?: string | null; children: (p: { id: string; 'aria-describedby'?: string; 'aria-invalid'?: boolean }) => ReactNode; className?: string }) {
  const id = useId();
  const described = [hint ? id + '-h' : '', error ? id + '-e' : ''].filter(Boolean).join(' ');
  return (
    <div className={'field ' + className}>
      <label htmlFor={id}>{label}</label>
      {hint && <p className="hint" id={id + '-h'}>{hint}</p>}
      {children({ id, ...(described ? { 'aria-describedby': described } : {}), ...(error ? { 'aria-invalid': true } : {}) })}
      {error && <p className="field-error" id={id + '-e'}>{error}</p>}
    </div>
  );
}
/** The browser keeps nothing of what is typed: it would offer it to the next person on a shared computer. */
type Extra = { label: string; hint?: ReactNode; error?: string | null };
export const TextField = ({ label, hint, error, className, ...rest }: Extra & InputHTMLAttributes<HTMLInputElement>) => (
  <Field label={label} hint={hint} error={error ?? null} className={className ?? ''}>{(p) => <input autoComplete="off" {...p} {...rest} />}</Field>
);
export const AreaField = ({ label, hint, error, className, ...rest }: Extra & TextareaHTMLAttributes<HTMLTextAreaElement>) => (
  <Field label={label} hint={hint} error={error ?? null} className={className ?? ''}>{(p) => <textarea rows={4} autoComplete="off" {...p} {...rest} />}</Field>
);
export const SelectField = ({ label, hint, error, className, children, ...rest }: Extra & SelectHTMLAttributes<HTMLSelectElement>) => (
  <Field label={label} hint={hint} error={error ?? null} className={className ?? ''}>{(p) => <select {...p} {...rest}>{children}</select>}</Field>
);
export function Check({ label, hint, ...rest }: { label: ReactNode; hint?: ReactNode } & Omit<InputHTMLAttributes<HTMLInputElement>, 'type'>) {
  const id = useId();
  return (
    <div className="check">
      <input type="checkbox" id={id} aria-describedby={hint ? id + '-h' : undefined} {...rest} />
      <label htmlFor={id}>{label}</label>
      {hint && <p className="hint" id={id + '-h'}>{hint}</p>}
    </div>
  );
}

type Tone = 'info' | 'warn' | 'danger' | 'good';
export function Notice({ tone = 'info', title, children, actions, live }: { tone?: Tone; title?: ReactNode; children?: ReactNode; actions?: ReactNode; live?: boolean }) {
  return (
    <div className={'notice ' + tone} role={live ? (tone === 'danger' ? 'alert' : 'status') : undefined}>
      <Icon name={tone === 'info' ? 'info' : tone === 'good' ? 'check' : 'warning'} />
      <div className="notice-body">{title && <p className="notice-title">{title}</p>}{children && <div>{children}</div>}</div>
      {actions && <div className="notice-actions">{actions}</div>}
    </div>
  );
}
export function ErrorNote({ error, retry }: { error: unknown; retry?: () => void }) {
  const t = useT();
  if (!error) return null;
  const rid = error instanceof ApiError && error.status >= 500 ? error.requestId : null;
  return (
    <Notice tone="danger" live actions={retry && <Button small onClick={retry}>{t('Try again', 'Cuba lagi')}</Button>}>
      {errorText(error)}{rid && <span className="ref"> {t('Reference: ', 'Rujukan: ')}{rid}</span>}
    </Notice>
  );
}
export function Loading({ label }: { label?: string }) {
  const t = useT();
  return <p className="loading" role="status"><span className="spin" aria-hidden="true" />{label ?? t('Loading', 'Memuatkan')}</p>;
}
/** Shows data once there is some; until then says whether it is loading or failed. */
export function Load<D>({ q, children, page }: { q: { data: D | undefined; error: unknown; loading: boolean; reload: () => void }; children: (d: D) => ReactNode; /** It fills the whole page, so an error needs a heading of its own. */ page?: boolean }) {
  if (page && q.data === undefined && q.error) return <NotShown error={q.error} retry={q.reload} />;
  if (q.data !== undefined) return <>{q.error ? <ErrorNote error={q.error} retry={q.reload} /> : null}{children(q.data)}</>;
  return q.error ? <ErrorNote error={q.error} retry={q.reload} /> : <Loading />;
}
function NotShown({ error, retry }: { error: unknown; retry: () => void }) {
  const t = useT();
  const none = error instanceof ApiError && error.status === 404;
  return <div className="page"><PageHead title={none ? t('Nothing to open here', 'Tiada apa-apa untuk dibuka di sini') : t('This page cannot be shown now', 'Halaman ini tidak dapat dipaparkan sekarang')} back={{ href: '/', label: t('My work', 'Kerja saya') }} /><ErrorNote error={error} {...(none ? {} : { retry })} /></div>;
}
export function Empty({ title, children, action }: { title: string; children?: ReactNode; action?: ReactNode }) {
  return <div className="empty"><p className="empty-title">{title}</p>{children && <div className="empty-text">{children}</div>}{action}</div>;
}
/** `tab` is what the browser shows and keeps in its history. A page about a case, a person or a file gives a neutral one. */
export function PageHead({ title, tab, lead, back, actions, children }: { title: ReactNode; tab?: string; lead?: ReactNode; back?: { href: string; label: string }; actions?: ReactNode; children?: ReactNode }) {
  const text = tab ?? (typeof title === 'string' ? title : null);
  useEffect(() => { if (text) document.title = text + ' - Echoes'; }, [text]);
  return (
    <header className="page-head">
      {back && <Link className="back" href={back.href}><Icon name="left" size={18} />{back.label}</Link>}
      <div className="page-head-row"><h1>{title}</h1>{actions && <div className="actions">{actions}</div>}</div>
      {lead && <p className="lead">{lead}</p>}
      {children}
    </header>
  );
}
export function Section({ title, lead, actions, children, id }: { title: ReactNode; lead?: ReactNode; actions?: ReactNode; children: ReactNode; id?: string }) {
  return (
    <section className="section" id={id} tabIndex={id ? -1 : undefined}>
      <div className="section-head"><h2>{title}</h2>{actions && <div className="actions">{actions}</div>}</div>
      {lead && <p className="section-lead">{lead}</p>}
      {children}
    </section>
  );
}

/** A box for words of a person's own: no password, no code and nothing that only looks for something. */
const isOwnWords = (e: EventTarget): e is HTMLInputElement | HTMLTextAreaElement => e instanceof HTMLTextAreaElement || (e instanceof HTMLInputElement && /^(text|email|url|tel)$/.test(e.type) && !/password|one-time-code/.test(e.autocomplete));
/** What was typed in a dialog that goes away without the person having closed or finished it, because the page under it changed. */
function useKeepTyped(title: string) {
  const [at] = useState(spotNow);
  const now = useRef({ title, boxes: new Set<HTMLInputElement | HTMLTextAreaElement>(), closed: false, sent: false, box: null as HTMLElement | null });
  useLayoutEffect(() => { now.current.title = title; });
  useLayoutEffect(() => () => {
    const { boxes, closed, sent, box } = now.current;
    if (closed || (sent && !box?.querySelector('.notice.danger'))) return;
    setAside(at, now.current.title, [...boxes].map((e) => ({ label: e.labels?.[0]?.textContent ?? '', text: e.value })));
  }, [at]);
  return {
    closed: () => { now.current.closed = true; },
    watch: {
      onInput: (e: FormEvent<HTMLElement>) => { const n = now.current; n.box = e.currentTarget; n.closed = n.sent = false; if (isOwnWords(e.target)) n.boxes.add(e.target); },
      onSubmit: () => { now.current.sent = true; },
      },
    goes: () => { now.current.sent = true; },
  };
}
type Control = HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement;
const CONTROLS = 'input:not([type=search]), textarea, select';
const says = (e: Control) => (e instanceof HTMLInputElement && (e.type === 'checkbox' || e.type === 'radio') ? String(e.checked) : e.value);
/** It was refused, or something in it was not right. What a form says about that may stand beside it. */
const refused = (box: HTMLElement | null) => !!(box instanceof HTMLFormElement ? box.parentElement : box)?.querySelector('.notice.danger, .field-error');
/**
 * Whether somebody has typed or chosen something in this box that is not sent. It looks at the controls themselves, so that a new dialog or form
 * needs nothing for it. Not counted: a field for searching, and what stands in [data-now] because it takes effect at once.
 */
function useEntered<E extends HTMLElement>(held: boolean) {
  const box = useRef<E>(null), n = useRef({ first: new Map<Control, string>(), touched: new Set<Control>(), sent: false, held, /** What was sent last. */ out: new Map<Control, string>(), /** From before it was sent: that holds when it is refused. */ before: null as { first: Map<Control, string>; touched: Set<Control> } | null });
  const look = useCallback(() => {
    for (const c of box.current?.querySelectorAll<Control>(CONTROLS) ?? []) {
      if (!n.current.first.has(c)) n.current.first.set(c, says(c));
      // Nobody has typed since it was sent, so another value was put there by the page.
      if (n.current.sent) n.current.out.set(c, says(c));
    }
  }, []);
  useLayoutEffect(() => { n.current.held = held; look(); });
  const busy = () => !!box.current && (box.current.matches('[aria-busy=true]') || !!box.current.querySelector('form[aria-busy=true]'));
  const dirty = useCallback(() => {
    const { sent, held: more, before } = n.current, { first, touched } = before && refused(box.current) ? before : n.current;
    if (sent && busy()) return false;
    return more || (!(sent && !refused(box.current)) && [...touched].some((c) => first.get(c) !== says(c)));
  }, []);
  return {
    box, dirty,
    /** Before anything can be entered: a control that has come since is seen as it is. */
    onPointerDownCapture: look, onKeyDownCapture: look, onFocusCapture: look,
    onInput: (e: FormEvent<E>) => {
      const c = e.target as Control;
      if (!c.matches(CONTROLS) || c.closest('[data-now]')) return;
      // What was sent counts as saved, and this is something new on top of it.
      const { first, touched, out } = n.current;
      if (n.current.sent && !refused(box.current)) { n.current.before ??= { first, touched }; n.current.first = new Map([...first, ...out]); n.current.touched = new Set(); }
      n.current.sent = false; n.current.touched.add(c); n.current.before?.touched.add(c);
    },
    onSubmit: () => { if (!refused(box.current)) n.current.before = null; n.current.sent = true; n.current.out.clear(); look(); },
  };
}
/** One key press must not cost what somebody typed. */
export function DropDialog({ drop, onClose }: { drop: () => void; onClose: () => void }) {
  const t = useT();
  return (
    <Dialog title={t('Drop your changes?', 'Buang perubahan anda?')} onClose={onClose}>
      <p>{t('What you changed here is not saved. It cannot be brought back.', 'Apa yang anda ubah di sini belum disimpan. Ia tidak boleh dikembalikan.')}</p>
      <div className="dialog-actions"><Button kind="danger" onClick={() => { onClose(); drop(); }}>{t('Drop it', 'Buang')}</Button><Button kind="primary" onClick={onClose}>{t('Keep editing', 'Terus menyunting')}</Button></div>
    </Dialog>
  );
}
/** Whether a dialog stands around this. A form in it leaves the question to the dialog. */
const InDialog = createContext(false);
const yes = () => true;
/**
 * Nobody loses here what they typed or chose without being asked, on any way out: Escape, Close, every button in .dialog-actions that sends nothing,
 * "back" and leaving the page. A click beside it does nothing. A button that takes over what was entered and is no submit button bears data-goes;
 * one that does not say so asks, so that forgetting it costs a question and not somebody's work.
 */
export function Dialog({ title, onClose, children, wide, about, held = false }: { title: string; onClose: () => void; children: ReactNode; wide?: boolean; /** The id of what has to be heard when it opens. */ about?: string | undefined; /** It holds something from an earlier step, or that no control shows. */ held?: boolean | undefined }) {
  const t = useT();
  const id = useId();
  const typed = useKeepTyped(title), { box: ref, dirty, onInput, onSubmit, ...look } = useEntered<HTMLDialogElement>(held);
  const [drop, setDrop] = useState<(() => void) | null>(null);
  const through = useRef<HTMLButtonElement | null>(null);
  const out = () => { typed.closed(); onClose(); };
  const close = () => { if (dirty()) setDrop(() => out); else out(); };
  useUnsaved(dirty, yes);
  const click = (e: MouseEvent<HTMLElement>) => {
    const b = (e.target as Element).closest('.dialog-actions button');
    if (!(b instanceof HTMLButtonElement) || b.closest('dialog') !== e.currentTarget) return;
    if (b.type === 'submit') { if (b.form?.matches(':valid')) typed.goes(); return; }
    if (through.current !== b && b.dataset.goes === undefined && dirty()) {
      e.preventDefault(); e.stopPropagation();
      setDrop(() => () => { if (!b.isConnected) { out(); return; } through.current = b; b.click(); });
      return;
    }
    through.current = null; typed.closed();
  };
  useEffect(() => {
    const d = ref.current!;
    const before = document.activeElement;
    d.showModal();
    // Opened by something that finished while the page was covered: the cover closes, and shows itself again on top.
    document.querySelector<HTMLDialogElement>('dialog.cover')?.close();
    return () => { d.close(); if (before instanceof HTMLElement) before.focus(); };
  }, [ref]);
  return (
    <dialog ref={ref} className={wide ? 'dialog wide' : 'dialog'} aria-labelledby={id} aria-describedby={about} onClickCapture={click} {...look}
      onCancel={(e) => { if (e.target !== e.currentTarget) return; e.preventDefault(); close(); }}
      // The browser closes a dialog by itself at the second Escape in a row, without asking anybody.
      onClose={(e) => { const d = e.currentTarget; if (e.target !== d || d.open) return; if (dirty()) d.showModal(); close(); }}
      onKeyDown={(e) => { e.stopPropagation(); if (e.key === 'Escape' && !e.defaultPrevented && !e.nativeEvent.isComposing) { e.preventDefault(); close(); } }}
      onInput={(e) => { typed.watch.onInput(e); onInput(e); }} onSubmit={() => { typed.watch.onSubmit(); onSubmit(); }}>
      <div className="dialog-head"><h2 id={id}>{title}</h2><Button kind="quiet" icon="close" aria-label={t('Close', 'Tutup')} onClick={close} /></div>
      <RecordingAlarm where="dialog" />
      <div className="dialog-body"><InDialog.Provider value={true}>{children}</InDialog.Provider></div>
      {drop && <DropDialog drop={drop} onClose={() => setDrop(null)} />}
    </dialog>
  );
}
const Leave = createContext<(go: () => void) => void>((go) => go());
/** A button in a form that takes the form away. It asks first when something was entered. */
export function LeaveButton({ onClick, ...rest }: Omit<BtnProps, 'onClick'> & { onClick: () => void }) {
  const leave = useContext(Leave);
  return <Button {...rest} onClick={() => leave(onClick)} />;
}
/**
 * A form that takes no typing while its request is under way: what is typed then would stand in nothing that was sent. Whoever leaves the page, or the
 * tab in which it stands, with something in it that was not sent is asked first; not with `asks` false, where nobody is signed in yet.
 */
export function Form({ busy = false, held = false, asks = true, children, onSubmit, ...rest }: FormHTMLAttributes<HTMLFormElement> & { busy?: boolean; /** It holds something that no control shows, or that still has to be confirmed. */ held?: boolean; asks?: boolean }) {
  const inside = useContext(InDialog);
  const { box: ref, dirty, onInput, onSubmit: sent, ...look } = useEntered<HTMLFormElement>(held);
  const [drop, setDrop] = useState<(() => void) | null>(null);
  const inTab = useCallback(() => !!ref.current?.closest('[role=tabpanel]'), [ref]);
  useUnsaved(asks && !inside && dirty, inTab);
  const leave = useCallback((go: () => void) => { if (dirty()) setDrop(() => go); else go(); }, [dirty]);
  useLayoutEffect(() => (busy && ref.current ? lockForm(ref.current) : undefined), [busy, ref]);
  return (
    <form ref={ref} aria-busy={busy || undefined} {...rest} {...look} onInput={(e) => { if (!(e.target as Element).closest('dialog') || inside) onInput(e); }} onSubmit={(e) => { sent(); onSubmit?.(e); }}>
      <Leave.Provider value={leave}>{children}</Leave.Provider>
      {drop && <DropDialog drop={drop} onClose={() => setDrop(null)} />}
    </form>
  );
}

/** Somebody's word for exactly one thing. When that thing is another one, the word is taken back, and the page says so. */
export interface Agreed { yes: boolean; gone: boolean; set: (on: boolean) => void; takeBack: () => void }
/** `to` holds everything that the sentence beside the tick speaks of. */
export function useAgreed(to: string): Agreed {
  const [s, setS] = useState<{ to: string | null; gone: boolean }>({ to: null, gone: false });
  if (s.to !== null && s.to !== to) setS({ to: null, gone: true });
  return { yes: s.to === to, gone: s.gone && s.to === null, set: (on) => setS({ to: on ? to : null, gone: false }), takeBack: () => setS((x) => ({ to: null, gone: x.gone || x.to !== null })) };
}
/** The only kind of tick with which a person vouches for something. Every one of them is listed in section 37 of the contract, under its name. */
export function Agree({ name, label, hint, agreed }: { name: string; label: ReactNode; hint?: ReactNode; agreed: Agreed }) {
  const t = useT();
  return (
    <div data-agree={name}><Check label={label} hint={hint} checked={agreed.yes} onChange={(e) => agreed.set(e.target.checked)} />
      <div role="status">{agreed.gone && <p className="field-error" data-testid="agree-again">{t('This is no longer ticked, because what it refers to has changed. Look at it again, then tick it.', 'Tanda ini telah dibuang, kerana perkara yang dirujuknya telah berubah. Semak semula, kemudian tandakan.')}</p>}</div></div>
  );
}
/** For a question whose one button is the word: while it was open, what it is about became another thing. The button waits until somebody has looked. */
export function useLookAgain(to: string | undefined) {
  const t = useT();
  const [seen, setSeen] = useState(to);
  const wait = seen !== to;
  return { wait, note: wait && <div data-testid="look-again"><Notice tone="warn" live title={t('This changed while it was open', 'Ini berubah semasa ia terbuka')} actions={<Button small onClick={() => setSeen(to)}>{t('I have looked again', 'Saya telah menyemak semula')}</Button>}>{t('What you were asked about is no longer the same. Read it again before you go on.', 'Perkara yang ditanya tidak lagi sama. Baca semula sebelum meneruskan.')}</Notice></div> };
}
/** Under a form that stayed open because typing went on. */
export function MoreTyped({ on }: { on: boolean }) {
  const t = useT();
  return on ? <Notice tone="warn" live>{t('Saved. What you typed after that is not saved yet.', 'Disimpan. Apa yang anda taip selepas itu belum disimpan.')}</Notice> : null;
}
/** A dialog whose one action needs confirming, with an optional reason of a minimum length. */
export function Confirm({ title, children, action, danger, reason, ready = true, about, to, held, onDone, onClose }: {
  /** Everything that it speaks of and that can change while it is open. */ to?: string;
  /** See Dialog. */ held?: boolean;
  /** The id of what has to be heard when it opens. */ about?: string;
  /** False while something in the dialog is still to be agreed to. */ ready?: boolean;
  title: string; children?: ReactNode; action: string; danger?: boolean; reason?: { label: string; hint?: string; min: number }; onDone: (reason: string) => Promise<unknown>; onClose: () => void;
}) {
  const t = useT();
  const [text, setText] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const { wait, note } = useLookAgain(to);
  const short = wait || !ready || (reason ? text.trim().length < reason.min : false);
  const go = async () => {
    setBusy(true); setError(null);
    try { await onDone(text.trim()); onClose(); } catch (e) { setError(e); setBusy(false); }
  };
  return (
    <Dialog title={title} onClose={onClose} about={about} held={held}>
      <Form busy={busy} onSubmit={(e) => { e.preventDefault(); if (!short) void go(); }}>
        {children}{note}
        {reason && <AreaField label={reason.label} hint={reason.hint ?? (reason.min > 1 ? t('At least ' + reason.min + ' characters. It is kept in the audit log.', 'Sekurang-kurangnya ' + reason.min + ' aksara. Ia disimpan dalam log audit.') : undefined)} value={text} onChange={(e) => setText(e.target.value)} required={reason.min > 0} />}
        <ErrorNote error={error} />
        <div className="dialog-actions"><Button onClick={onClose}>{t('Cancel', 'Batal')}</Button><Button type="submit" kind={danger ? 'danger' : 'primary'} busy={busy} disabled={short}>{action}</Button></div>
      </Form>
    </Dialog>
  );
}

export function Tabs({ label, tabs, value, onChange }: { label: string; tabs: { id: string; label: ReactNode; count?: number }[]; value: string; onChange: (id: string) => void }) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => { ref.current?.querySelector('[aria-selected=true]')?.scrollIntoView({ block: 'nearest', inline: 'nearest' }); }, [value]);
  const pick = (id: string) => { if (id === value) return false; if (!mayLeave(true)) return false; onChange(id); return true; };
  const move = (by: number) => {
    const i = tabs.findIndex((x) => x.id === value);
    const next = tabs[(i + by + tabs.length) % tabs.length]!;
    if (!pick(next.id)) return;
    ref.current?.querySelector<HTMLElement>('[data-tab="' + next.id + '"]')?.focus();
  };
  return (
    <div className="tabs" role="tablist" aria-label={label} ref={ref} onKeyDown={(e) => { if (e.key === 'ArrowRight') { e.preventDefault(); move(1); } else if (e.key === 'ArrowLeft') { e.preventDefault(); move(-1); } }}>
      {tabs.map((x) => (
        <button key={x.id} type="button" role="tab" data-tab={x.id} id={'tab-' + x.id} aria-selected={x.id === value} aria-controls="tabpanel" tabIndex={x.id === value ? 0 : -1} onClick={() => pick(x.id)}>
          {x.label}{x.count ? <span className="count">{x.count}</span> : null}
        </button>
      ))}
    </div>
  );
}
/** A small set of choices shown side by side. */
export function Choice<V extends string>({ label, value, options, onChange, disabled, error }: { label: string; value: V | ''; options: { value: V; label: ReactNode }[]; onChange: (v: V) => void; disabled?: boolean; error?: string | null }) {
  const name = useId();
  return (
    <fieldset className="choice" disabled={disabled} {...(error ? { 'aria-describedby': name + '-e' } : {})}>
      <legend>{label}</legend>
      <div>{options.map((o) => (
        <label key={o.value}><input type="radio" name={name} value={o.value} checked={o.value === value} onChange={() => onChange(o.value)} /><span>{o.label}</span></label>
      ))}</div>
      {error && <p className="field-error" id={name + '-e'} role="alert">{error}</p>}
    </fieldset>
  );
}

export interface Column<R> { head: string; cell: (r: R) => ReactNode; num?: boolean; main?: boolean }
/** A ruled table on wide screens; each row becomes a short labelled list on a phone. */
export function Table<R>({ rows, columns, rowKey, caption }: { rows: readonly R[]; columns: Column<R>[]; rowKey: (r: R) => string; caption: string }) {
  return (
    <div className="table-wrap" role="region" aria-label={caption} tabIndex={0}>
      <table className="table">
        <caption className="sr">{caption}</caption>
        <thead><tr>{columns.map((c, i) => <th key={i} scope="col" className={c.num ? 'num' : undefined}>{c.head}</th>)}</tr></thead>
        <tbody>{rows.map((r) => (
          <tr key={rowKey(r)}>{columns.map((c, i) => <td key={i} data-label={c.head} className={(c.num ? 'num' : '') + (c.main ? ' main' : '')}><span className="cell">{c.cell(r)}</span></td>)}</tr>
        ))}</tbody>
      </table>
    </div>
  );
}
/** The server keeps some lists short and says how many there are. */
export function Cut({ shown, total, newest }: { shown: number; total: number | undefined; newest?: boolean }) {
  const t = useT();
  if (total === undefined || total <= shown) return null;
  return <p className="muted" data-testid="cut">{newest ? t('These are the newest ' + num(shown) + ' of ' + num(total) + '.', 'Ini ' + num(shown) + ' yang terbaharu daripada ' + num(total) + '.') : t(num(shown) + ' of ' + num(total) + ' are listed here.', num(shown) + ' daripada ' + num(total) + ' disenaraikan di sini.')}</p>;
}
export function More({ next, busy, load }: { next: string | null; busy: boolean; load: () => Promise<void> }) {
  const t = useT();
  return next ? <div className="more"><Button busy={busy} onClick={() => void load()}>{t('Show more', 'Papar lagi')}</Button></div> : null;
}

export function ClassBadge({ c }: { c: Classification }) {
  const t = useT();
  return <span className={'class-badge ' + c}><span className="sr">{t('Classification: ', 'Pengelasan: ')}</span>{(c === 'confidential' || c === 'restricted') && <Icon name="lock" size={14} />}{classificationName(c)}</span>;
}
/** The rule in the margin: dotted for machine text, one line for text a person edited, a double line once certified. */
export const Rule = ({ state }: { state: TextState }) => <span className={'rule ' + state} aria-hidden="true" />;
export function ItemState({ status }: { status: ItemStatus }) {
  return <span className={'state ' + status}>{status === 'failed' ? <Icon name="warning" size={16} /> : <Rule state={status === 'certified' ? 'certified' : 'machine'} />}{itemStatusName(status)}</span>;
}
/** `counted`: the words already say how much, so no share is added to them. */
export function Progress({ value, label, counted }: { value: number | null; label: string; counted?: boolean }) {
  return (
    <div className="progress">
      <progress max={1} {...(value === null ? {} : { value })} aria-label={label} />
      <span>{label}{!counted && value !== null && value > 0 ? ' ' + Math.round(value * 100) + '%' : ''}</span>
    </div>
  );
}
export function Copy({ text, label }: { text: string; label: string }) {
  const t = useT();
  const [done, setDone] = useState(false);
  return <Button small icon={done ? 'check' : 'link'} onClick={() => void navigator.clipboard.writeText(text).then(() => { setDone(true); toast(t('Copied', 'Disalin')); }, () => toast(t('Copying is blocked here. Select the text and copy it by hand.', 'Penyalinan disekat di sini. Pilih teks dan salin sendiri.')))}>{label}</Button>;
}
export const Hash = ({ value }: { value: string }) => <code className="hash">{value}</code>;
export function Facts({ rows }: { rows: [ReactNode, ReactNode][] }) {
  return <dl className="facts">{rows.map(([k, v], i) => <div key={i}><dt>{k}</dt><dd>{v}</dd></div>)}</dl>;
}

let toasts: { id: number; text: string }[] = [];
const tsubs = new Set<() => void>();
let tid = 0;
onLeave(() => { toasts = []; tsubs.forEach((f) => f()); });
export function toast(text: string) {
  const id = ++tid;
  // The same words again replace the earlier ones instead of piling up.
  toasts = [...toasts.filter((x) => x.text !== text).slice(-2), { id, text }];
  tsubs.forEach((f) => f());
  setTimeout(() => { toasts = toasts.filter((x) => x.id !== id); tsubs.forEach((f) => f()); }, 4500);
}
export function Toasts() {
  const list = useSyncExternalStore((f) => { tsubs.add(f); return () => { tsubs.delete(f); }; }, () => toasts);
  return <div className="toasts" role="status" aria-live="polite">{list.map((x) => <p key={x.id}>{x.text}</p>)}</div>;
}
