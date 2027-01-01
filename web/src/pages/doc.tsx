import { useEffect, useMemo } from 'react';
import { useLang, useT } from '../lib/i18n';
import { parse, placeIn, plainText } from '../lib/markdown';
import { useGet } from '../lib/query';
import { Link, useLocation } from '../lib/router';
import { useSession } from '../lib/session';
import type { DocText } from '../lib/types';
import { Load, PageHead } from '../ui/kit';
import { again, goTo, Markdown } from '../ui/markdown';
import { useDocNames } from './docs';

export default function DocPage({ params }: { params: Record<string, string> }) {
  const q = useGet<DocText>('/docs/' + encodeURIComponent(params.id!));
  return <Load page q={q}>{(d) => <View key={d.id} d={d} />}</Load>;
}
function View({ d }: { d: DocText }) {
  const t = useT(), { lang } = useLang(), { status } = useSession(), name = useDocNames()(d), at = useLocation().query.get('at');
  const blocks = useMemo(() => parse(d.text), [d.text]);
  const parts = blocks.flatMap((b) => (b.t === 'heading' && b.level > 1 ? [b] : []));
  // The place stands in the address, so that a link can be passed on.
  useEffect(() => { if (at) goTo(at); }, [at]);
  return (
    <div className="page narrow">
      <PageHead title={name.title} back={{ href: '/docs', label: t('Documentation', 'Dokumentasi') }} lead={name.audience}><p className="muted">{t('Version ', 'Versi ') + status.version}{lang === 'ms' && '. Dokumen ini dalam bahasa Inggeris.'}</p></PageHead>
      <details className="again" open={parts.length <= 20 || undefined}><summary>{t('Contents', 'Kandungan')}</summary>
        <nav aria-label={t('Contents', 'Kandungan')} lang="en"><ul className="doc-parts">{parts.map((p) => <li key={p.id} className={p.level > 2 ? 'deeper' : undefined}><Link href={placeIn(d.id, p.id)} onClick={() => again(placeIn(d.id, p.id))}>{plainText(p.of)}</Link></li>)}</ul></nav>
      </details>
      <article className="doc" lang="en"><Markdown blocks={blocks} doc={d.id} /></article>
    </div>
  );
}
