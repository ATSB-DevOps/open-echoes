import { readdirSync, readFileSync } from 'node:fs';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { beforeAll, describe, expect, it, vi } from 'vitest';
import { LangProvider } from '../../src/lib/i18n';
import type { SourceWarning } from '../../src/lib/types';
import { placeName } from '../../src/pages/item/model';
import { exactLength, isAt, isOpen, spots, tell, warningName } from '../../src/lib/warnings';

const w = (code: string, params: Record<string, unknown> = {}) => ({ code, params });
const SERIOUS = ['no_words_found', 'media_incomplete', 'media_damaged', 'text_layer_unreliable', 'page_images_not_read', 'formula_results_missing', 'embedded_content_skipped', 'encoding_guessed', 'other_audio_tracks', 'second_model_heard_more', 'join_uncertain', 'form_not_read', 'pictures_not_read', 'text_layer_from_scan', 'speech_without_words', 'faint_words_unsure', 'hidden_content', 'tracked_changes', 'recording_interrupted', 'earlier_interruption_reported', 'recording_length_differs', 'struck_out', 'numbers_differ', 'page_styles_not_read', 'corrections_not_written', 'corrections_outdated', 'words_stretched', 'text_not_read', 'cues_damaged', 'drawings_not_read', 'file_repaired', 'marks_not_decided', 'looks_not_decided', 'cells_not_decided', 'formulas_not_judged', 'lines_not_translated', 'ticks_to_compare', 'tables_unsure'];
const MINOR = ['table_continues', 'table_headers_kept', 'values_used_by_formulas_kept', 'formatting_simplified', 'chart_text_skipped', 'comments_skipped', 'drawing_text_skipped', 'pivot_tables_not_updated', 'external_template_removed', 'length_not_stated', 'repeated_pictures_not_read', 'main_text_only', 'quiet_part_skipped', 'playback_missing', 'part_without_words', 'layout_text_not_read', 'sound_without_words', 'fields_not_shown', 'descriptions_not_read', 'list_numbers_not_read', 'cell_colours_not_read'];

it('knows every code that the worker can send', () => {
  const read = (f: string) => readFileSync(new URL('../../../workers/echoes_worker/' + f, import.meta.url), 'utf8'), sent = readdirSync(new URL('../../../workers/echoes_worker/', import.meta.url), { recursive: true, encoding: 'utf8' }).filter((f) => f.endsWith('.py') && !f.includes('__pycache__'));
  const serious = [...read('notices.py').split('SERIOUS = {')[1]!.split('}')[0]!.matchAll(/"(\w+)"/g)].map((m) => m[1]!), all = new Set([...serious, ...sent.flatMap((f) => [...read(f).matchAll(/notices?\.add\(\s*"(\w+)"/g)].map((m) => m[1]!))]);
  expect(serious.length).toBeGreaterThan(25); expect(serious.filter((c) => !SERIOUS.includes(c))).toEqual([]); expect(all.size).toBeGreaterThan(serious.length); expect([...all].filter((c) => !SERIOUS.includes(c) && !MINOR.includes(c))).toEqual([]);
});
describe('in English', () => {
  it('says how much of a damaged recording could be read', () => expect(tell(w('media_incomplete', { expected_ms: 120_000, decoded_ms: 74_000 })).what).toBe('This recording appears to be damaged. 1 min 14 s of 2 min 0 s could be read.'));
  it('names the pages', () => {
    expect(tell(w('page_images_not_read', { pages: [4] })).what).toBe('There are pictures that were not read on page 4.');
    expect(tell(w('page_images_not_read', { pages: [2, 3, 5] })).what).toContain('pages 2, 3 and 5.');
    expect(tell(w('text_layer_unreliable', { pages: Array.from({ length: 30 }, (_, i) => i + 1) })).what).toContain('pages 1, 2, 3, 4, 5, 6, 7, 8 and 22 more.');
  });
  it('says what the server found out about how a recording arrived', () => {
    const early = (p: object) => tell(w('earlier_interruption_reported', { earlier: 1, missing: 2, missing_ms: 5000, ended_by_itself: true, report_given: false, ...p }));
    expect(early({}).what).toBe('An earlier upload of this recording came with a report of an interruption: about 5 s of sound is missing or silent, noticed at 2 places, and it ended by itself.'); expect(early({}).todo).toMatch(/^This upload came without a report\./); expect(early({ report_given: true }).todo).toMatch(/^This upload came with a different report\./); expect(early({ earlier: 3, missing: 0, missing_ms: 0 }).what).toBe('3 earlier uploads of this recording came with a report of an interruption. The latest said: it ended by itself.');
    const long = (reported_ms: number, measured_ms: number, pauses_known = true) => tell(w('recording_length_differs', { reported_ms, measured_ms, pauses_known })); expect(long(600_000, 723_000).what).toBe('The recording is longer than the device reported: it lasts 12 min 3 s, and by the report it should last 10 min 0 s.'); expect(long(600_000, 60_000).what).toMatch(/^The recording is shorter/); expect(long(1, 90_000, false).todo).toContain('did not say how long it was paused');
  });
  it('tells hidden sheets from hidden passages, and what was struck out or not written', () => {
    const hidden = (p: object) => tell(w('hidden_content', { ...p })).what;
    expect(hidden({ count: 1 })).toMatch(/^1 passage in this file cannot be seen/); expect(hidden({ count: 3 })).toMatch(/^3 passages/); expect(hidden({ places: ['sheet'], count: 2 })).toMatch(/^2 passages[\s\S]*Parts of this file are hidden/); expect(hidden({ places: ['sheet'] })).toMatch(/^Parts of this file are hidden/);
    expect(tell(w('struck_out', { count: 1 })).what).toBe('Text is struck out in 1 place of this file. It is not part of the text here.'); expect(tell(w('struck_out', { count: 4 })).what).toContain('in 4 places');
    expect(tell(w('corrections_not_written', { count: 2, lines: [1, 3] })).what).toMatch(/^2 corrections that people made/); expect(tell(w('corrections_not_written', { count: 1 })).what).toMatch(/^1 correction that a person made/); expect(tell(w('numbers_differ', { count: 1, lines: [2] })).what).toMatch(/^In 1 passage/);
  });
  it('says which corrections are older than the original, where a word was stretched, and that fields are hidden', () => {
    expect(tell(w('corrections_outdated', { count: 1, lines: [4] })).what).toMatch(/^1 correction that a person made[\s\S]*older than the last change of the original/); expect(tell(w('corrections_outdated', { count: 3 })).what).toMatch(/^3 corrections/);
    const long = w('words_stretched', { ranges: [[1000, 46_000]] }); expect(tell(long).what).toMatch(/^In 1 place the speech model/); expect(tell(long).todo).toContain('Listen'); expect(spots(long)).toEqual([{ ms: 1000 }]);
    expect(tell(w('fields_not_shown', { count: 1 })).what).toMatch(/^1 hidden field /); expect(tell(w('fields_not_shown', { count: 2 })).what).toMatch(/^2 hidden fields /);
  });
  it('counts one and many', () => {
    expect(tell(w('media_damaged', { gaps: [[1, 2]] })).what).toBe('The sound is damaged in 1 place.'); expect(tell(w('media_damaged', { gaps: 3 })).what).toBe('The sound is damaged in 3 places.');
    expect(tell(w('formula_results_missing', { cells: 1 })).what).toMatch(/^1 cell holds/); expect(tell(w('formula_results_missing', { cells: 1200 })).what).toMatch(/^1,200 cells hold/);
  });
  it('says what the newer codes mean', () => {
    expect(tell(w('repeated_pictures_not_read', { count: 1 })).what).toMatch(/^1 picture that is on every page/); expect(tell(w('repeated_pictures_not_read', { count: 3 })).what).toMatch(/^3 pictures that are on every page/);
    expect(tell(w('join_uncertain', { at_ms: [7] })).what + tell(w('join_uncertain', { at_ms: [7] })).todo).toMatch(/disagree[\s\S]*twice/); expect(tell(w('formula_results_missing', { cells: 2 })).what).toContain('shown as 0');
    expect(spots(w('quiet_part_skipped', { ranges: [[4000, 9000]] }))).toEqual([{ ms: 4000 }]);
  });
  it('names what a file holds and the text here does not', () => {
    expect(tell(w('text_not_read', { count: 1 })).what).toBe('1 piece of text in this file could not be taken over. It is missing here.'); expect(tell(w('text_not_read', { count: 1200 })).what).toMatch(/^1,200 pieces of text in this file could not be taken over\. They are/);
    expect(tell(w('cues_damaged', { count: 1, lines: [14] })).what).toBe('1 subtitle in this file has a time that is missing or cannot be right, at line 14 of the file. The words were read; their times here are an estimate.'); expect(tell(w('cues_damaged', { count: 2, lines: [3, 14] })).what).toMatch(/^2 subtitles in this file have times [\s\S]*at lines 3 and 14 of the file/); expect(spots(w('cues_damaged', { count: 1, lines: [3] }))).toEqual([]);
    expect(tell(w('drawings_not_read', { pages: [2, 5] })).what).toMatch(/not read on pages 2 and 5, such as a signature/); expect(spots(w('drawings_not_read', { pages: [2, 5] }))).toEqual([{ page: 2 }, { page: 5 }]); expect(tell(w('file_repaired')).todo).toMatch(/undamaged copy/);
    expect(tell(w('descriptions_not_read', { count: 1 })).what).toMatch(/^1 text that is not/); expect(tell(w('descriptions_not_read', { count: 4 })).what).toMatch(/^4 texts that are not/); expect(tell(w('list_numbers_not_read', { count: 1 })).what).toMatch(/^1 number of a list/); expect(tell(w('list_numbers_not_read', { count: 4 })).what).toMatch(/^4 numbers of lists/);
    for (const code of ['comments_skipped', 'layout_text_not_read']) expect(tell(w(code, { count: 2 })).what).toMatch(/not translated/);
  });
  it('says what a scan with hidden text and sound without words mean, and where', () => {
    const scan = w('text_layer_from_scan', { pages: [1, 4] }), sound = w('speech_without_words', { ranges: [[61_000, 90_000], [200_000, 230_000]] });
    expect(tell(scan).what).toContain('pages 1 and 4'); expect(tell(scan).what).toMatch(/[Ss]tamps and handwriting/); expect(spots(scan)).toEqual([{ page: 1 }, { page: 4 }]);
    expect(tell(sound).what).toMatch(/in 2 places/); expect(spots(sound)).toEqual([{ ms: 61_000 }, { ms: 200_000 }]); expect(tell(w('playback_missing')).what).toMatch(/cannot be played/);
  });
  it('tells sound that is no speech from speech that was missed, and names the text of slide layouts', () => {
    const noise = w('part_without_words', { ranges: [[30_000, 45_000]] });
    expect(tell(noise).what).toBe('There is sound in 1 place that does not seem to be speech. No words were written for it.'); expect(spots(noise)).toEqual([{ ms: 30_000 }]);
    expect(tell(w('layout_text_not_read', { count: 1 })).what).toMatch(/^1 piece of text that stands/); expect(tell(w('layout_text_not_read', { count: 5 })).what).toMatch(/^5 pieces of text that stand/);
  });
  it('still reads well when the figures are missing or wrong', () => {
    for (const code of SERIOUS) for (const params of [{}, { pages: 'x', gaps: null, cells: {}, expected_ms: 'a', ranges: [['b']], at_ms: [null], tracks: NaN, charset: 7, count: 'x', slides: {}, sheets: [null] }]) {
      const x = tell(w(code, params)); expect(x.what + x.todo, code).not.toMatch(/undefined|null|NaN|\[object/); expect(spots(w(code, params)), code).toEqual([]);
    }
  });
  it('shows a character set only when it looks like one', () => { expect(tell(w('encoding_guessed', { charset: 'windows-1252' })).what).toContain('(windows-1252)'); expect(tell(w('encoding_guessed', { charset: 'some <b>text</b>' })).what).not.toContain('text</b>'); });
  it('never hides a code it does not know', () => { expect(tell(w('brand_new')).what).toContain('(brand_new)'); expect(tell(w('brand_new')).todo).not.toBe(''); expect(warningName('brand_new')).toBe('brand new'); });
  it('gives exact lengths', () => { expect(exactLength(59_400)).toBe('59 s'); expect(exactLength(3_723_000)).toBe('1 h 2 min 3 s'); });
});
/** Locators as the worker sends them, contract section 7.1. */
const PLACES: [string, string, string][] = [
  ['body/p12', 'Paragraph 12', 'Perenggan 12'], ['p7', 'Paragraph 7', 'Perenggan 7'], ['r3/c2', 'Row 3, column 2', 'Baris 3, lajur 2'], ['body/t2/r3/c1/p1', 'Table 2, row 3', 'Jadual 2, baris 3'], ['header1/p1', 'Page header', 'Pengepala'], ['footer1/p1', 'Page footer', 'Pengaki'], ['footnotes/n1/p1', 'Footnote', 'Nota kaki'],
  ['slide3/shape5/r2/c1/p1', 'Slide 3', 'Slaid 3'], ['slide3/notes/p2', 'Slide 3 notes', 'Slaid 3 nota'], ['Sheet1!B7', 'Sheet1 B7', 'Sheet1 B7'], ['page2/p4@72,90,520,130', 'Page 2', 'Halaman 2'], ['page1/t1/r5@72,90,520,130', 'Page 1, table 1, row 5', 'Halaman 1, jadual 1, baris 5'], ['cue5', 'Subtitle 5', 'Sari kata 5'],
  ['body/p3/picture1/p1', 'Paragraph 3, picture 1', 'Perenggan 3, gambar 1'], ['body/picture2/p1', 'Picture 2', 'Gambar 2'], ['body/t2/r3/c1/p1/picture1/p4', 'Table 2, row 3, picture 1', 'Jadual 2, baris 3, gambar 1'], ['header1/picture1/p1', 'Page header, picture 1', 'Pengepala, gambar 1'],
  ['slide3/picture1/p2', 'Slide 3, picture 1', 'Slaid 3, gambar 1'], ['slide3/notes/picture1/p1', 'Slide 3 notes, picture 1', 'Slaid 3 nota, gambar 1'], ['Sheet1!picture1/p1', 'Sheet1, picture 1', 'Sheet1, gambar 1'], ['page 1!picture2/p1', 'page 1, picture 2', 'page 1, gambar 2'], ['page2/picture1/p1', 'Page 2, picture 1', 'Halaman 2, gambar 1'],
  ['page1/field1@72,90,520,130', 'Page 1, form field 1', 'Halaman 1, medan borang 1'], ['page1/note1@72,90,520,130', 'Page 1, note 1', 'Halaman 1, nota 1'], ['page2/note1', 'Page 2, note 1', 'Halaman 2, nota 1'],
  ['Bayaran!margin2', 'Bayaran, header or footer', 'Bayaran, pengepala atau pengaki'], ['layout2/p1', 'Behind the slides, layout 2', 'Di belakang slaid, reka letak 2'],
  ['slide3/chart1/p1', 'Slide 3, chart 1', 'Slaid 3, carta 1'], ['Sheet1!box1/p1', 'Sheet1, text box 1', 'Sheet1, kotak teks 1'], ['Sheet1!chart1/p1', 'Sheet1, chart 1', 'Sheet1, carta 1'], ['body/p12/diagram1/p2', 'Paragraph 12, diagram 1', 'Perenggan 12, rajah 1'],
];
describe('pictures and forms', () => {
  it('counts pictures and says where they are', () => {
    expect(tell(w('pictures_not_read', { count: 1, slides: [3] })).what).toBe('1 picture in this file was not read or translated, on slide 3.');
    expect(tell(w('pictures_not_read', { count: 4, sheets: [1, 2] })).what).toBe('4 pictures in this file were not read or translated, on sheets 1 and 2.');
    expect(tell(w('pictures_not_read', { count: 2 })).what).toBe('2 pictures in this file were not read or translated.');
  });
  it('leads to the slide', () => { expect(spots(w('pictures_not_read', { count: 1, slides: [3] }))).toEqual([{ slide: 3 }]); expect(isAt({ slide: 3 }, 'slide3/shape1/p1')).toBe(true); expect(isAt({ slide: 3 }, 'slide31/shape1/p1')).toBe(false); expect(isAt({ page: 2 }, 'page2/field1@1,2,3,4')).toBe(true); expect(isAt({ page: 2 }, null)).toBe(false); });
  it('names every kind of place', () => { for (const [at, en] of PLACES) expect(placeName(at), at).toBe(en); expect(['p12/deleted1', 'body/p3/deleted2', 'Bayaran!G4/comment1', 'page2/p4/deleted1@72,90,520,130', 'body/p3/hidden1', 'settings', 'code2'].map(placeName)).toEqual(['Paragraph 12, text taken out', 'Paragraph 3, text taken out', 'Bayaran G4, comment', 'Page 2, text taken out', 'Paragraph 3, hidden text', 'Settings of the file', 'Block of code 2']); });
});
it('names what is hidden', () => {
  expect(tell(w('hidden_content', { places: ['sheet3', 'sheet3/rows4-9', 'sheet12/columns2', 'sheet1/rows7', 'slide7', 'Bribes!B7'] })).what).toBe('Parts of this file are hidden when it is opened: sheet 3; sheet 3, rows 4 to 9; sheet 12, column B; sheet 1, row 7; slide 7. They were read, and are in this text.');
  expect(tell(w('hidden_content', { places: ['sheet1/columns26-28'] })).what).toContain('columns Z to AB'); expect(tell(w('hidden_content', {})).what).toMatch(/^Parts of this file are hidden when it is opened\. /);
  expect(tell(w('hidden_content', { places: Array.from({ length: 30 }, (_, i) => 'slide' + (i + 1)) })).what).toContain('slide 8 and 22 more.'); expect(spots(w('hidden_content', { places: ['sheet3', 'slide7', 'slide71/rows1'] }))).toEqual([{ slide: 7 }]);
});
it('asks to compare what it does not decide', () => {
  expect(tell(w('marks_not_decided', { count: 3, pages: [2, 4] })).what).toBe('There are boxes or marks on pages 2 and 4, in 3 places. Echoes does not decide whether something is ticked, crossed out or circled.'); expect(spots(w('marks_not_decided', { count: 1, pages: [2] }))).toEqual([{ page: 2 }]);
  expect(tell(w('tables_unsure', { pages: [2] })).what).toBe('A table on page 2 could not be read with certainty. A figure there may stand in the wrong column.'); expect(spots(w('tables_unsure', { pages: [2] }))).toEqual([{ page: 2 }]);
  expect(tell(w('table_continues', { pages: [2, 3] })).what).toBe('A table goes on over pages 2 and 3, where its column names are not printed again.'); expect(spots(w('table_continues', { pages: [3] }))).toEqual([{ page: 3 }]);
  expect(tell(w('looks_not_decided', { count: 1, paragraphs: [7] })).what).toContain('in 1 place: paragraph 7. A browser'); expect(tell(w('looks_not_decided', { count: 2 })).what).toContain('in 2 places. They can be about any part of the file. A browser');
  expect(tell(w('formulas_not_judged', { count: 2, places: ['sheet1/rows2-3'] })).what).toBe('2 formulas compare cells in a way that Echoes cannot follow, so their results can change through the translation: sheet 1, rows 2 to 3.');
  expect(tell(w('cells_not_decided', { count: 8, places: ['sheet1/rows2-9'] })).what).toBe('Colours, rules or number formats in this workbook can hide 8 cells, strike them out or show them with other words: sheet 1, rows 2 to 9.');
  expect(tell(w('cell_colours_not_read', { count: 8, places: ['sheet1/rows2-9'] })).what).toBe('8 cells have bars, signs or a scale of colours, which are not shown here: sheet 1, rows 2 to 9.');
  expect(tell(w('lines_not_translated', { count: 1, lines: [5] })).what).toMatch(/^1 passage is left in the source language/); expect(spots(w('lines_not_translated', { count: 1, lines: [5] }))).toEqual([{ line: 5 }]);
  expect(tell(w('ticks_to_compare', { count: 2, lines: [3, 4] })).what).toBe('2 passages of the translated file have several answers beside boxes.'); expect(spots(w('ticks_to_compare', { count: 1, lines: [3] }))).toEqual([{ line: 3 }]);
});
it('warns of words that a model may have made up', () => { const x = w('faint_words_unsure', { ranges: [[5000, 9000], [20_000, 26_000]] }); expect(tell(x).what).toMatch(/very faint in 2 places.*make up words/); expect(tell(x).todo).toMatch(/Listen/); expect(spots(x)).toEqual([{ ms: 5000 }, { ms: 20_000 }]); });
it('leads to the lines with other numbers', () => { for (const code of ['numbers_differ', 'corrections_not_written', 'corrections_outdated']) expect(spots(w(code, { count: 2, lines: [2, 14] }))).toEqual([{ line: 2 }, { line: 14 }]); expect(spots(w('numbers_differ', { count: 1 }))).toEqual([]); });
it('counts tracked changes', () => { expect(tell(w('tracked_changes', { count: 1 })).what).toMatch(/holds 1 tracked change that was/); expect(tell(w('tracked_changes', { count: 5 })).what).toMatch(/holds 5 tracked changes that were/); expect(spots(w('sound_without_words', { ranges: [[4000, 9000]] }))).toEqual([{ ms: 4000 }]); });
it('finds the places to look', () => {
  expect(spots(w('media_incomplete', { expected_ms: 9, decoded_ms: 5 }))).toEqual([{ ms: 5 }]); expect(spots(w('second_model_heard_more', { ranges: [[10, 20], [30, 40]] }))).toEqual([{ ms: 10 }, { ms: 30 }]);
  expect(spots(w('join_uncertain', { at_ms: [7] }))).toEqual([{ ms: 7 }]); expect(spots(w('page_images_not_read', { pages: [2] }))).toEqual([{ page: 2 }]); expect(spots(w('encoding_guessed', { charset: 'x' }))).toEqual([]);
});
it('only serious ones without an acknowledgement are open', () => {
  const x = { serious: true, acknowledged_at: null } as SourceWarning; expect(isOpen(x)).toBe(true); expect(isOpen({ ...x, serious: false })).toBe(false); expect(isOpen({ ...x, acknowledged_at: '2026-01-01T00:00:00Z' })).toBe(false);
});
describe('in Malay', () => {
  const english = new Map([...SERIOUS, ...MINOR, 'brand_new'].map((c) => [c, [tell(w(c)).what, tell(w(c)).todo, warningName(c)]]));
  beforeAll(() => { vi.stubGlobal('localStorage', { getItem: () => 'ms' }); vi.stubGlobal('navigator', { language: 'en' }); renderToStaticMarkup(createElement(LangProvider, null, null)); });
  it('has its own words for every code', () => { for (const [c, en] of english) { const x = tell(w(c)); expect(x.what, c).not.toBe(en[0]); if (en[1]) expect(x.todo, c).not.toBe(en[1]); if (c !== 'brand_new') expect(warningName(c), c).not.toBe(en[2]); } });
  it('names every kind of place', () => { for (const [at, , ms] of PLACES) expect(placeName(at), at).toBe(ms); });
  it('says how much could be read', () => expect(tell(w('media_incomplete', { expected_ms: 120_000, decoded_ms: 74_000 })).what).toBe('Rakaman ini nampaknya rosak. Hanya 1 min 14 s daripada 2 min 0 s dapat dibaca.'));
});
