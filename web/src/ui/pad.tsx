import { useEffect, useRef, useState, type PointerEvent } from 'react';
import { useT } from '../lib/i18n';
import { canBeSeen, LONGEST_SIDE, MOST_BYTES } from '../lib/visible';
import { Icon } from './icons';
import { Button, Notice } from './kit';

/** Pictures arrive as base64. The security policy allows blob: addresses only, so they are turned into one. */
export function Picture({ png, alt, className }: { png: string; alt: string; className?: string }) {
  const t = useT();
  const [url, setUrl] = useState<string | null>(null);
  /** The picture that could not be shown: an old one may be damaged. That must not take the page with it. */
  const [broken, setBroken] = useState<string | null>(null);
  useEffect(() => {
    let bytes;
    try { bytes = Uint8Array.from(atob(png), (c) => c.charCodeAt(0)); } catch { setBroken(png); return; }
    const u = URL.createObjectURL(new Blob([bytes], { type: 'image/png' }));
    setUrl(u);
    return () => URL.revokeObjectURL(u);
  }, [png]);
  if (broken === png) return <p className="muted" role="img" aria-label={alt + ': ' + t('the picture cannot be shown', 'gambar tidak dapat dipaparkan')}>{t('The picture cannot be shown.', 'Gambar tidak dapat dipaparkan.')}</p>;
  return url ? <img src={url} alt={alt} className={className} onError={() => setBroken(png)} /> : null;
}
const visible = (c: HTMLCanvasElement) => canBeSeen(c.getContext('2d')!.getImageData(0, 0, c.width, c.height).data, c.width);
const toBase64 = (c: HTMLCanvasElement) => new Promise<string>((resolve, reject) => c.toBlob((b) => {
  if (!b) { reject(new Error('The picture could not be made')); return; }
  const r = new FileReader();
  r.onload = () => resolve((r.result as string).split(',')[1]!);
  r.onerror = () => reject(new Error('The picture could not be read'));
  r.readAsDataURL(b);
}, 'image/png'));

interface Dot { x: number; y: number; p: number }
/** Signs with a finger, a stylus or a mouse. Strokes are kept as lines, so turning the phone redraws them. */
export function SignaturePad({ label, onChange }: { label: string; onChange: (png: string | null) => void }) {
  const t = useT();
  const ref = useRef<HTMLCanvasElement>(null);
  const strokes = useRef<Dot[][]>([]);
  const live = useRef<number | null>(null);
  const [count, setCount] = useState(0);
  const [faint, setFaint] = useState(false);
  const draw = () => {
    const c = ref.current;
    if (!c) return;
    const box = c.getBoundingClientRect();
    if (!box.width) return;
    const r = Math.min(Math.max(2, window.devicePixelRatio || 1), LONGEST_SIDE / Math.max(box.width, box.height));
    c.width = Math.floor(box.width * r); c.height = Math.floor(box.height * r);
    const g = c.getContext('2d')!;
    g.fillStyle = '#ffffff'; g.fillRect(0, 0, c.width, c.height);
    g.scale(r, r);
    g.strokeStyle = g.fillStyle = '#10204d'; g.lineCap = g.lineJoin = 'round';
    for (const s of strokes.current) {
      if (s.length === 1) { g.beginPath(); g.arc(s[0]!.x, s[0]!.y, 1.6, 0, 7); g.fill(); continue; }
      for (let i = 1; i < s.length; i++) {
        const a = s[i - 1]!, b = s[i]!, before = s[i - 2] ?? a;
        g.lineWidth = 1.4 + b.p * 2.4;
        g.beginPath(); g.moveTo((before.x + a.x) / 2, (before.y + a.y) / 2); g.quadraticCurveTo(a.x, a.y, (a.x + b.x) / 2, (a.y + b.y) / 2); g.stroke();
      }
    }
  };
  useEffect(() => { const o = new ResizeObserver(draw); o.observe(ref.current!); return () => o.disconnect(); }, []);
  const at = (e: { clientX: number; clientY: number; pressure: number; pointerType: string }): Dot => { const b = ref.current!.getBoundingClientRect(); return { x: e.clientX - b.left, y: e.clientY - b.top, p: e.pointerType === 'pen' ? e.pressure : 0.5 }; };
  const settle = async () => {
    live.current = null;
    setCount(strokes.current.length);
    // One tap is not a signature.
    const far = strokes.current.reduce((n, s) => n + s.reduce((m, d, i) => m + (i ? Math.hypot(d.x - s[i - 1]!.x, d.y - s[i - 1]!.y) : 0), 0), 0);
    const enough = far > 40 && visible(ref.current!);
    setFaint(!enough);
    onChange(enough ? await toBase64(ref.current!) : null);
  };
  const move = (e: PointerEvent<HTMLCanvasElement>) => {
    if (live.current !== e.pointerId) return;
    const all = e.nativeEvent.getCoalescedEvents?.() ?? [];
    for (const x of all.length ? all : [e.nativeEvent]) strokes.current[strokes.current.length - 1]!.push(at(x));
    draw();
  };
  return (
    <><div className="pad">
      <canvas ref={ref} role="img" aria-label={label + (count ? t(' (signed)', ' (telah ditandatangani)') : t(' (empty)', ' (kosong)'))}
        onPointerDown={(e) => { if (live.current !== null) return; e.preventDefault(); live.current = e.pointerId; e.currentTarget.setPointerCapture(e.pointerId); strokes.current.push([at(e)]); draw(); }}
        onPointerMove={move} onPointerUp={(e) => { if (live.current === e.pointerId) void settle(); }} onPointerCancel={(e) => { if (live.current === e.pointerId) void settle(); }} />
      <span className="pad-line" aria-hidden="true">{count === 0 && t('Sign here', 'Tandatangan di sini')}</span>
      <Button small icon="undo" disabled={!count} onClick={() => { strokes.current = []; draw(); setCount(0); setFaint(false); onChange(null); }}>{t('Clear', 'Padam')}</Button>
    </div>
    {faint && <Notice tone="warn" live>{t('This is too little to be seen as a signature. Go on writing, or clear it and sign again.', 'Ini terlalu sedikit untuk dilihat sebagai tandatangan. Teruskan menulis, atau padam dan tandatangan semula.')}</Notice>}</>
  );
}

/** A photo or scan of an inked thumbprint, made smaller and stored as PNG. */
export function ThumbprintInput({ onChange }: { onChange: (png: string | null) => void }) {
  const t = useT();
  const [png, setPng] = useState<string | null>(null);
  const [bad, setBad] = useState<'unreadable' | 'empty' | null>(null);
  const take = async (f: File | undefined) => {
    if (!f) return;
    setBad(null);
    try {
      const img = await createImageBitmap(f);
      const c = document.createElement('canvas');
      // A photograph may need more than the server takes. It is made smaller until it fits.
      for (let longest = 900; ; longest = Math.round(longest * 0.75)) {
        const k = Math.min(1, longest / Math.max(img.width, img.height));
        c.width = Math.max(1, Math.round(img.width * k)); c.height = Math.max(1, Math.round(img.height * k));
        const g = c.getContext('2d')!;
        g.fillStyle = '#ffffff'; g.fillRect(0, 0, c.width, c.height); g.drawImage(img, 0, 0, c.width, c.height);
        if (!visible(c)) { setBad('empty'); setPng(null); onChange(null); return; }
        const out = await toBase64(c);
        if (out.length * 0.75 > MOST_BYTES) continue;
        setPng(out); onChange(out);
        return;
      }
    } catch { setBad('unreadable'); setPng(null); onChange(null); }
  };
  return (
    <div className="stack">
      <p>{t('Press the thumb on an ink pad, then on white paper. Photograph the print from above in good light.', 'Tekan ibu jari pada pad dakwat, kemudian pada kertas putih. Ambil gambar cap dari atas dalam cahaya yang baik.')}</p>
      {png && <Picture png={png} alt={t('The thumbprint', 'Cap ibu jari')} className="thumb" />}
      {bad === 'empty' && <Notice tone="danger" live>{t('No print can be seen in that picture. Take it again from closer, in good light.', 'Tiada cap kelihatan dalam gambar itu. Ambil semula dari lebih dekat, dalam cahaya yang baik.')}</Notice>}
      {bad === 'unreadable' && <Notice tone="danger" live>{t('That file is not a picture this browser can read. Use a JPG or PNG.', 'Fail itu bukan gambar yang boleh dibaca pelayar ini. Guna JPG atau PNG.')}</Notice>}
      <label className="btn file-btn"><Icon name="finger" /><span>{png ? t('Take it again', 'Ambil semula') : t('Take or choose a picture', 'Ambil atau pilih gambar')}</span><input type="file" className="sr" accept="image/png,image/jpeg,image/webp" capture="environment" onChange={(e) => void take(e.target.files?.[0])} /></label>
    </div>
  );
}
