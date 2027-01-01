/** Why a translation, summary or list of facts is out of date. That a line is missing is no change, so it is not called one. */
export function whyOld(t: (en: string, ms: string) => string, differs: readonly string[] = []): string {
  const gap = differs.includes('missing'), moved = differs.some((x) => x !== 'missing'), who = moved && differs.every((x) => x === 'speakers' || x === 'missing');
  return [
    who ? t('Who is speaking was changed after this was made.', 'Siapa yang bercakap telah diubah selepas ini dibuat.') : moved || !gap ? t('The original has changed since this was made: its words, who is speaking, a settled word, or how it is divided.', 'Teks asal telah berubah sejak ini dibuat: perkataannya, siapa yang bercakap, perkataan yang telah diputuskan, atau pembahagiannya.') : '',
    gap ? t('A part of the original text has no line here.', 'Sebahagian teks asal tiada baris di sini.') : '',
  ].filter(Boolean).join(' ');
}
