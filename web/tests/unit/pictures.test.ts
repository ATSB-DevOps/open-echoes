import { expect, it } from 'vitest';
import { pictureSource, pictureStatus } from '../../src/pages/item/model';

it('links to a picture reading first and otherwise to its page or paragraph', () => {
  const source = ['page10/p1', 'page1/p3@10,20,30,40', 'page1/picture1/p1', 'p6', 'body/p7'].map((locator) => ({ locator }));
  expect(pictureSource(source, 'page1/picture1')).toBe(source[2]);
  expect(pictureSource(source, 'page1/picture2')).toBe(source[1]);
  expect(pictureSource(source, 'p6/picture1')).toBe(source[3]);
  expect(pictureSource(source, 'body/p7/picture2')).toBe(source[4]);
  expect(pictureSource([], 'page1')).toBeUndefined();
});

it('never counts an unknown or unfinished set as zero', () => {
  const none = { running: false, set_id: null, unreviewed: 0 };
  expect(pictureStatus(none, false)).toContain('not been described');
  expect(pictureStatus({ ...none, running: true }, false)).toContain('in progress');
  expect(pictureStatus({ ...none, set_id: 'old' }, true)).toContain('could not');
  expect(pictureStatus(undefined, false)).not.toContain('(0)');
  expect(pictureStatus({ ...none, set_id: 'done' }, false)).toContain('(0)');
});
