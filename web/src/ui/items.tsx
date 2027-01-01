import { useEffect, useState } from 'react';
import { ago, itemStatusName, kindName, length, stageName } from '../lib/format';
import { useT } from '../lib/i18n';
import { Link } from '../lib/router';
import type { ItemSummary } from '../lib/types';
import { Icon } from './icons';
import { ClassBadge, ItemState, Progress } from './kit';

/** The time, once a minute: "just now" must not stay on a page that is left open. */
function useMinute() {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => { const i = setInterval(() => setNow(Date.now()), 60_000); return () => clearInterval(i); }, []);
  return now;
}
export function ItemList({ items, where }: { items: readonly ItemSummary[]; where?: (i: ItemSummary) => string }) {
  const t = useT();
  const now = useMinute();
  return (
    <ul className="ledger items">{items.map((i) => (
      <li key={i.id}>
        <div className="ledger-main"><Link href={'/items/' + i.id}>{i.title}</Link>
          <p className="muted small-text">{[kindName(i.kind), i.duration_ms ? length(i.duration_ms) : '', where?.(i) ?? '', ago(i.created_at, Math.max(now, Date.parse(i.created_at))) + t(' by ', ' oleh ') + i.created_by.name].filter(Boolean).join(', ')}</p></div>
        {i.status === 'processing' || i.status === 'uploaded' ? <div className="item-progress"><Progress value={i.progress} label={i.status === 'uploaded' && i.stage !== 'checking' ? itemStatusName('uploaded') : stageName(i.stage)} /></div> : <ItemState status={i.status} />}
        <span className="badges">{i.open_warnings > 0 && <span className="tag warn"><Icon name="warning" size={14} />{i.open_warnings === 1 ? t('1 warning', '1 amaran') : t(i.open_warnings + ' warnings', i.open_warnings + ' amaran')}</span>}{i.legal_hold && <span className="tag warn"><Icon name="lock" size={14} />{t('Hold', 'Pegangan')}</span>}<ClassBadge c={i.classification} /></span>
      </li>
    ))}</ul>
  );
}
