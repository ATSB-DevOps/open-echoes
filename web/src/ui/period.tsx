import { useState } from 'react';
import { daysAgo, periodDays } from '../lib/format';
import { useT } from '../lib/i18n';
import { useParam } from '../lib/router';
import { SelectField, TextField } from './kit';

/** The last week, month or quarter, or exact dates. Kept in the address, so a link shows the same period. */
export function usePeriod(first = '30') {
  const t = useT();
  const [p, setP] = useParam('period', first);
  const [from, setFrom] = useParam('from'), [to, setTo] = useParam('to');
  const [today] = useState(() => daysAgo(0));
  const own = p === 'own';
  const range = own ? { from: from || daysAgo(30), to: to || today } : { from: daysAgo(Number(p) - 1), to: today };
  const fields = (
    <>
      <SelectField label={t('Period', 'Tempoh')} value={p} onChange={(e) => setP(e.target.value)}><option value="7">{t('Last 7 days', '7 hari lepas')}</option><option value="30">{t('Last 30 days', '30 hari lepas')}</option><option value="90">{t('Last 90 days', '90 hari lepas')}</option><option value="own">{t('Choose dates', 'Pilih tarikh')}</option></SelectField>
      {own && <><TextField label={t('From', 'Dari')} type="date" max={range.to} value={range.from} onChange={(e) => { if (e.target.value) setFrom(e.target.value); }} /><TextField label={t('To', 'Hingga')} type="date" min={range.from} max={today} value={range.to} onChange={(e) => { if (e.target.value) setTo(e.target.value); }} /></>}
    </>
  );
  return { ...range, fields };
}
/** Every day of the period, so that a quiet day shows as a gap and not as a shorter chart. */
export function daysBetween(from: string, to: string): string[] {
  const out: string[] = [], [first, last] = periodDays(from, to);
  const end = Date.parse(last + 'T00:00:00Z');
  for (let d = Date.parse(first + 'T00:00:00Z'); d <= end && out.length < 400; d += 86_400_000) out.push(new Date(d).toISOString().slice(0, 10));
  return out;
}
