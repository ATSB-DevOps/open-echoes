import { useState } from 'react';
import { atLeast, platformRole } from '../lib/access';
import { ApiError, post } from '../lib/api';
import { dateTime } from '../lib/format';
import { useT } from '../lib/i18n';
import { invalidate, useAction } from '../lib/query';
import { useSession } from '../lib/session';
import type { AdminProposal, Department } from '../lib/types';
import { AreaField, Button, Confirm, ErrorNote, Form, Notice, TextField, toast } from './kit';

/** Someone in the department says no. Used in the strip that every member sees. */
export function ObjectButton({ p, onDone }: { p: AdminProposal; onDone: () => Promise<unknown> | void }) {
  const t = useT();
  const [open, setOpen] = useState(false);
  if (!p.may_object) return null;
  return (
    <>
      <Button small onClick={() => setOpen(true)}>{t('Object', 'Bantah')}</Button>
      {open && <Confirm title={t('Object to this', 'Bantah cadangan ini')} action={t('Object', 'Bantah')} to={JSON.stringify([p.id, p.user.id, p.department])} onClose={() => setOpen(false)} reason={{ label: t('Why?', 'Mengapa?'), min: 5 }} onDone={async (reason) => { await post('/admin-proposals/' + p.id + '/object', { reason }); invalidate('/departments'); toast(t('The proposal is stopped', 'Cadangan dihentikan')); await onDone(); }}>
        <p>{t(p.user.display_name + ' will not become the admin of ' + p.department + '. The system administrators see your name and your reason.', p.user.display_name + ' tidak akan menjadi pentadbir ' + p.department + '. Pentadbir sistem melihat nama dan sebab anda.')}</p>
      </Confirm>}
    </>
  );
}

/** What a system administrator may do for a department that has nobody to give access: only this, and never quietly. */
export function NoAdmin({ d }: { d: Department }) {
  const t = useT();
  const { me, refresh } = useSession();
  const [email, setEmail] = useState(''), [reason, setReason] = useState('');
  const [approving, setApproving] = useState(false);
  const may = atLeast(platformRole(me), 'admin');
  const done = () => { setEmail(''); setReason(''); invalidate('/departments', '/grants'); };
  const first = useAction(async () => { await post('/grants', { email: email.trim(), scope: 'department', scope_id: d.id, role: 'admin' }); done(); toast(t('The department has its admin', 'Jabatan kini mempunyai pentadbir')); });
  const propose = useAction(async () => { await post('/departments/' + d.id + '/admin-proposals', { email: email.trim(), reason: reason.trim() }); done(); });
  const problem = first.error ?? propose.error;
  const error = problem instanceof ApiError && problem.code === 'no_such_user' ? new Error(t('Nobody has an account with that email. Invite them first.', 'Tiada akaun dengan e-mel itu. Jemput mereka dahulu.')) : problem;
  if (d.admin_state === 'ok') return null;
  const field = <TextField label={t('Email of the new admin', 'E-mel pentadbir baharu')} type="email" required value={email} onChange={(e) => setEmail(e.target.value)} />;
  if (d.admin_state === 'empty') {
    return (
      <div className="stack" data-testid="no-admin"><Notice title={t('This department has no admin yet', 'Jabatan ini belum mempunyai pentadbir')}>{t('Choose its first one. After that, only the department itself gives people access.', 'Pilih yang pertama. Selepas itu, hanya jabatan sendiri memberi akses kepada orang.')}</Notice>
        {may && <Form busy={first.busy} className="form-row" onSubmit={(e) => { e.preventDefault(); void first.run(); }}>{field}<div><Button type="submit" kind="primary" busy={first.busy}>{t('Make them the admin', 'Jadikan pentadbir')}</Button></div></Form>}<ErrorNote error={error} /></div>
    );
  }
  const p = d.proposal;
  return (
    <div className="stack" data-testid="no-admin"><Notice tone="warn" title={t('Nobody can give access to this department any more', 'Tiada sesiapa lagi boleh memberi akses kepada jabatan ini')}>{t('It holds material but has no active admin. One system administrator proposes a person and another approves.', 'Ia menyimpan bahan tetapi tiada pentadbir yang aktif. Seorang pentadbir sistem mencadangkan seseorang dan seorang lagi meluluskannya.')}</Notice>
      {p ? (
        <div className="panel stack">
          <p><strong>{t('Proposed: ', 'Dicadangkan: ')}{p.user.display_name}</strong>{p.user.email && ' (' + p.user.email + ')'}, {t('by ', 'oleh ')}{p.proposed_by.name}, {dateTime(p.proposed_at)}</p>
          <p>{p.needs === 'server' ? <>{t('The last admin here lost access through a system administrator, and there is no second one to approve this. Someone who runs the server has to do it, with: ', 'Pentadbir terakhir di sini kehilangan akses melalui tindakan pentadbir sistem, dan tiada pentadbir sistem kedua untuk meluluskannya. Pengurus pelayan perlu melakukannya, dengan arahan: ')}<code className="command">echoes-api approve-admin-proposal {p.id}</code></> : p.needs === 'wait' && p.takes_effect_at ? t('There is no second system administrator, so it takes effect on ' + dateTime(p.takes_effect_at) + '. Until then everyone in the department sees it and can stop it.', 'Tiada pentadbir sistem kedua, jadi ia berkuat kuasa pada ' + dateTime(p.takes_effect_at) + '. Sehingga itu semua orang dalam jabatan melihatnya dan boleh menghentikannya.')
            : p.may_approve ? t('Make sure the department really wants this person.', 'Pastikan jabatan benar-benar mahukan orang ini.') : t('Another system administrator has to approve it.', 'Pentadbir sistem lain perlu meluluskannya.')}</p>
          {(p.may_approve || p.may_object) && <div className="actions">{p.may_approve && <Button kind="primary" onClick={() => setApproving(true)}>{t('Approve', 'Luluskan')}</Button>}<ObjectButton p={p} onDone={refresh} /></div>}
          {approving && <Confirm title={t('Approve the new admin', 'Luluskan pentadbir baharu')} action={t('Approve', 'Luluskan')} to={JSON.stringify([p.id, p.user.id, p.needs])} onClose={() => setApproving(false)} onDone={async () => { await post('/admin-proposals/' + p.id + '/approve'); done(); toast(t('The department has its admin', 'Jabatan kini mempunyai pentadbir')); }}>
            <p>{t(p.user.display_name + ' will be able to open everything in ' + d.name + ' and give others access.', p.user.display_name + ' akan boleh membuka semua dalam ' + d.name + ' dan memberi akses kepada orang lain.')}</p></Confirm>}
        </div>
      ) : may && (
        <Form busy={propose.busy} className="panel form" onSubmit={(e) => { e.preventDefault(); void propose.run(); }}>{field}
          <AreaField label={t('Why this person?', 'Mengapa orang ini?')} hint={t('At least 10 characters. The department and the audit log see it.', 'Sekurang-kurangnya 10 aksara. Jabatan dan log audit melihatnya.')} required value={reason} onChange={(e) => setReason(e.target.value)} />
          <ErrorNote error={error} /><div className="form-actions"><Button type="submit" kind="primary" busy={propose.busy} disabled={reason.trim().length < 10}>{t('Propose', 'Cadangkan')}</Button></div></Form>
      )}
    </div>
  );
}
