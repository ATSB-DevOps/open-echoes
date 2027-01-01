import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { ApiError, BASE, post } from '../lib/api';
import { compareStatement } from '../lib/compare';
import { classificationName } from '../lib/format';
import { useT } from '../lib/i18n';
import { setCached, useAction, useGet, invalidate } from '../lib/query';
import { navigate } from '../lib/router';
import { useSession } from '../lib/session';
import type { Classification, Handover, SignerRole, Signing, Statement, StepUpTicket } from '../lib/types';
import { ChangeList } from '../ui/changes';
import { CodeInput, Resend, SentTo } from '../ui/code';
import { Mark } from '../ui/icons';
import { Agree, Button, Choice, ErrorNote, Form, LeaveButton, Load, Loading, Notice, TextField, useAgreed } from '../ui/kit';
import { SignaturePad, ThumbprintInput } from '../ui/pad';
import { LanguageSwitch } from '../ui/shell';
import { fromWitness, Written, type Text } from './statement';

function Screen({ level, children }: { level?: Classification; children: ReactNode }) {
  const t = useT();
  const title = t('Signature', 'Tandatangan');
  useEffect(() => { document.title = title + ' - Echoes'; }, [title]);
  return (
    <main className="sign" id="main">
      <header className="sign-head"><span className="wordmark"><Mark size={26} />Echoes</span>{level && <span className="muted">{classificationName(level)}</span>}<LanguageSwitch /></header>
      {children}
    </main>
  );
}
const given = (e: unknown) => e instanceof ApiError && e.code === 'already_signed';
/** The version was read back without an interpreter, so nobody has to sign as one. */
const needless = (e: unknown) => e instanceof ApiError && e.code === 'signer_not_needed';
const moved = (e: unknown) => e instanceof ApiError && e.code === 'version_conflict';
/** Nobody knows who said some of it. The officer sees which part; whoever holds the device only learns that it has to wait. */
const waits = (e: unknown) => e instanceof ApiError && e.code === 'speaker_unconfirmed';

/** The text and one signature under it. Written for each signer anew: a name typed by one is never offered to the next. */
function SignForm({ s, role, knownAs, send, busy, error, other }: {
  s: Text; role: SignerRole; knownAs: string; send: (body: object) => void; busy: boolean; error: unknown; other: ReactNode;
}) {
  const t = useT();
  const [name, setName] = useState(knownAs);
  const [method, setMethod] = useState<'drawn' | 'thumbprint'>('drawn');
  const [png, setPng] = useState<string | null>(null);
  /** A signature belongs to the name that stood there when it was given. A name that came later counts once its field is left. */
  const signedAs = useRef<string | null>(null), [taken, setTaken] = useState(false), [pad, setPad] = useState(0);
  const drawn = (p: string | null) => { if (p) { setTaken(false); signedAs.current ??= name.trim() || null; } else { signedAs.current = null; if (png) agree.takeBack(); } setPng(p); };
  const takeAway = () => { if (png) { setTaken(true); setPad((n) => n + 1); agree.takeBack(); } signedAs.current = null; setPng(null); };
  const consent = {
    witness: t('I have read this statement, or it was read to me, and I was able to correct it. It is true to the best of my knowledge. I sign it of my own free will.', 'Saya telah membaca pernyataan ini, atau ia telah dibacakan kepada saya, dan saya diberi peluang membetulkannya. Ia benar setakat pengetahuan saya. Saya menandatanganinya dengan rela hati.'),
    officer: t('I recorded this statement and had it read back to the witness before it was signed.', 'Saya merekodkan pernyataan ini dan ia telah dibacakan kepada saksi sebelum ditandatangani.'),
    interpreter: t('I interpreted this statement to the witness truly and to the best of my ability.', 'Saya telah menterjemahkan pernyataan ini kepada saksi dengan benar dan sebaik mungkin.'),
  }[role];
  const text = useMemo(() => JSON.stringify([s.header, s.blocks]), [s]);
  const agree = useAgreed(JSON.stringify([role, name.trim(), method, consent, text]));
  return (
    <>
      <h1>{role === 'witness' ? t('Please read and sign', 'Sila baca dan tandatangan') : t('Sign the statement', 'Tandatangani pernyataan')}</h1>
      <section className="sheet-paper large" aria-label={t('The statement', 'Pernyataan')}><Written s={s} /></section>
      <Form busy={busy} held={!!png} className="form roomy" onSubmit={(e) => { e.preventDefault(); send({ signer_name: name.trim(), signer_role: role, method, image_png_base64: png, consent_text: consent }); }}>
        <TextField label={t('Full name', 'Nama penuh')} required autoComplete="off" value={name} onChange={(e) => { setName(e.target.value); if (signedAs.current !== null && e.target.value.trim() !== signedAs.current) takeAway(); }} onBlur={() => { if (png) signedAs.current ??= name.trim() || null; }} />
        <Choice label={t('Sign with', 'Tandatangan dengan')} value={method} onChange={(m) => { setMethod(m); takeAway(); }} options={[{ value: 'drawn', label: t('Finger or pen on this screen', 'Jari atau pen pada skrin ini') }, { value: 'thumbprint', label: t('Thumbprint picture', 'Gambar cap ibu jari') }]} />
        {method === 'drawn' ? <SignaturePad key={pad} label={t('Signature', 'Tandatangan')} onChange={drawn} /> : <ThumbprintInput key={pad} onChange={drawn} />}
        <div role="status">{taken && <p className="field-error" data-testid="signature-again">{t('The signature was taken away, because the name or the way of signing has changed. Please sign again.', 'Tandatangan telah dibuang, kerana nama atau cara menandatangani telah berubah. Sila tandatangan semula.')}</p>}</div>
        <Agree name="sign" label={consent} agreed={agree} />
        <ErrorNote error={error} />
        <div className="form-actions"><Button type="submit" kind="primary" busy={busy} disabled={!png || !agree.yes || !name.trim()}>{t('Sign', 'Tandatangan')}</Button>{other}</div>
      </Form>
    </>
  );
}

/** The officer signs in their own session. Witnesses and interpreters sign only after the device was handed over. */
export default function SignPage({ params }: { params: Record<string, string> }) {
  const q = useGet<Statement>('/statements/' + params.id);
  return <Load q={q}>{(s) => <Officer s={s} />}</Load>;
}
function Officer({ s: live }: { s: Statement }) {
  const t = useT();
  const { me } = useSession();
  // What is read here is what is signed: a newer version never slips in under the reader's eyes.
  const [s] = useState(live);
  const [done, setDone] = useState(false);
  const back = '/statements/' + s.id;
  const leave = (force = false) => navigate(back, { replace: true, force });
  const send = useAction(async (body: object) => {
    const n = await post<Statement>(back + '/sign', { ...body, expected_version: s.version });
    setDone(true);
    setCached<Statement>(back, () => n);
    invalidate('/items/' + s.item_id);
  });
  const stale = moved(send.error) || waits(send.error) || given(send.error);
  const before = live.signatures.find((x) => x.signer_role === 'officer');
  useEffect(() => { if (stale) invalidate(back); }, [stale, back]);
  useEffect(() => { if (done) navigate(back, { replace: true, force: true }); }, [done, back]);
  const open = live.status === 'read_back' || live.status === 'signed';
  return (
    <Screen level={s.classification}>
      {!done && live.version !== s.version ? (
        <div className="stack"><h1>{t('The statement changed', 'Pernyataan telah berubah')}</h1><Notice tone="danger">{t('It is no longer the one that was on this screen, so nothing was signed. It has to be read again before it is signed.', 'Ia bukan lagi pernyataan yang dipaparkan pada skrin ini, jadi tiada apa-apa ditandatangani. Ia perlu dibaca semula sebelum ditandatangani.')}</Notice>
          <section className="sheet-paper"><ChangeList list={compareStatement(s, live)} /></section>
          <div><Button kind="primary" onClick={() => leave(true)}>{t('Back to the statement', 'Kembali ke pernyataan')}</Button></div></div>
      ) : !done && live.blocks.some((b) => b.speaker_unknown) ? <Notice tone="warn" actions={<Button small onClick={() => leave(true)}>{t('Back to the statement', 'Kembali ke pernyataan')}</Button>}>{t('This statement cannot be signed yet: for some of its words nobody knows who said them. Nothing was signed.', 'Pernyataan ini belum boleh ditandatangani: bagi sebahagian perkataannya, tiada sesiapa tahu siapa yang menuturkannya. Tiada apa-apa ditandatangani.')}</Notice>
        : !done && before ? <Notice tone="warn" actions={<Button small onClick={() => leave(true)}>{t('Back to the statement', 'Kembali ke pernyataan')}</Button>}>{t('An officer has already signed this version: ', 'Seorang pegawai telah menandatangani versi ini: ')}<bdi>{before.signer_name}</bdi>.</Notice>
        : !open ? <Notice tone="warn" actions={<Button small onClick={() => leave()}>{t('Back to the statement', 'Kembali ke pernyataan')}</Button>}>{t('This statement cannot be signed now. It must be read back first, or it is already locked.', 'Pernyataan ini tidak boleh ditandatangani sekarang. Ia perlu dibacakan dahulu, atau telah dikunci.')}</Notice>
        : <SignForm s={s} role="officer" knownAs={me.user.display_name} send={(b) => void send.run(b)} busy={send.busy} error={send.error} other={<LeaveButton kind="quiet" onClick={() => leave(true)}>{t('Not now', 'Bukan sekarang')}</LeaveButton>} />}
    </Screen>
  );
}

/**
 * The device in the hands of a witness or an interpreter. The server answers nothing but this text until the officer
 * proves who they are, so there is nothing else to open here, in another tab or after a reload.
 */
export function HandedScreen({ handover, onBack }: { handover: Handover; onBack: () => Promise<void> }) {
  const t = useT();
  const path = '/statements/' + handover.statement_id + '/signing';
  const q = useGet<Signing>(path);
  const [signed, setSigned] = useState(false);
  const [back, setBack] = useState(false);
  const send = useAction(async (body: object) => { await post('/statements/' + handover.statement_id + '/sign', { ...body, expected_version: handover.version }); setSigned(true); });
  // The next signer on this device must not find what this one was shown or typed.
  useEffect(() => () => { invalidate(path); }, [path]);
  const s = q.data;
  const top = signed || back || !!s?.signed || given(send.error) || needless(send.error) || moved(send.error) || moved(q.error) || waits(send.error) || waits(q.error);
  useEffect(() => { document.querySelector('dialog.cover')?.scrollTo(0, 0); if (top) window.scrollTo(0, 0); }, [top]);
  const again = async () => { if (s) fromWitness({ id: handover.statement_id, version: handover.version, header: s.header, blocks: s.blocks }); await onBack(); };
  const give = <GiveBack handover={handover} onBack={again} {...(back && !signed ? { onStay: () => setBack(false) } : {})} />;
  return (
    <Screen {...(s ? { level: s.classification } : {})}>
      {signed || s?.signed ? <div className="sign-done"><h1>{t('Thank you. Your signature is recorded.', 'Terima kasih. Tandatangan anda telah direkodkan.')}</h1><p>{t('Please hand the device back to the officer.', 'Sila serahkan semula peranti kepada pegawai.')}</p>{give}</div>
        : needless(send.error) ? <div className="sign-done"><h1>{t('This signature is not needed', 'Tandatangan ini tidak diperlukan')}</h1><p>{t('Nothing has been signed. Please give the device back to the officer.', 'Tiada apa-apa ditandatangani. Sila serahkan semula peranti kepada pegawai.')}</p>{give}</div>
        : given(send.error) ? <div className="sign-done"><h1>{t('This has already been signed', 'Ini telah pun ditandatangani')}</h1><p>{t('Nothing was signed a second time. Please hand the device back to the officer, and say so if something was wrong with the signature.', 'Tiada apa-apa ditandatangani kali kedua. Sila serahkan semula peranti kepada pegawai, dan beritahu jika ada yang salah dengan tandatangan itu.')}</p>{give}</div>
        : moved(send.error) || moved(q.error) ? <div className="stack"><h1>{t('The statement changed', 'Pernyataan telah berubah')}</h1><Notice tone="danger">{t('It is no longer the one that was on this screen, so nothing was signed. Please hand the device back to the officer. The statement has to be read again before it is signed.', 'Ia bukan lagi pernyataan yang dipaparkan pada skrin ini, jadi tiada apa-apa ditandatangani. Sila serahkan semula peranti kepada pegawai. Pernyataan perlu dibaca semula sebelum ditandatangani.')}</Notice>{give}</div>
          : waits(send.error) || waits(q.error) ? <div className="stack"><h1>{t('This is not ready to be signed', 'Ini belum sedia untuk ditandatangani')}</h1><p>{t('Nothing has been signed. There is nothing you need to do. Please hand the device back to the officer.', 'Tiada apa-apa ditandatangani. Anda tidak perlu berbuat apa-apa. Sila serahkan semula peranti kepada pegawai.')}</p>{give}</div>
          : back ? <div className="stack"><h1>{t('Back to the officer', 'Kembali kepada pegawai')}</h1><p>{t('Nothing has been signed.', 'Tiada apa-apa ditandatangani.')}</p>{give}</div>
            : s ? <SignForm s={s} role={handover.role} knownAs={s.suggested_name ?? ''} send={(b) => void send.run(b)} busy={send.busy} error={send.error} other={<LeaveButton kind="quiet" onClick={() => setBack(true)}>{t('Give it back to the officer', 'Kembalikan kepada pegawai')}</LeaveButton>} />
              : q.error ? <div className="stack"><ErrorNote error={q.error} retry={q.reload} />{give}</div> : <Loading />}
    </Screen>
  );
}

function GiveBack({ handover, onBack, onStay }: { handover: Handover; onBack: () => Promise<void>; onStay?: () => void }) {
  const t = useT();
  const [password, setPassword] = useState('');
  const [ticket, setTicket] = useState<StepUpTicket | null>(null);
  const [code, setCode] = useState('');
  const ask = useAction(async () => setTicket(await post<StepUpTicket>('/auth/step-up')));
  const end = useAction(async () => { try { await post('/me/handover/end', ticket ? { step_up: { ticket: ticket.ticket, code } } : { password }); } finally { setPassword(''); setCode(''); } await onBack(); });
  if (handover.ends_with === 'sso') {
    return <section className="panel stack give-back"><h2>{t('For the officer', 'Untuk pegawai')}</h2><p>{t('Sign in with your work account to carry on.', 'Log masuk dengan akaun kerja anda untuk meneruskan.')}</p><div className="form-actions"><a className="btn primary" href={BASE + '/auth/oidc/start'}>{t('Sign in with your work account', 'Log masuk dengan akaun kerja')}</a>{onStay && <Button kind="quiet" onClick={onStay}>{t('Back to signing', 'Kembali menandatangani')}</Button>}</div></section>;
  }
  return (
    <Form busy={end.busy} asks={false} className="panel form give-back" onSubmit={(e) => { e.preventDefault(); void end.run(); }}>
      <h2>{t('For the officer', 'Untuk pegawai')}</h2>
      {ticket ? (
        <><SentTo method={ticket.method} to={ticket.sent_to} /><CodeInput value={code} onChange={setCode} onFull={() => {}} disabled={end.busy} />
          {ticket.method === 'email' && <Resend after={ticket.resend_after_s ?? 60} send={async () => (await post<{ resend_after_s?: number }>('/auth/code/resend', { ticket: ticket.ticket })).resend_after_s ?? 60} />}</>
      ) : <TextField label={t("Officer's password", 'Kata laluan pegawai')} hint={t('Nothing else opens on this device until it is given.', 'Tiada apa-apa lagi dibuka pada peranti ini sehingga ia diberikan.')} type="password" autoComplete="new-password" required value={password} onChange={(e) => setPassword(e.target.value)} />}
      <ErrorNote error={end.error ?? ask.error} />
      <div className="form-actions"><Button type="submit" kind="primary" busy={end.busy} disabled={ticket ? code.length !== 6 : !password}>{t('Carry on', 'Teruskan')}</Button>
        {ticket ? <Button kind="quiet" onClick={() => { setTicket(null); end.clear(); }}>{t('Use the password instead', 'Guna kata laluan')}</Button> : <Button kind="quiet" busy={ask.busy} onClick={() => { end.clear(); void ask.run(); }}>{t('Use a code instead', 'Guna kod')}</Button>}
        {onStay && <Button kind="quiet" onClick={onStay}>{t('Back to signing', 'Kembali menandatangani')}</Button>}</div>
    </Form>
  );
}
