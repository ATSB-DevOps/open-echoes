import { describe, expect, it } from 'vitest';
import type { Item, RenditionSummary } from '../../src/lib/types';
import { hasPlace, isTyped, lineKey, moveOn, type LineDraft } from '../../src/pages/item/lines';

const made = (id: string, at: number, status = 'done', language = 'en') => ({ id, kind: 'translation', language, status, stale: false, created_at: '2026-12-01T0' + at + ':00:00Z' }) as RenditionSummary;
const item = (...renditions: RenditionSummary[]) => ({ renditions }) as unknown as Item;
const line = (text: string, from = 'Machine.'): LineDraft => ({ from, text, revision: 3, theirs: null, lang: 'en', source: { id: 's1', revision: 1 } as LineDraft['source'] });
const text = new Map([['s1', 1], ['s2', 1]]);

describe('corrections of a translation that is made again', () => {
  it('stay where they are while nothing newer is ready', () => {
    const l = { [lineKey('r1', 's1')]: line('Mine.') };
    expect(moveOn(item(made('r1', 1)), l, text)).toBeNull();
    expect(moveOn(item(made('r1', 1), made('r2', 2, 'running')), l, text)).toBeNull();
    expect(moveOn(item(made('r1', 1), made('r2', 2, 'done', 'ms')), l, text)).toBeNull();
  });
  it('move to the same passage of the newer one and are compared with it', () => {
    const next = moveOn(item(made('r1', 1), made('r2', 2)), { [lineKey('r1', 's1')]: line('Mine.'), [lineKey('r1', 's2')]: line('Machine.') }, text)!;
    expect(next).toEqual({ [lineKey('r2', 's1')]: { ...line('Mine.'), revision: -1 } });
  });
  it('do not cover one that is open there already', () => {
    const l = { [lineKey('r2', 's1')]: line('Newer.'), [lineKey('r1', 's1')]: line('Older.') };
    expect(moveOn(item(made('r1', 1), made('r2', 2)), l, text)).toBeNull();
    expect(hasPlace(item(made('r1', 1), made('r2', 2)), lineKey('r1', 's1'), l[lineKey('r1', 's1')]!, text)).toBe(false);
  });
  it('are not dropped when the passage is gone, and have no place then', () => {
    const l = { [lineKey('r1', 'gone')]: line('Mine.') }, i = item(made('r1', 1), made('r2', 2));
    expect(moveOn(i, l, text)).toBeNull();
    expect(hasPlace(i, lineKey('r1', 'gone'), line('Mine.'), text)).toBe(false);
  });
  it('have no place while the translation is being made or has failed', () => {
    for (const s of ['queued', 'running', 'failed']) expect(hasPlace(item(made('r1', 1), made('r2', 2, s)), lineKey('r1', 's1'), line('Mine.'), text)).toBe(false);
    expect(hasPlace(item(made('r1', 1)), lineKey('r1', 's1'), line('Mine.'), text)).toBe(true);
    expect(isTyped(line(' Machine. '))).toBe(false);
  });
});
