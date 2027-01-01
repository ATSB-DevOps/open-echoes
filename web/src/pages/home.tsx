import { canAdd, hasContentAccess, platformRole, atLeast } from '../lib/access';
import { useT } from '../lib/i18n';
import { useGet, usePaged } from '../lib/query';
import { Link } from '../lib/router';
import { useSession } from '../lib/session';
import type { Department, ItemSummary, Page, User, Workspace } from '../lib/types';
import { UnsentBatches } from '../ui/batches';
import { OnThisDevice } from '../ui/device';
import { Icon } from '../ui/icons';
import { ItemList } from '../ui/items';
import { RestoreNotice } from '../ui/restore';
import { Empty, ErrorNote, LinkButton, Loading, More, PageHead, Section } from '../ui/kit';

export default function Home() {
  const t = useT();
  const { me } = useSession();
  const content = hasContentAccess(me);
  return (
    <div className="page">
      <PageHead title={t('My work', 'Kerja saya')} actions={canAdd(me) && <LinkButton kind="primary" icon="plus" href="/add">{t('Add a recording or file', 'Tambah rakaman atau fail')}</LinkButton>} />
      <OnThisDevice owner={me.user.id} />
      {canAdd(me) && <UnsentBatches />}
      <RestoreNotice />
      {atLeast(platformRole(me), 'admin') && <FirstSteps />}
      {content ? <Work /> : me.suspended.length ? <p className="muted">{t('Your items appear here again when your access is restored.', 'Item anda muncul semula di sini apabila akses dipulihkan.')}</p> : !platformRole(me) && <Empty title={t('You have no access yet', 'Anda belum ada akses')}>{t('Ask your department admin to give you access to a department or a case.', 'Minta pentadbir jabatan memberi anda akses kepada jabatan atau kes.')}</Empty>}
    </div>
  );
}

function Work() {
  const t = useT();
  const { me } = useSession();
  const review = usePaged<ItemSummary>('/items?status=needs_review'), busy = usePaged<ItemSummary>('/items?status=processing'), wait = usePaged<ItemSummary>('/items?status=uploaded'), failed = usePaged<ItemSummary>('/items?status=failed');
  const spaces = useGet<Page<Workspace>>('/workspaces');
  const where = (i: ItemSummary) => spaces.data?.items.find((w) => w.id === i.workspace_id)?.name ?? '';
  const error = review.error ?? busy.error;
  if (!review.items || !busy.items) return error ? <ErrorNote error={error} retry={() => { review.reload(); busy.reload(); }} /> : <Loading />;
  const moving = [...busy.items, ...(wait.items ?? [])];
  const nothing = !review.items.length && !moving.length && !failed.items?.length;
  if (nothing) {
    return <Empty title={t('Nothing is waiting for you', 'Tiada apa-apa menunggu anda')} action={canAdd(me) ? <LinkButton href="/workspaces">{t('Open a case or project', 'Buka kes atau projek')}</LinkButton> : undefined}>{t('Recordings and documents appear here when they are ready to be checked.', 'Rakaman dan dokumen muncul di sini apabila sedia untuk disemak.')}</Empty>;
  }
  return (
    <>
      {!!failed.items?.length && <Section title={t('Needs your attention', 'Perlu perhatian anda')}><ItemList items={failed.items} where={where} /></Section>}
      {review.items.length > 0 && <Section title={t('To check', 'Untuk disemak')}><ItemList items={review.items} where={where} /><More next={review.next} busy={review.busy} load={review.loadMore} /></Section>}
      {moving.length > 0 && <Section title={t('Being processed', 'Sedang diproses')}><ItemList items={moving} where={where} /></Section>}
    </>
  );
}

/** Shown to a system administrator until each step is really done. */
function FirstSteps() {
  const t = useT();
  const { status } = useSession();
  const depts = useGet<Page<Department>>('/departments'), users = useGet<Page<User>>('/users'), spaces = useGet<Page<Workspace>>('/workspaces');
  if (!depts.data || !users.data) return null;
  const bare = depts.data.items.find((d) => d.admin_state === 'empty');
  const steps = [
    { done: status.mail.configured && status.mail.working, href: '/settings', label: t('Set up email, so people can receive sign-in codes', 'Sediakan e-mel supaya pengguna boleh menerima kod log masuk') },
    { done: status.ai.configured && status.ai.enabled, href: '/settings', label: t('Enter the Google key, so recordings can be transcribed', 'Masukkan kunci Google supaya rakaman boleh ditranskripsi') },
    { done: depts.data.items.length > 0, href: '/departments', label: t('Add the first department', 'Tambah jabatan pertama') },
    { done: users.data.items.length > 1, href: '/people', label: t('Invite people', 'Jemput pengguna') },
    { done: depts.data.items.length > 0 && !bare, href: '/people' + (bare ? '?access=' + bare.id : ''), label: bare ? t('Choose the first admin of ' + bare.name, 'Pilih pentadbir pertama ' + bare.name) : t('Choose the first admin of each department', 'Pilih pentadbir pertama setiap jabatan') },
    { done: (spaces.data?.items.length ?? 1) > 0, href: '/workspaces', label: t('A department admin creates the first case or project', 'Pentadbir jabatan mewujudkan kes atau projek pertama') },
  ];
  const next = steps.findIndex((s) => !s.done);
  if (next < 0) return null;
  return (
    <Section title={t('Getting Echoes ready', 'Menyediakan Echoes')}>
      <ol className="steps">{steps.map((s, i) => <li key={i} className={s.done ? 'done' : i === next ? 'next-one' : ''}><span className="step-mark">{s.done ? <Icon name="check" size={16} /> : i + 1}</span>{s.done ? <span>{s.label}<span className="sr"> {t('(done)', '(selesai)')}</span></span> : <Link href={s.href}>{s.label}</Link>}</li>)}</ol>
    </Section>
  );
}
