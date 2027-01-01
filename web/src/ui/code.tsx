import { useEffect, useRef, useState, type FormEvent, type ReactNode } from 'react';
import { ApiError, post } from '../lib/api';
import { useT } from '../lib/i18n';
import { useAction } from '../lib/query';
import type { MfaMethod, StepUpProof, StepUpTicket } from '../lib/types';
import { Button, Dialog, ErrorNote, Field, Form, Loading, useLookAgain } from './kit';

/** One field for six digits. A pasted "123 456" and the phone's own suggestion both work. */
export function CodeInput({ value, onChange, onFull, disabled }: { value: string; onChange: (v: string) => void; onFull: (v: string) => void; disabled?: boolean }) {
  const t = useT();
  const ref = useRef<HTMLInputElement>(null);
  useEffect(() => { ref.current?.focus(); }, []);
  return (
    <Field label={t('6-digit code', 'Kod 6 digit')}>
      {(p) => <input {...p} ref={ref} className="code-input" name="code" inputMode="numeric" autoComplete="one-time-code" required disabled={disabled} value={value}
        onChange={(e) => { const v = e.target.value.replace(/\D/g, '').slice(0, 6); onChange(v); if (v.length === 6 && v !== value) onFull(v); }} />}
    </Field>
  );
}

/** Counts down to the moment another email may be asked for. */
export function Resend({ after, send }: { after: number; send: () => Promise<number> }) {
  const t = useT();
  const [until, setUntil] = useState(() => Date.now() + after * 1000);
  const [now, setNow] = useState(() => Date.now());
  const [sent, setSent] = useState(false);
  useEffect(() => { const i = setInterval(() => setNow(Date.now()), 500); return () => clearInterval(i); }, []);
  const act = useAction(async () => {
    try { const s = await send(); setSent(true); setUntil(Date.now() + s * 1000); } catch (e) {
      if (e instanceof ApiError && e.retryAfter) setUntil(Date.now() + e.retryAfter * 1000);
      throw e;
    }
  });
  const left = Math.ceil((until - now) / 1000);
  return (
    <div className="stack">
      <div className="row">
        <Button small kind="quiet" busy={act.busy} disabled={left > 0} onClick={() => void act.run()}>
          {left > 0 ? t('Send another code in ' + left + ' s', 'Hantar kod lain dalam ' + left + ' s') : t('Send another code', 'Hantar kod lain')}
        </Button>
      </div>
      <p className="muted small-text" role="status">{sent && !act.error ? t('A new code is on its way. The earlier one no longer works.', 'Kod baharu sedang dihantar. Kod yang lama tidak lagi berfungsi.') : ''}</p>
      <ErrorNote error={act.error} />
    </div>
  );
}
export function SentTo({ method, to }: { method: MfaMethod; to: string | undefined }) {
  const t = useT();
  return <p>{method === 'totp' ? t('Open your authenticator app and type the code shown for Echoes.', 'Buka aplikasi pengesah anda dan taip kod yang dipaparkan untuk Echoes.')
    : <>{t('We sent a code to ', 'Kami telah menghantar kod ke ')}<strong>{to ?? t('your email', 'e-mel anda')}</strong>{t('. It works for 10 minutes. If it is not there, look in the spam folder.', '. Ia sah selama 10 minit. Jika tiada, semak folder spam.')}</>}</p>;
}

/**
 * Asks for a fresh code before something serious. Opening it asks the server for a ticket (and an email, for people
 * who use emailed codes); `onProof` then does the action with that ticket and code.
 */
export function StepUp({ title, action, danger, children, to, held, onProof, onClose }: {
  /** Everything that it speaks of and that can change while it is open. */ to?: string; /** See Dialog. */ held?: boolean;
  title: string; action: string; danger?: boolean; children?: ReactNode; onProof: (p: StepUpProof) => Promise<unknown>; onClose: () => void;
}) {
  const t = useT();
  const [ticket, setTicket] = useState<StepUpTicket | null>(null);
  const [code, setCode] = useState('');
  const asked = useRef(false);
  const ask = useAction(async () => setTicket(await post<StepUpTicket>('/auth/step-up')));
  const { run: askNow } = ask;
  useEffect(() => { if (!asked.current) { asked.current = true; void askNow(); } }, [askNow]);
  const act = useAction(async (c: string) => { await onProof({ ticket: ticket!.ticket, code: c }); });
  const { wait, note } = useLookAgain(to);
  const go = async (c: string) => { if (await act.run(c)) onClose(); else setCode(''); };
  const expired = act.error instanceof ApiError && act.error.code === 'ticket_expired';
  return (
    <Dialog title={title} onClose={onClose} held={held}>
      <Form busy={act.busy} onSubmit={(e: FormEvent) => { e.preventDefault(); if (code.length === 6 && !wait) void go(code); }}>
        {children}{note}
        {ask.error ? <ErrorNote error={ask.error} retry={() => void ask.run()} /> : !ticket ? <Loading label={t('Preparing the check', 'Menyediakan semakan')} /> : (
          <>
            <p>{t('This needs a fresh code, to be sure it is you.', 'Ini memerlukan kod baharu, untuk memastikan ia memang anda.')}</p>
            <SentTo method={ticket.method} to={ticket.sent_to} />
            <CodeInput value={code} onChange={setCode} onFull={() => {}} disabled={act.busy} />
            {ticket.method === 'email' && <Resend after={ticket.resend_after_s ?? 60} send={async () => { const r = await post<{ resend_after_s?: number }>('/auth/code/resend', { ticket: ticket.ticket }); return r.resend_after_s ?? 60; }} />}
          </>
        )}
        <ErrorNote error={act.error} {...(expired ? { retry: () => { act.clear(); setTicket(null); void ask.run(); } } : {})} />
        <div className="dialog-actions"><Button onClick={onClose}>{t('Cancel', 'Batal')}</Button><Button type="submit" kind={danger ? 'danger' : 'primary'} busy={act.busy} disabled={!ticket || wait || code.length !== 6}>{action}</Button></div>
      </Form>
    </Dialog>
  );
}
