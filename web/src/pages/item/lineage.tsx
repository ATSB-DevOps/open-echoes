import { useEffect, useRef, type ReactNode } from 'react';
import { exact } from '../../lib/format';
import { useT } from '../../lib/i18n';
import { useGet } from '../../lib/query';
import { clock } from '../../lib/timing';
import type { Item, Lineage, Segment } from '../../lib/types';
import { Diff } from '../../ui/changes';
import { Button, Hash, Load, Rule } from '../../ui/kit';
import { placeName, speakerName } from './model';
import { OtherReadings } from './reading';

const Step = ({ rule, title, children }: { rule: 'machine' | 'edited' | 'certified'; title: ReactNode; children: ReactNode }) => (
  <li className="trace-step"><Rule state={rule} /><div className="stack-s"><h3>{title}</h3>{children}</div></li>
);

export function LineagePanel({ item, seg, onClose }: { item: Item; seg: Segment; onClose: () => void }) {
  const t = useT();
  const q = useGet<Lineage>('/segments/' + seg.id + '/lineage');
  const ref = useRef<HTMLElement>(null);
  useEffect(() => { ref.current?.focus(); }, [seg.id]);
  return (
    <aside className="trace" aria-label={t('Where did this come from?', 'Dari mana datangnya ini?')} tabIndex={-1} ref={ref} onKeyDown={(e) => { if (e.key === 'Escape') { e.stopPropagation(); onClose(); } }}>
      <div className="trace-head"><h2>{t('Where did this come from?', 'Dari mana datangnya ini?')}</h2><Button kind="quiet" icon="close" aria-label={t('Close', 'Tutup')} onClick={onClose} /></div>
      <Load q={q}>{(l) => (
        <ol className="trace-list">
          <Step rule="machine" title={t('The original file', 'Fail asal')}>
            <p>{item.filename}{l.source.start_ms !== null && l.source.end_ms !== null ? ', ' + clock(l.source.start_ms) + t(' to ', ' hingga ') + clock(l.source.end_ms) : l.source.locator ? ', ' + placeName(l.source.locator) : ''}</p>
            <p className="muted small-text">{t('Fingerprint (SHA-256)', 'Cap jari digital (SHA-256)')}</p><Hash value={l.source.sha256} />
          </Step>
          {l.revisions.map((r, i) => {
            const prev = l.revisions[i - 1];
            const human = r.source === 'human';
            return (
              <Step key={r.rev} rule={human ? 'edited' : 'machine'} title={human ? t('Changed by ', 'Diubah oleh ') + (r.author?.name ?? '') : t('Written by the machine', 'Ditulis oleh mesin')}>
                <p className="muted small-text">{exact(r.at)}</p>
                {human && prev ? (prev.text === r.text ? (prev.speaker !== r.speaker ? <p>{t('Speaker changed to ', 'Penutur ditukar kepada ') + (speakerName(item, r.speaker) ?? '-')}</p> : <p>{t('Checked against the recording; no words changed.', 'Disemak dengan rakaman; tiada perkataan diubah.')}</p>) : <Diff before={prev.text} after={r.text} />) : <p className="quote">{r.text}</p>}
                {i === 0 && <OtherReadings list={r.other_readings ?? []} />}
                {r.reason && <p>{t('Reason: ', 'Sebab: ')}{r.reason}</p>}
                {r.model_call && <p className="muted small-text">{t('Model ', 'Model ')}{r.model_call.model}{t(' at ', ' di ')}{r.model_call.host}{r.model_call.prompt_id ? t(', instruction ', ', arahan ') + r.model_call.prompt_id + ' v' + r.model_call.prompt_version : ''}. {t('Call ', 'Panggilan ')}<span className="hash">{r.model_call.id}</span></p>}
              </Step>
            );
          })}
          {l.certified ? <Step rule="certified" title={t('Certified by ', 'Disahkan oleh ') + l.certified.by.name}><p className="muted small-text">{exact(l.certified.at)}</p>{!!l.certified.open_marks && <p>{t(l.certified.open_marks + (l.certified.open_marks === 1 ? ' word was' : ' words were') + ' still marked as unclear when it was certified.', l.certified.open_marks + ' perkataan masih ditandakan sebagai tidak jelas semasa disahkan.')}</p>}{l.certified.note && <p>{l.certified.note}</p>}</Step>
            : <li className="trace-pending muted">{t('Not certified yet.', 'Belum disahkan.')}</li>}
        </ol>
      )}</Load>
    </aside>
  );
}
