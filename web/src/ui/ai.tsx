import type { ReactNode } from 'react';
import { aiVerdict, type AiVerdict } from '../lib/access';
import { classificationName } from '../lib/format';
import { useT } from '../lib/i18n';
import { useGet } from '../lib/query';
import { useSession } from '../lib/session';
import type { Classification, Department, Page } from '../lib/types';
import { Notice } from './kit';

export const useDepartments = () => useGet<Page<Department>>('/departments');
export function useVerdict(departmentId: string | null, c: Classification): AiVerdict {
  const { status } = useSession();
  const q = useDepartments();
  return aiVerdict(status.ai, q.data?.items.find((d) => d.id === departmentId)?.settings ?? null, c);
}
export const blocked = (v: AiVerdict) => v !== 'sent' && v !== 'stub';

/** Says before an AI step whether the content will leave this server, or why it cannot be processed. */
export function AiNotice({ verdict, c, what }: { verdict: AiVerdict; c: Classification; what: ReactNode }) {
  const t = useT();
  const name = classificationName(c).toLocaleLowerCase();
  switch (verdict) {
    case 'sent': return <Notice tone="warn">{what} {t('will be sent to Google to be processed. Google is told not to keep it.', 'akan dihantar kepada Google untuk diproses. Google diarahkan supaya tidak menyimpannya.')}</Notice>;
    case 'stub': return <Notice>{what} {t('will go to a test server, not to Google. The results are not real.', 'akan pergi ke pelayan ujian, bukan Google. Hasilnya bukan sebenar.')}</Notice>;
    case 'too_sensitive': return <Notice tone="warn">{t('This department does not send ' + name + ' material to AI. It can be stored, but it will not be transcribed or translated.', 'Jabatan ini tidak menghantar bahan ' + name + ' kepada AI. Ia boleh disimpan, tetapi tidak akan ditranskripsi atau diterjemah.')}</Notice>;
    case 'free_tier': return <Notice tone="warn">{t('This system uses a free Google key, and Google may learn from what is sent with it. Only public material is processed.', 'Sistem ini menggunakan kunci Google percuma, dan Google mungkin belajar daripada apa yang dihantar. Hanya bahan Umum diproses.')}</Notice>;
    case 'department_off': return <Notice tone="warn">{t('AI is off for this department. Material can be stored but not processed.', 'AI dimatikan bagi jabatan ini. Bahan boleh disimpan tetapi tidak diproses.')}</Notice>;
    default: return <Notice tone="warn">{t('AI is not switched on in this system. Material can be stored but not processed.', 'AI tidak dihidupkan dalam sistem ini. Bahan boleh disimpan tetapi tidak diproses.')}</Notice>;
  }
}
