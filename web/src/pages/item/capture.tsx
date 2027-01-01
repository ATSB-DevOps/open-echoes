import { useState } from 'react';
import { endText, missingText, type DeviceMark } from '../../lib/capture';
import { exact, num } from '../../lib/format';
import { useT } from '../../lib/i18n';
import type { Player } from '../../lib/player';
import { clock } from '../../lib/timing';
import type { Item } from '../../lib/types';
import { exactLength } from '../../lib/warnings';
import { Icon } from '../../ui/icons';
import { Button, Facts, Section } from '../../ui/kit';

const FEW = 3, SOME = 10;
/** Remarks of the recording device between two passages. They are no part of the text, and nobody has checked them. */
export function DeviceMarks({ list, player }: { list: readonly DeviceMark[]; player: Player | null }) {
  const t = useT();
  const [all, setAll] = useState(false);
  return (
    <div className="device-marks" role="note" data-testid="device-marks">
      <Icon name="mic" size={18} />
      <div><p className="small-text muted">{t('Reported by the recording device', 'Dilaporkan oleh peranti rakaman')}</p>
        {(all ? list : list.slice(0, FEW)).map((m) => <p key={m.key}>{m.text}{player && m.ms !== null && <> <button type="button" className="source" onClick={() => player.playFrom(Math.max(0, m.ms! - 2000))} aria-label={t('Listen from just before ', 'Dengar dari sejurus sebelum ') + clock(m.ms)}><Icon name="play" size={14} />{clock(m.ms)}</button></>}</p>)}
        {!all && list.length > FEW && <Button small kind="quiet" onClick={() => setAll(true)}>{t('Show all ' + list.length, 'Papar semua ' + list.length)}</Button>}</div>
    </div>
  );
}
/** All of it, on the page with the details. */
export function DeviceReport({ item }: { item: Item }) {
  const t = useT();
  const [all, setAll] = useState(false);
  const c = item.capture;
  if (!c) return null;
  const hours = (item.duration_ms ?? 0) >= 3_600_000, n = c.missing.length;
  return (
    <Section title={t('What the recording device reported', 'Apa yang dilaporkan oleh peranti rakaman')} lead={t('This comes from the device that made the recording, by its own clock. Echoes has not measured it and cannot check it.', 'Ini datang daripada peranti yang membuat rakaman, mengikut jamnya sendiri. Echoes tidak mengukurnya dan tidak dapat menyemaknya.')}>
      <div data-testid="device-report"><Facts rows={[
        [t('Began', 'Bermula'), exact(c.started_at)], [t('Ended', 'Tamat'), exact(c.ended_at)],
        [t('How it ended', 'Cara ia tamat'), c.ended_by === 'itself' ? t('By itself. ', 'Terhenti sendiri. ') + endText(c.reason) : t('Somebody stopped it.', 'Seseorang menghentikannya.')],
        [t('Paused by a person', 'Dijeda oleh seseorang'), typeof c.paused_ms !== 'number' ? t('The device did not say', 'Peranti tidak menyatakannya') : c.paused_ms ? exactLength(c.paused_ms) + t(' in all', ' kesemuanya') : t('Never', 'Tidak pernah')],
        [t('Missing or silent', 'Tiada atau senyap'), n ? (n === 1 ? t('Noticed at 1 place, about ', 'Dikesan di 1 tempat, kira-kira ') : t('Noticed at ' + num(n) + ' places, about ', 'Dikesan di ' + num(n) + ' tempat, kira-kira ')) + exactLength(c.missing_ms) + t(' in all', ' kesemuanya') : t('Nothing', 'Tiada')],
      ]} />
      {n > 0 && <ul className="plain-list">{(all ? c.missing : c.missing.slice(0, SOME)).map((m, i) => <li key={m.start_ms}>{missingText(m, hours, c.missing.slice(0, i))}</li>)}</ul>}
      {!all && n > SOME && <Button small kind="quiet" onClick={() => setAll(true)}>{t('Show all ' + num(n), 'Papar semua ' + num(n))}</Button>}</div>
    </Section>
  );
}
