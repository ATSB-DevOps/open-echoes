import { memo, useEffect, useMemo, useRef, useState, type KeyboardEvent } from 'react';
import { useT } from '../../lib/i18n';
import { RATES, usePlayer, type Player } from '../../lib/player';
import { useShownTheme } from '../../lib/theme';
import { clock, columnsOf } from '../../lib/timing';
import type { Item, Segment, Waveform } from '../../lib/types';
import { Icon } from '../../ui/icons';
import { Button, Dialog } from '../../ui/kit';
import { speakerSlot } from './model';

function useWidth(ref: React.RefObject<HTMLElement | null>) {
  const [w, setW] = useState(0);
  useEffect(() => {
    const o = new ResizeObserver(([e]) => setW(Math.floor(e!.contentRect.width)));
    o.observe(ref.current!);
    return () => o.disconnect();
  }, [ref]);
  return w;
}
function prepare(c: HTMLCanvasElement, w: number, h: number) {
  const r = Math.min(3, window.devicePixelRatio || 1);
  if (c.width !== w * r || c.height !== h * r) { c.width = w * r; c.height = h * r; }
  const g = c.getContext('2d')!;
  g.setTransform(r, 0, 0, r, 0, 0);
  g.clearRect(0, 0, w, h);
  return g;
}
interface WaveProps { player: Player; wave: Waveform | undefined; duration: number; segments: readonly Segment[]; item: Item }

/** The minute around the playhead, coloured by who is speaking. Click or drag to move. */
const Close = memo(function Close({ player, wave, duration, segments, item }: WaveProps) {
  const box = useRef<HTMLDivElement>(null), canvas = useRef<HTMLCanvasElement>(null);
  const w = useWidth(box), theme = useShownTheme();
  const H = 64, span = w < 600 ? 24_000 : 60_000;
  useEffect(() => {
    const c = canvas.current;
    if (!c || !w || !wave) return;
    const css = getComputedStyle(document.documentElement);
    const color = [css.getPropertyValue('--wave'), ...[1, 2, 3, 4, 5].map((i) => css.getPropertyValue('--c' + i))];
    const ink = css.getPropertyValue('--ink');
    let last = -Infinity;
    const draw = () => {
      const now = player.get().time;
      if (Math.abs(now - last) < 8) return;
      last = now;
      const g = prepare(c, w, H);
      const bar = 3, step = 5, perPx = span / w, msStep = step * perPx;
      // Bars sit on fixed times, so the picture slides instead of shimmering.
      const from = Math.floor((now - span / 2) / msStep) * msStep;
      const n = Math.ceil(w / step) + 1;
      const cols = columnsOf(wave.peaks, wave.step_ms, from, from + n * msStep, n);
      let si = 0;
      for (let i = 0; i < n; i++) {
        const at = from + (i + 0.5) * msStep;
        if (at < 0 || at > duration) continue;
        while (si < segments.length && (segments[si]!.end_ms ?? 0) < at) si++;
        const seg = segments[si];
        const inside = seg && (seg.start_ms ?? Infinity) <= at;
        const h = Math.max(2, cols[i]! * (H - 6));
        g.fillStyle = inside ? color[speakerSlot(item, seg.speaker)]! : color[0]!;
        g.globalAlpha = at <= now ? 1 : 0.5;
        g.fillRect((from + i * msStep - now) / perPx + w / 2, (H - h) / 2, bar, h);
      }
      g.globalAlpha = 1;
      g.fillStyle = ink;
      g.fillRect(Math.round(w / 2) - 1, 0, 2, H);
    };
    draw();
    return player.subscribe(draw);
  }, [w, wave, duration, segments, item, player, span, theme]);
  const drag = useRef<{ x: number; time: number } | null>(null);
  return (
    <div className="wave-close" ref={box}
      onPointerDown={(e) => { drag.current = { x: e.clientX, time: player.get().time }; e.currentTarget.setPointerCapture(e.pointerId); }}
      onPointerMove={(e) => { const d = drag.current; if (d && Math.abs(e.clientX - d.x) > 3) player.seek(d.time - ((e.clientX - d.x) * span) / w); }}
      onPointerUp={(e) => { const d = drag.current; drag.current = null; if (d && Math.abs(e.clientX - d.x) <= 3) player.seek(d.time + ((e.clientX - e.currentTarget.getBoundingClientRect().left - w / 2) * span) / w); }}
      onPointerCancel={() => { drag.current = null; }}>
      <canvas ref={canvas} className="wave" aria-hidden="true" />
    </div>
  );
});

/** The whole recording: what has been played, and an orange tick for every word to check. */
const Whole = memo(function Whole({ player, wave, duration, segments }: WaveProps) {
  const t = useT();
  const box = useRef<HTMLDivElement>(null), canvas = useRef<HTMLCanvasElement>(null);
  const w = useWidth(box), theme = useShownTheme();
  const H = 30;
  const cols = useMemo(() => (w && wave ? columnsOf(wave.peaks, wave.step_ms, 0, duration, Math.floor(w / 2)) : []), [w, wave, duration]);
  const ticks = useMemo(() => [...new Set(segments.filter((s) => s.start_ms !== null && s.words.some((x) => x.d)).map((s) => Math.round((s.start_ms! / duration) * w)))], [segments, duration, w]);
  useEffect(() => {
    const c = canvas.current;
    if (!c || !w) return;
    const css = getComputedStyle(document.documentElement);
    const rest = css.getPropertyValue('--wave'), done = css.getPropertyValue('--wave-done'), flag = css.getPropertyValue('--query'), ink = css.getPropertyValue('--ink');
    let last = -1;
    const draw = () => {
      const x = Math.round((player.get().time / duration) * w);
      if (x === last) return;
      last = x;
      const g = prepare(c, w, H);
      if (cols.length) cols.forEach((v, i) => { const h = Math.max(1, v * 20); g.fillStyle = i * 2 < x ? done : rest; g.fillRect(i * 2, 11 - h / 2, 1.4, h); });
      else { g.fillStyle = rest; g.fillRect(0, 10, w, 2); g.fillStyle = done; g.fillRect(0, 10, x, 2); }
      g.fillStyle = flag;
      ticks.forEach((k) => g.fillRect(k, 25, 2, 5));
      g.fillStyle = ink;
      g.fillRect(Math.max(0, Math.min(w - 2, x - 1)), 0, 2, 23);
    };
    draw();
    return player.subscribe(draw);
  }, [w, cols, ticks, duration, player, theme]);
  const sec = usePlayer(player, (s) => Math.floor(s.time / 1000));
  const go = (x: number) => player.seek((x / w) * duration);
  const down = useRef(false);
  const key = (e: KeyboardEvent) => {
    const by = { ArrowLeft: -5000, ArrowRight: 5000, ArrowDown: -5000, ArrowUp: 5000, PageDown: -60_000, PageUp: 60_000 }[e.key];
    if (by) player.seek(player.get().time + by); else if (e.key === 'Home') player.seek(0); else if (e.key === 'End') player.seek(duration); else return;
    e.preventDefault(); e.stopPropagation();
  };
  return (
    <div className="wave-whole" ref={box} role="slider" tabIndex={0} aria-label={t('Position in the recording', 'Kedudukan dalam rakaman')} aria-valuemin={0} aria-valuemax={Math.round(duration / 1000)} aria-valuenow={sec}
      aria-valuetext={clock(sec * 1000) + t(' of ', ' daripada ') + clock(duration)} onKeyDown={key}
      onPointerDown={(e) => { down.current = true; e.currentTarget.setPointerCapture(e.pointerId); go(e.clientX - e.currentTarget.getBoundingClientRect().left); }}
      onPointerMove={(e) => { if (down.current) go(e.clientX - e.currentTarget.getBoundingClientRect().left); }} onPointerUp={() => { down.current = false; }} onPointerCancel={() => { down.current = false; }}>
      <canvas ref={canvas} className="wave" aria-hidden="true" />
    </div>
  );
});

function Time({ player, duration }: { player: Player; duration: number }) {
  const hours = duration >= 3_600_000;
  const now = usePlayer(player, (s) => clock(s.time, hours));
  return <p className="player-time tnum"><strong data-testid="time">{now}</strong> <span className="of">/ {clock(duration, hours)}</span></p>;
}

export function PlayerBar({ item, src, player, wave, segments, flagged, onNextFlag, shortcuts, setShortcuts }: {
  item: Item; src: string; player: Player; wave: Waveform | undefined; segments: readonly Segment[]; flagged: number; onNextFlag: () => void; shortcuts: boolean; setShortcuts: (on: boolean) => void;
}) {
  const t = useT();
  const [help, setHelp] = useState(false);
  const playing = usePlayer(player, (s) => s.playing), rate = usePlayer(player, (s) => s.rate), failed = usePlayer(player, (s) => s.failed);
  const real = usePlayer(player, (s) => s.duration);
  const duration = real || item.duration_ms || 1;
  const props = { player, wave, duration, segments, item };
  return (
    <section className={'player' + (item.kind === 'video' ? ' has-video' : '')} aria-label={t('Player', 'Pemain')}>
      {item.kind === 'video' ? <video ref={player.attach} src={src} preload="metadata" playsInline className="player-video" onClick={player.toggle} /> : <audio ref={player.attach} src={src} preload="metadata" />}
      <div className="player-main">
        {failed && <p className="player-failed" role="alert">{t('The recording cannot be played: the copy for playing is missing, or this browser cannot open it. You can still download the original under Evidence.', 'Rakaman tidak dapat dimainkan: salinan untuk dimainkan tiada, atau pelayar ini tidak dapat membukanya. Anda masih boleh memuat turun fail asal di bawah Bukti.')}</p>}
        <Close {...props} />
        <Whole {...props} />
        <div className="player-row">
          <Button kind="quiet" icon="back3" aria-label={t('Back 3 seconds', 'Undur 3 saat')} title={t('Back 3 seconds (J)', 'Undur 3 saat (J)')} onClick={() => player.back()} />
          <button type="button" className="play" onClick={player.toggle} aria-label={playing ? t('Pause', 'Jeda') : t('Play', 'Main')} title={t('Play or pause (Space)', 'Main atau jeda (Space)')}><Icon name={playing ? 'pause' : 'play'} size={24} /></button>
          <Time player={player} duration={duration} />
          <label className="speed"><span className="sr">{t('Speed', 'Kelajuan')}</span>
            <select value={rate} onChange={(e) => player.setRate(Number(e.target.value))}>{RATES.map((r) => <option key={r} value={r}>{r}x</option>)}</select>
          </label>
          <span className="spacer" />
          {flagged > 0 && <Button small icon="next" className="flag-btn" onClick={onNextFlag} title={t('Next word to check (N)', 'Perkataan seterusnya untuk disemak (N)')}><span className="wide">{t('Next word to check', 'Perkataan seterusnya')} </span><span className="tnum">({flagged})</span></Button>}
          <Button kind="quiet" icon="keyboard" className="keys-btn" aria-label={t('Keyboard shortcuts', 'Pintasan papan kekunci')} onClick={() => setHelp(true)} />
        </div>
      </div>
      {help && <Keys on={shortcuts} set={setShortcuts} onClose={() => setHelp(false)} />}
    </section>
  );
}

function Keys({ on, set, onClose }: { on: boolean; set: (v: boolean) => void; onClose: () => void }) {
  const t = useT();
  const rows: [string, string, string][] = [
    ['Space', 'Alt + K', t('Play or pause', 'Main atau jeda')], ['J', 'Alt + J', t('Back 3 seconds', 'Undur 3 saat')], ['[  ]', 'Alt + [  ]', t('Slower, faster', 'Perlahan, laju')],
    ['N', 'Alt + N', t('Next word to check', 'Perkataan seterusnya untuk disemak')], ['Y', 'Alt + Y', t('Keep the text of the word being checked', 'Kekalkan teks bagi perkataan yang disemak')], ['U', 'Alt + U', t('Use the other reading instead', 'Guna bacaan lain')], ['R', 'Alt + R', t('Hear that word again', 'Dengar semula perkataan itu')],
    ['E', '', t('Edit the passage being played', 'Sunting petikan yang dimainkan')],
    ['', 'Ctrl + Enter', t('Save your edit', 'Simpan suntingan')], ['', 'Esc', t('Stop editing', 'Berhenti menyunting')],
  ];
  return (
    <Dialog title={t('Keyboard shortcuts', 'Pintasan papan kekunci')} onClose={onClose}>
      <table className="keys"><thead><tr><th>{t('Action', 'Tindakan')}</th><th>{t('Reading', 'Membaca')}</th><th>{t('Typing', 'Menaip')}</th></tr></thead>
        <tbody>{rows.map(([a, b, what]) => <tr key={what}><td>{what}</td><td>{a && <kbd>{a}</kbd>}</td><td>{b && <kbd>{b}</kbd>}</td></tr>)}</tbody></table>
      <div className="check" data-now=""><input id="keys-on" type="checkbox" checked={on} onChange={(e) => set(e.target.checked)} /><label htmlFor="keys-on">{t('Use single-key shortcuts', 'Guna pintasan satu kekunci')}</label>
        <p className="hint">{t('Turn this off if you use voice control or a screen reader. Alt shortcuts always work.', 'Matikan jika anda menggunakan kawalan suara atau pembaca skrin. Pintasan Alt sentiasa berfungsi.')}</p></div>
    </Dialog>
  );
}
