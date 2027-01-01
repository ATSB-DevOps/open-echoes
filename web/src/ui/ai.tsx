import type { ReactNode } from 'react';
import { aiVerdict, type AiVerdict } from '../lib/access';
import { classificationName } from '../lib/format';
import { useT } from '../lib/i18n';
import { useGet } from '../lib/query';
import { useSession } from '../lib/session';
import type { Classification, Department, Page, TextPurpose } from '../lib/types';
import { Notice } from './kit';

export const useDepartments = () => useGet<Page<Department>>('/departments');
export function useVerdict(departmentId: string | null, c: Classification, purpose?: TextPurpose): AiVerdict {
  const { status, me } = useSession();
  const q = useDepartments();
  return aiVerdict(status.ai, q.data?.items.find((d) => d.id === departmentId)?.settings ?? null, c, purpose ? me.text_ai?.find((e) => e.purposes.includes(purpose)) : undefined);
}
export const blocked = (v: AiVerdict) => typeof v === 'string' && v !== 'sent' && v !== 'stub';

/** Says before an AI step whether the content will leave this server, or why it cannot be processed. */
export function AiNotice({ verdict, c, what }: { verdict: AiVerdict; c: Classification; what: ReactNode }) {
  const t = useT();
  const name = classificationName(c).toLocaleLowerCase();
  if (typeof verdict === 'object') return <Notice tone={verdict.local ? undefined : 'warn'}>{what} {verdict.local ? t('will go to our own network', 'akan dihantar ke rangkaian sendiri') : t('will be sent outside the organisation', 'akan dihantar ke luar organisasi')} ({verdict.name}).</Notice>;
  switch (verdict) {
    case 'no_key': return <Notice tone="warn">{t('This job needs a Google key. Speech, second readings, scans and pictures always need Google.', 'Kerja ini memerlukan kunci Google. Pertuturan, bacaan kedua, imbasan dan gambar sentiasa memerlukan Google.')}</Notice>;
    case 'sent': return <Notice tone="warn">{what} {t('will be sent to Google to be processed. Google is told not to keep it.', 'akan dihantar kepada Google untuk diproses. Google diarahkan supaya tidak menyimpannya.')}</Notice>;
    case 'stub': return <Notice>{what} {t('will go to a test server, not to Google. The results are not real.', 'akan pergi ke pelayan ujian, bukan Google. Hasilnya bukan sebenar.')}</Notice>;
    case 'too_sensitive': return <Notice tone="warn">{t('This destination cannot receive ' + name + ' material.', 'Destinasi ini tidak boleh menerima bahan ' + name + '.')}</Notice>;
    case 'free_tier': return <Notice tone="warn">{t('This system uses a free Google key, and Google may learn from what is sent with it. Only public material is processed.', 'Sistem ini menggunakan kunci Google percuma, dan Google mungkin belajar daripada apa yang dihantar. Hanya bahan Umum diproses.')}</Notice>;
    case 'department_off': return <Notice tone="warn">{t('AI is off for this department. Material can be stored but not processed.', 'AI dimatikan bagi jabatan ini. Bahan boleh disimpan tetapi tidak diproses.')}</Notice>;
    default: return <Notice tone="warn">{t('AI is not switched on in this system. Material can be stored but not processed.', 'AI tidak dihidupkan dalam sistem ini. Bahan boleh disimpan tetapi tidak diproses.')}</Notice>;
  }
}
