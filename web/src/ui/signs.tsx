import { useT } from '../lib/i18n';

const SIGNS = /([☐☑☒✓✗])/;
/**
 * Boxes that somebody ticked or left empty on a form, as the worker writes them into the text. Not every device has these letters, and those that
 * read aloud call them by odd names, so each is drawn here and has a word. The letter itself stays in the text, for searching and copying.
 */
export function Signs({ text }: { text: string }) {
  const t = useT();
  if (!SIGNS.test(text)) return text;
  const name: Record<string, string> = { '☐': t('not ticked', 'tidak ditanda'), '☑': t('ticked', 'ditanda'), '☒': t('crossed', 'dipangkah'), '✓': t('tick', 'tanda rait'), '✗': t('cross', 'tanda pangkah') };
  return text.split(SIGNS).map((x, i) => {
    const n = name[x];
    if (!n) return x;
    return (
      <span key={i} className="sign-mark" role="img" aria-label={n} title={n}><svg viewBox="0 0 20 20" aria-hidden="true">{'☐☑☒'.includes(x) && <rect x="2.500" y="2.500" width="15" height="15" rx="2" />}{'☒✗'.includes(x) ? <path d="M6 6l8 8M14 6l-8 8" /> : x !== '☐' && <path d="M5.600 10.400 8.800 13.500 14.400 6.700" />}</svg><span className="sr">{x}</span></span>
    );
  });
}
