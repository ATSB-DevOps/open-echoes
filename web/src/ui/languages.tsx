import { LANGUAGE_CODES, languageName } from '../lib/format';
import { useT } from '../lib/i18n';

/** The four main languages as tick boxes; the rest in a list, so the common case is one tap. */
export function LanguagePick({ value, onChange }: { value: string[]; onChange: (v: string[]) => void }) {
  const t = useT();
  const main = ['ms', 'en', 'zh', 'ta'];
  const flip = (l: string) => onChange(value.includes(l) ? value.filter((x) => x !== l) : [...value, l]);
  return (
    <fieldset className="choice"><legend>{t('Languages spoken', 'Bahasa yang dituturkan')}</legend>
      <p className="hint">{t('Tick all that you expect, also when they are mixed. Leave empty if you do not know.', 'Tandakan semua yang dijangka, termasuk jika bercampur. Biarkan kosong jika tidak pasti.')}</p>
      <div>{[...main, ...value.filter((l) => !main.includes(l))].map((l) => <label key={l}><input type="checkbox" checked={value.includes(l)} onChange={() => flip(l)} /><span>{languageName(l)}</span></label>)}
        <select className="more-langs" aria-label={t('Add another language', 'Tambah bahasa lain')} value="" onChange={(e) => { if (e.target.value) flip(e.target.value); }}><option value="">{t('Another language', 'Bahasa lain')}</option>{LANGUAGE_CODES.filter((l) => !main.includes(l) && !value.includes(l)).map((l) => <option key={l} value={l}>{languageName(l)}</option>)}</select></div>
    </fieldset>
  );
}
