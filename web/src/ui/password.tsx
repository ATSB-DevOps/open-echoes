import { useState } from 'react';
import { useT } from '../lib/i18n';
import { TextField } from './kit';

export function PasswordPair({ value, onChange }: { value: string; onChange: (v: string) => void }) {
  const t = useT();
  const [again, setAgain] = useState('');
  const differ = t('The two passwords are different.', 'Kedua-dua kata laluan tidak sama.');
  return (
    <>
      <TextField label={t('New password', 'Kata laluan baharu')} hint={t('At least 12 characters. A few unrelated words work well.', 'Sekurang-kurangnya 12 aksara. Beberapa perkataan yang tidak berkaitan sudah memadai.')} type="password" autoComplete="new-password" minLength={12} required value={value} onChange={(e) => onChange(e.target.value)} />
      <TextField label={t('Same password again', 'Kata laluan yang sama sekali lagi')} type="password" autoComplete="new-password" required value={again}
        onChange={(e) => { setAgain(e.target.value); e.target.setCustomValidity(e.target.value === value ? '' : differ); }} error={again && !value.startsWith(again) ? differ : null} />
    </>
  );
}
