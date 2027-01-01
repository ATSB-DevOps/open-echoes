import { useT } from '../lib/i18n';
import { useGet } from '../lib/query';
import { Link } from '../lib/router';
import type { DocSummary } from '../lib/types';
import { Load, PageHead } from '../ui/kit';

/** The titles come from the server in English, like the documents. */
export function useDocNames() {
  const t = useT();
  const all: Record<string, [string, string]> = {
    pilot: [t('Guide for the pilot', 'Panduan projek rintis'), t('For officers and those who look after them', 'Untuk pegawai dan mereka yang membantu pegawai')],
    operation: [t('Installation and operation', 'Pemasangan dan pengendalian'), t('For those who run the server', 'Untuk mereka yang menguruskan pelayan')],
    developers: [t('Guide for developers', 'Panduan pembangun'), t('For those who change Echoes', 'Untuk mereka yang mengubah Echoes')],
    contract: [t('Contract of the API', 'Kontrak API'), t('For those who connect other systems, and for developers', 'Untuk mereka yang menyambungkan sistem lain, dan pembangun')],
  };
  return (d: DocSummary) => { const [title, audience] = all[d.id] ?? [d.title, d.audience]; return { title, audience }; };
}
export default function Docs() {
  const t = useT(), q = useGet<{ items: DocSummary[] }>('/docs'), name = useDocNames();
  return (
    <div className="page narrow">
      <PageHead title={t('Documentation', 'Dokumentasi')} lead={t('It belongs to the version that is installed here, and works without the internet.', 'Ia sepadan dengan versi yang dipasang di sini, dan boleh dibaca tanpa internet. Dokumen ini dalam bahasa Inggeris.')} />
      <Load q={q}>{(d) => <ul className="ledger" data-testid="docs">{d.items.map((x) => <li key={x.id}><div className="ledger-main"><p><Link href={'/docs/' + x.id}>{name(x).title}</Link></p><p className="muted small-text">{name(x).audience}</p></div></li>)}</ul>}</Load>
    </div>
  );
}
