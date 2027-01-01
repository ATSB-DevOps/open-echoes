import { useEffect, useRef, useState, type ReactNode } from 'react';
import { dayShort, num } from '../lib/format';
import { useT } from '../lib/i18n';
import { Table } from './kit';

/** The colour of a series belongs to what it shows, so callers name the slot; it never depends on rank. */
export type Slot = 1 | 2 | 3 | 4 | 5;
export interface Series { key: string; label: string; slot: Slot; values: number[] }

/** A round number at or above the highest value, so that the grid lines carry readable figures. */
export function niceTop(max: number, whole: boolean): number {
  if (max <= 0) return whole ? 4 : 1;
  const p = 10 ** Math.floor(Math.log10(max));
  const step = [1, 2, 2.5, 4, 5, 10].find((x) => x * p >= max)! * p;
  return whole ? Math.max(4, Math.ceil(step / 4) * 4) : step;
}
function useWidth() {
  const ref = useRef<HTMLDivElement>(null);
  const [w, setW] = useState(0);
  useEffect(() => { const o = new ResizeObserver(([e]) => setW(Math.floor(e!.contentRect.width))); o.observe(ref.current!); return () => o.disconnect(); }, []);
  return [ref, w] as const;
}
const path = (x: number, y: number, w: number, h: number, round: boolean) => {
  const r = round ? Math.min(4, h, w / 2) : 0;
  return 'M' + x + ' ' + (y + h) + 'v' + -(h - r) + 'q0 ' + -r + ' ' + r + ' ' + -r + 'h' + (w - 2 * r) + 'q' + r + ' 0 ' + r + ' ' + r + 'v' + (h - r) + 'z';
};
export function Figure({ title, note, table, children }: { title: string; note?: ReactNode; table?: ReactNode; children: ReactNode }) {
  const t = useT();
  return <figure className="chart"><figcaption><h3>{title}</h3>{note && <p className="muted">{note}</p>}</figcaption>{children}{table && <details className="again"><summary>{t('Show as a table', 'Papar sebagai jadual')}</summary>{table}</details>}</figure>;
}

/** One column per day, stacked when there are several series. */
export function DayColumns({ title, note, days, series, format = (n) => num(n), whole = false }: { title: string; note?: ReactNode; days: string[]; series: Series[]; format?: (n: number) => string; whole?: boolean }) {
  const t = useT();
  const [ref, width] = useWidth();
  const [at, setAt] = useState<number | null>(null);
  const totals = days.map((_, i) => series.reduce((n, s) => n + s.values[i]!, 0));
  const top = niceTop(Math.max(0, ...totals), whole);
  const H = 180, left = 44, right = 4, base = H + 8, plot = Math.max(0, width - left - right), band = plot / Math.max(1, days.length), bar = Math.min(24, Math.max(1, band - Math.max(2, band * 0.25)));
  const every = Math.max(1, Math.ceil(days.length / Math.max(1, Math.floor(plot / 64))));
  const y = (v: number) => base - (v / top) * H;
  const empty = totals.every((x) => x === 0);
  const many = series.length > 1;
  const table = <Table caption={title} rows={days.map((d, i) => ({ d, i })).filter((r) => totals[r.i]! > 0)} rowKey={(r) => r.d} columns={[{ head: t('Day', 'Hari'), main: true, cell: (r) => dayShort(r.d) }, ...series.map((s) => ({ head: s.label, num: true, cell: (r: { i: number }) => format(s.values[r.i]!) })), ...(many ? [{ head: t('Total', 'Jumlah'), num: true, cell: (r: { i: number }) => format(totals[r.i]!) }] : [])]} />;
  return (
    <Figure title={title} note={note} table={!empty && table}>
      {many && !empty && <ul className="chart-legend">{series.map((s) => <li key={s.key}><span className={'swatch s' + s.slot} />{s.label}</li>)}</ul>}
      <div className="plot" ref={ref} onPointerLeave={() => setAt(null)} onPointerMove={(e) => { const x = e.clientX - e.currentTarget.getBoundingClientRect().left - left; const i = Math.floor(x / band); setAt(i >= 0 && i < days.length ? i : null); }}>
        {empty ? <p className="muted chart-none">{t('Nothing in this period.', 'Tiada apa-apa dalam tempoh ini.')}</p> : width > 0 && (
          <svg width={width} height={base + 26} role="img" aria-label={title + '. ' + t('The table below has the numbers.', 'Jadual di bawah mengandungi angkanya.')}>
            {[0, 0.25, 0.5, 0.75, 1].map((f) => <g key={f}><line x1={left} x2={width - right} y1={y(top * f)} y2={y(top * f)} className={f ? 'grid' : 'axis'} />{(f === 0 || f === 0.5 || f === 1) && <text x={left - 8} y={y(top * f) + 4} textAnchor="end">{num(top * f, [0, 1, 2, 3].find((d) => Number((top * f).toFixed(d)) === Number((top * f).toFixed(6))) ?? 3)}</text>}</g>)}
            {at !== null && <rect x={left + at * band} y={base - H} width={band} height={H} className="band" />}
            {days.map((d, i) => {
              let from = 0;
              const x = left + i * band + (band - bar) / 2;
              const shown = series.filter((s) => s.values[i]! > 0);
              return <g key={d}>{shown.map((s, k) => {
                const v = s.values[i]!, y1 = y(from + v), h = y(from) - y1 - (k > 0 ? 2 : 0);
                from += v;
                return h > 0 ? <path key={s.key} d={path(x, y1, bar, h, k === shown.length - 1)} className={'fill s' + s.slot} /> : null;
              })}{i % every === 0 && <text x={left + i * band + band / 2} y={base + 18} textAnchor="middle">{dayShort(d)}</text>}</g>;
            })}
          </svg>
        )}
        {at !== null && !empty && <div className={'tip' + (left + at * band > width / 2 ? ' flip' : '')} style={{ left: left + at * band + band / 2 }}><strong>{dayShort(days[at]!)}</strong>{series.filter((s) => !many || s.values[at]! > 0).map((s) => <p key={s.key}>{many && <span className={'swatch s' + s.slot} />}{s.label} <b>{format(s.values[at]!)}</b></p>)}{many && <p>{t('Total', 'Jumlah')} <b>{format(totals[at]!)}</b></p>}</div>}
      </div>
    </Figure>
  );
}

/** Named amounts as horizontal bars with the figure beside each, so it reads as its own table. */
export function Bars({ title, note, rows, format = (n) => num(n), slot = 1 }: { title: string; note?: ReactNode; rows: { key: string; label: string; value: number; extra?: string }[]; format?: (n: number) => string; slot?: Slot }) {
  const t = useT();
  const max = Math.max(0, ...rows.map((r) => r.value));
  return (
    <Figure title={title} note={note}>
      {rows.length && max > 0 ? <dl className="bars">{rows.map((r) => <div key={r.key} title={r.label + ': ' + format(r.value) + (r.extra ? ', ' + r.extra : '')}><dt>{r.label}</dt><dd><span className="bar-track">{r.value > 0 && <span className={'bar-fill s' + slot} style={{ width: (r.value / max) * 100 + '%' }} />}</span><span className="tnum bar-value">{format(r.value)}{r.extra && <span className="muted"> {r.extra}</span>}</span></dd></div>)}</dl> : <p className="muted chart-none">{t('Nothing in this period.', 'Tiada apa-apa dalam tempoh ini.')}</p>}
    </Figure>
  );
}
/** How much of a limit is used. */
export function Meter({ value, of, label }: { value: number; of: number; label: string }) {
  const part = of > 0 ? value / of : 0;
  return <div className={'meter' + (part >= 1 ? ' over' : part >= 0.8 ? ' near' : '')} role="meter" aria-label={label} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.min(100, Math.round(part * 100))}><span style={{ width: Math.min(100, part * 100) + '%' }} /></div>;
}
/** Single figures, each with what it means. Set as a ruled list, because they are read one at a time. */
export function Readings({ rows }: { rows: { label: string; value: ReactNode; means?: string | undefined; bad?: boolean }[] }) {
  return <dl className="readings">{rows.map((r) => <div key={r.label} className={r.bad ? 'bad' : ''}><dt>{r.label}</dt><dd className="tnum">{r.value}</dd>{r.means && <dd className="means">{r.means}</dd>}</div>)}</dl>;
}
