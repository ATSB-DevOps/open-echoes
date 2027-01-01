import { useKinds } from "../ui/masks";
import type { ReactNode } from 'react';
import { atLeast, platformRole } from '../lib/access';
import { qs } from '../lib/api';
import { exact, num, purposeName, span, usd } from '../lib/format';
import { useT } from '../lib/i18n';
import { usePaged } from '../lib/query';
import { Link, useParam } from '../lib/router';
import { useSession } from '../lib/session';
import type { ModelCall } from '../lib/types';
import { useDepartments } from '../ui/ai';
import { Empty, ErrorNote, Facts, Hash, LinkButton, Loading, More, PageHead, SelectField } from '../ui/kit';

const PURPOSES = ['transcribe', 'translate', 'summary', 'extract', 'statement_draft', 'ocr', 'describe_picture', 'test'];
export default function AiUse() {
  const t = useT();
  const kinds = useKinds();
  const { me } = useSession();
  const depts = useDepartments();
  const [dept, setDept] = useParam('department'), [purpose, setPurpose] = useParam('purpose');
  const plat = !!platformRole(me);
  const mine = (depts.data?.items ?? []).filter((d) => plat || atLeast(d.my_role, 'admin'));
  const at = dept || (plat ? '' : mine[0]?.id ?? '');
  const q = usePaged<ModelCall>(depts.data && (plat || at) ? '/model-calls' + qs({ department_id: at, purpose }) : null);
  if (!depts.data) return <Loading />;
  if (!plat && !mine.some((d) => d.id === at)) return <div className="page"><PageHead title={t('AI use', 'Penggunaan AI')} /><Empty title={t('Only department admins see every AI call', 'Hanya pentadbir jabatan melihat setiap panggilan AI')} action={<LinkButton href="/governance">{t('Governance', 'Tadbir urus')}</LinkButton>}>{t('Governance shows which models are used, for what, and how often.', 'Tadbir urus menunjukkan model yang digunakan, untuk apa, dan berapa kerap.')}</Empty></div>;
  return (
    <div className="page">
      <PageHead title={t('AI use', 'Penggunaan AI')} lead={t('Every time content was sent to an AI model, or was stopped from being sent.', 'Setiap kali kandungan dihantar kepada model AI, atau dihalang daripada dihantar.')} />
      <div className="filters">
        {(plat || mine.length > 1) && <SelectField label={t('Department', 'Jabatan')} value={at} onChange={(e) => setDept(e.target.value)}>{plat && <option value="">{t('All departments', 'Semua jabatan')}</option>}{mine.map((d) => <option key={d.id} value={d.id}>{d.name}</option>)}</SelectField>}
        <SelectField label={t('Used for', 'Digunakan untuk')} value={purpose} onChange={(e) => setPurpose(e.target.value)}><option value="">{t('Everything', 'Semua')}</option>{PURPOSES.map((p) => <option key={p} value={p}>{purposeName(p)}</option>)}</SelectField>
      </div>
      {q.error && <ErrorNote error={q.error} retry={q.reload} />}
      {!q.items ? !q.error && <Loading /> : q.items.length ? (
        <><ul className="log">{q.items.map((c) => (
          <li key={c.id}><details><summary><span className="tnum log-time">{exact(c.at)}</span><span className="log-main"><strong>{purposeName(c.purpose)}</strong> {c.status === 'refused' ? <span className="tag warn">{t('Not sent', 'Tidak dihantar')}</span> : c.status === 'error' ? <span className="tag bad">{t('Failed', 'Gagal')}</span> : c.status === 'sent' ? <span className="tag warn">{t('Outcome unknown', 'Hasil tidak diketahui')}</span> : null} <span className="muted">{c.user?.name}</span></span><span className="muted tnum">{c.cost_usd === null ? '' : usd(c.cost_usd)}</span></summary>
            {c.status === 'sent' && <p>{t('This was sent, but no answer was recorded. It may still be under way, or the connection or the worker stopped. Treat it as received by the model.', 'Ini telah dihantar, tetapi tiada jawapan direkodkan. Ia mungkin masih berjalan, atau sambungan atau pekerja terhenti. Anggap ia telah diterima oleh model.')}</p>}
            <Facts rows={[
              [t('Model', 'Model'), c.model], [t('Sent to', 'Dihantar ke'), c.status === 'refused' ? c.host + t(' (blocked) ', ' (disekat) ') + (c.policy_reason ?? '') : c.host],
              [t("Text masking", "Penyamaran teks"), !c.masking ? "-" : c.masking.masked ? <span className="hash">{t("On","Aktif")} {Object.entries(c.masking.counts ?? {}).map(([k,v])=>[kinds.get(k),v].join(" ")).join(", ")} {c.masking.finder} {c.masking.rules}</span> : t("Off","Tidak aktif")],
              [t('Instruction', 'Arahan'), c.prompt_id ? c.prompt_id + ', ' + t('version ', 'versi ') + c.prompt_version : '-'],
              [t('Amount', 'Jumlah'), [c.audio_ms ? span(c.audio_ms / 1000) + t(' of sound', ' bunyi') : '', c.input_tokens !== null ? num(c.input_tokens) + t(' tokens in', ' token masuk') : '', c.output_tokens !== null ? num(c.output_tokens) + t(' tokens out', ' token keluar') : ''].filter(Boolean).join(', ') || '-'],
              [t('Took', 'Mengambil masa'), c.latency_ms === null ? '-' : c.latency_ms < 100 ? t('under 0.1 s', 'bawah 0.1 s') : num(c.latency_ms / 1000, 1) + ' s'], ...(c.item_id ? [[t('Item', 'Item'), <Link key="i" href={'/items/' + c.item_id}>{c.item_id}</Link>] as [string, ReactNode]] : []),
              ...(c.input_sha256 ? [[t('Fingerprint of what was sent', 'Cap jari digital bagi apa yang dihantar'), <Hash key="a" value={c.input_sha256} />] as [string, ReactNode]] : []), ...(c.request_sha256 ? [[t('Fingerprint of the whole request', 'Cap jari digital keseluruhan permintaan'), <Hash key="r" value={c.request_sha256} />] as [string, ReactNode]] : []), ...(c.output_sha256 ? [[t('Fingerprint of the answer', 'Cap jari digital jawapan'), <Hash key="b" value={c.output_sha256} />] as [string, ReactNode]] : [])]} />
            {!c.input_sha256 && <p className="muted">{t('What was sent, for which item and by whom is shown only to people who may open it.', 'Apa yang dihantar, untuk item mana dan oleh siapa hanya ditunjukkan kepada orang yang boleh membukanya.')}</p>}
          </details></li>
        ))}</ul><More next={q.next} busy={q.busy} load={q.loadMore} /></>
      ) : <p>{t('No AI calls match.', 'Tiada panggilan AI yang sepadan.')}</p>}
    </div>
  );
}
