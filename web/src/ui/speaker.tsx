import { atLeast } from '../lib/access';
import { blockText, sourceRange, voiceless } from '../lib/editing';
import { dateTime } from '../lib/format';
import { useT } from '../lib/i18n';
import type { Block, Item, Segment, Statement } from '../lib/types';
import { Icon } from './icons';
import { Agree, Button, Confirm, LinkButton, Notice, useAgreed } from './kit';
import { Signs } from './signs';

type Known = ReadonlyMap<string, Segment>;
/** "Part 2" or "Parts 2, 5". */
export function useParts() {
  const t = useT();
  return (n: readonly number[]) => t((n.length === 1 ? 'Part ' : 'Parts ') + n.join(', '), 'Bahagian ' + n.join(', '));
}

/** Under a part of a statement: that nobody knows whose words these are, or who settled it. */
export function SpeakerMark({ b, item, byId, play, onSettle, busy }: { b: Block; item: Item; byId: Known; play: ((ids: readonly string[]) => void) | null; onSettle?: () => void; busy?: boolean }) {
  const t = useT();
  if (b.speaker_unknown) {
    const ids = voiceless(b, byId), first = ids.find((i) => byId.has(i));
    const names = atLeast(item.my_role, 'operator') && item.status !== 'certified';
    return (
      <div className="unsettled" data-testid="speaker-unknown">
        <p><Icon name="warning" size={17} /><span><strong>{t('Speaker not known.', 'Penutur tidak diketahui.')}</strong> {t('The recording does not tell who said these words.', 'Rakaman tidak menunjukkan siapa yang menuturkan perkataan ini.')}</span></p>
        <div className="actions">
          {play && sourceRange(ids, byId) && <Button small icon="play" onClick={() => play(ids)}>{t('Hear this place', 'Dengar bahagian ini')}</Button>}
          {onSettle && <Button small icon="check" busy={busy ?? false} onClick={onSettle}>{t('Confirm who said it', 'Sahkan siapa yang menuturkannya')}</Button>}
          {first && <LinkButton small kind="quiet" icon={names ? 'edit' : 'right'} href={'/items/' + item.id + '?at=' + first}>{names ? t('Name the speaker in the transcript', 'Namakan penutur dalam transkrip') : t('See it in the transcript', 'Lihat dalam transkrip')}</LinkButton>}
        </div>
      </div>
    );
  }
  const c = b.speaker_confirmed;
  if (!c) return null;
  const at = c.by.name + ', ' + dateTime(c.at);
  return <p className="settled muted small-text" data-testid="speaker-settled"><Icon name="check" size={15} /><span>{{
    confirmed: t('The speaker was not known. Confirmed as the words of the person making the statement: ', 'Penutur tidak diketahui. Disahkan sebagai kata-kata orang yang membuat pernyataan: '),
    rewritten: t('The speaker was not known. Rewritten by ', 'Penutur tidak diketahui. Ditulis semula oleh '),
    readback: t('The speaker was not known. Corrected during the reading, recorded by ', 'Penutur tidak diketahui. Dibetulkan semasa bacaan, direkodkan oleh '),
  }[c.how] + at}</span></p>;
}

/** One part at a time, after listening, and with what it costs said beforehand. */
export function SettleDialog({ s, moved, b, part, item, byId, play, onDone, onClose }: { s: Statement; /** Somebody has saved another version since. */ moved: boolean; b: Block; part: number; item: Item; byId: Known; play: ((ids: readonly string[]) => void) | null; onDone: () => Promise<unknown>; onClose: () => void }) {
  const t = useT();
  const ids = voiceless(b, byId);
  const sure = useAgreed(JSON.stringify([s.version, moved, b.question, blockText(b), b.segment_ids.map((i) => [byId.get(i)?.revision, byId.get(i)?.text])]));
  return (
    <Confirm title={t('Who said part ' + part + '?', 'Siapa yang menuturkan bahagian ' + part + '?')} action={t('Confirm this part', 'Sahkan bahagian ini')} ready={sure.yes && !moved} onDone={onDone} onClose={onClose}>
      <div className="stack">
        {moved && <Notice tone="warn" live title={t('The statement changed meanwhile', 'Pernyataan telah berubah sementara itu')}>{t('Close this and read the change first.', 'Tutup ini dan baca perubahan itu dahulu.')}</Notice>}
        <blockquote className="record quoted" lang={s.language}>{b.type === 'qa' && b.question && <p className="q"><Signs text={b.question} /></p>}<p><Signs text={blockText(b)} /></p></blockquote>
        <div className="said"><p className="muted small-text">{t('In the recording, by a voice that is not known', 'Dalam rakaman, oleh suara yang tidak diketahui')}</p>{ids.map((i) => byId.get(i)).filter((x) => !!x).map((x) => <p key={x.id} lang={x.language ?? undefined}>{x.text}</p>)}</div>
        {play && sourceRange(ids, byId) && <div><Button small icon="play" onClick={() => play(ids)}>{t('Hear this place', 'Dengar bahagian ini')}</Button></div>}
        <p>{t('If somebody else said it, do not confirm. Rewrite the part, or name the speaker in the transcript.', 'Jika orang lain yang menuturkannya, jangan sahkan. Tulis semula bahagian ini, atau namakan penutur dalam transkrip.')}</p>
        {!item.allow_self_certify && <p><strong>{s.worked_on_by_me ? t('You have worked on this statement, so somebody else has to lock it.', 'Anda telah mengerjakan pernyataan ini, jadi orang lain perlu menguncinya.') : t('If you confirm it, you cannot lock this statement. Somebody else has to.', 'Jika anda mengesahkannya, anda tidak boleh mengunci pernyataan ini. Orang lain perlu melakukannya.')}</strong></p>}
        <Agree name="speaker" label={t('I know that the person making this statement said these words', 'Saya tahu bahawa orang yang membuat pernyataan ini menuturkan perkataan ini')} agreed={sure} />
        <p className="muted small-text">{t('Your name and the time are kept with this part.', 'Nama anda dan masanya disimpan bersama bahagian ini.')}</p>
      </div>
    </Confirm>
  );
}
