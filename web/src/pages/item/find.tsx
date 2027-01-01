import { createContext, useContext, useMemo, useRef, useState } from 'react';
import { useT } from '../../lib/i18n';
import { useFind } from '../../lib/useFind';
import type { Rendition, Segment } from '../../lib/types';
import { Button, TextField } from '../../ui/kit';
import { Signs } from '../../ui/signs';

export const Highlights = createContext<readonly string[]>([]);

export function Highlight({ text }: { text: string }) {
  const terms = useContext(Highlights);
  if (!terms.length) return <Signs text={text} />;
  return text.split(/([\p{L}\p{N}\p{M}]+)/u).map((part, i) => {
    const s = part.normalize('NFKC').toLowerCase();
    return part && terms.some((term) => s.includes(term)) ? <mark key={i}><Signs text={part} /></mark> : <Signs key={i} text={part} />;
  });
}

export function useTranscriptFind(segments: readonly Segment[], translation: Rendition['segments'], jump: (index: number) => void) {
  const t = useT();
  const [open, setOpen] = useState(false), [query, setQuery] = useState(''), [current, setCurrent] = useState(-1);
  const bar = useRef<HTMLDivElement>(null);
  const rows = useMemo(() => {
    if (!open) return [];
    const other = new Map(translation?.map((line) => [line.segment_id, line.text]));
    return segments.map((s) => s.text + ' ' + (other.get(s.id) ?? ''));
  }, [segments, translation, open]);
  const hits = useFind(rows, open, query);
  const marks = useMemo(() => new Map(hits.map((h) => [h.index, h.terms])), [hits]);
  const at = current < hits.length ? current : -1;
  const move = (step: number) => {
    if (!hits.length) return;
    const next = ((at < 0 && step < 0 ? 0 : at) + step + hits.length) % hits.length;
    setCurrent(next);
    jump(hits[next]!.index);
  };
  const close = () => {
    setQuery(''); setCurrent(-1); setOpen(false);
    requestAnimationFrame(() => bar.current?.querySelector('button')?.focus({ preventScroll: true }));
  };
  const label = t('Find in transcript', 'Cari dalam transkrip');
  const controls = <div ref={bar} className={open ? 'find-bar' : 'find-closed'} onKeyDown={(e) => {
    if (open && e.key === 'Escape') { e.preventDefault(); close(); }
  }}>
    {open ? <>
      <TextField type="search" autoFocus autoComplete="off" spellCheck={false} label={label} value={query} onChange={(e) => { setQuery(e.target.value); setCurrent(-1); }} onKeyDown={(e) => { if (e.key === 'Enter' && !e.nativeEvent.isComposing) { e.preventDefault(); move(e.shiftKey ? -1 : 1); } }} />
      <span role="status" className="tnum">{at < 0 ? t(hits.length + ' matches', hits.length + ' padanan') : t((at + 1) + ' of ' + hits.length, (at + 1) + ' daripada ' + hits.length)}{at >= 0 && <span className="sr"> {rows[hits[at]!.index]}</span>}</span>
      <Button small disabled={!hits.length} onClick={() => move(-1)}>{t('Previous', 'Sebelumnya')}</Button>
      <Button small disabled={!hits.length} onClick={() => move(1)}>{t('Next', 'Seterusnya')}</Button>
      <Button small onClick={close}>{t('Close', 'Tutup')}</Button>
    </> : <Button small icon="search" onClick={() => setOpen(true)}>{label}</Button>}
  </div>;
  return { controls, marks, selected: hits[at]?.index };
}
