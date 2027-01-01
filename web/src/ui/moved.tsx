import type { ReactNode } from 'react';
import { useT } from '../lib/i18n';
import type { Item, Segment } from '../lib/types';
import { whoSpoke } from '../pages/item/model';
import { Diff } from './changes';
import { Button, Notice } from './kit';

/** A passage that something here rests on, as the person saw it and as it is now; now is null when it is no longer in the transcript. */
export interface MovedPlace { key: string; was: Segment; now: Segment | null }
/** What somebody changed under the words that are being written here. Nothing is saved about it until the person has looked. */
export function Moved({ list, item, title, onSeen, children }: { list: readonly MovedPlace[]; item: Item; title: string; onSeen: () => void; children: ReactNode }) {
  const t = useT();
  if (!list.length) return null;
  return (
    <div data-testid="source-moved"><Notice tone="warn" live title={title} actions={<Button small onClick={onSeen}>{t('I have looked again', 'Saya telah menyemak semula')}</Button>}>
      <ul className="changes" aria-label={t('What changed', 'Apa yang berubah')}>{list.map(({ key, was, now }) => (
        <li key={key}>
          {!now ? <><p>{t('This passage is no longer in the transcript:', 'Petikan ini tiada lagi dalam transkrip:')}</p><Diff before={was.text} after="" /></> : <>
            {was.text !== now.text && <Diff before={was.text} after={now.text} />}
            {was.speaker !== now.speaker && <p>{t('Who is speaking: ', 'Siapa yang bercakap: ')}<del>{whoSpoke(item, was.speaker) ?? '-'}</del> <ins>{whoSpoke(item, now.speaker) ?? '-'}</ins></p>}
            {was.text === now.text && was.speaker === now.speaker && <p>{t('The words are the same. A word in dispute was settled, or the passage was divided or changed and changed back.', 'Perkataannya sama. Satu perkataan yang dipertikaikan telah diputuskan, atau petikan ini dibahagi atau diubah dan diubah semula.')}</p>}</>}</li>
      ))}</ul><p>{children}</p>
    </Notice></div>
  );
}
