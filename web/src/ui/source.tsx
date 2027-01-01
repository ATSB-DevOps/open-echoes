import { useT } from '../lib/i18n';
import { sourceRange } from '../lib/editing';
import { clock } from '../lib/timing';
import type { Segment } from '../lib/types';
import { placeName } from '../pages/item/model';
import { Icon } from './icons';

/** The link from a sentence back to what was said. */
export function Source({ ids, byId, open, earlier }: { /** The places are in an earlier transcript, which is not shown. */ earlier?: boolean; ids: readonly string[]; byId: ReadonlyMap<string, Segment>; open: (ids: readonly string[]) => void }) {
  const t = useT();
  const known = ids.filter((i) => byId.has(i));
  if (earlier) return null;
  if (!known.length) return <span className="muted small-text">{t('No source', 'Tiada sumber')}</span>;
  const r = sourceRange(known, byId);
  const label = r ? clock(r.start, r.end >= 3_600_000) : placeName(byId.get(known[0]!)!.locator);
  return <button type="button" className="source tnum" onClick={() => open(known)} aria-label={r ? t('Hear the source at ', 'Dengar sumber pada ') + label : t('Go to the source: ', 'Pergi ke sumber: ') + label}><Icon name={r ? 'play' : 'right'} size={13} />{label}</button>;
}
