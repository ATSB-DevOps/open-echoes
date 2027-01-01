import { readFileSync } from 'node:fs';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { beforeAll, describe, expect, it, vi } from 'vitest';
import { LangProvider } from '../../src/lib/i18n';
import { chainProblem, packCheck, packResult, recordsCheck, resultOf } from '../../src/lib/pack';
import type { Job } from '../../src/lib/types';

const good = { valid: true, problem: null, broken_at: null }, at = '2026-12-26T11:00:00Z';
const pack = packCheck, made = recordsCheck, zip = { kind: 'export', status: 'done', result: { name: 'interview-evidence.zip', size: 1, sha256: '' } } as const;
const PROBLEMS = ['entry_changed', 'shortened', 'no_checkpoint', 'checkpoint_missing', 'not_checked', 'something_new'];

describe('the answer about a pack', () => {
  // The same cases as for verify.py and VERIFY.html.
  const { cases } = JSON.parse(readFileSync(new URL('../../../crates/api/tests/pack_checks.json', import.meta.url), 'utf8')) as { cases: { name: string; audit_check: unknown; record_check: unknown; verdict: string; web: string }[] };
  const said = (c: { audit_check: unknown; record_check: unknown }) => ({ ...(c.audit_check === 'absent' ? {} : { audit_check: c.audit_check }), ...(c.record_check === 'absent' ? {} : { record_check: c.record_check }) });
  it.each(cases)('$name: $web', (c) => expect(packResult({ ...zip, ...said(c) })?.is).toBe(c.web));
  it('is tried with every answer there is, and passes only what the checkers confirm', () => { expect(new Set(cases.map((c) => c.web))).toEqual(new Set(['passed', 'incomplete', 'contradicted', 'failed', 'unreadable'])); for (const c of cases) expect(c.web === 'passed', c.name).toBe(c.verdict === 'confirmed'); });
  it('takes null from the API for what the pack does not say', () => {
    const job = (audit_check: unknown, record_check: unknown) => resultOf({ ...zip, audit_check, record_check } as unknown as Job)?.is, a = { checked_at: at, department: good, platform: good }, r = { seq: 9, problems: [], not_checked: [] };
    expect(job(a, r)).toBe('passed'); expect(job(null, null)).toBe('incomplete'); expect(job(a, null)).toBe('incomplete'); expect(job(null, r)).toBe('incomplete'); expect(job(a, {})).toBe('unreadable');
  });
  it('says nothing about other files, and nothing before the pack is there', () => { expect(packResult({ ...zip, result: { ...zip.result, name: 'interview.docx' } })).toBeNull(); expect(packResult({ kind: 'export', status: 'running', result: null })).toBeNull(); expect(packResult({ kind: 'report', status: 'done', result: zip.result })).toBeNull(); });
});
it('passes only when both logs did', () => {
  expect(pack({ checked_at: at, department: good, platform: good })).toEqual({ is: 'passed' }); expect(pack(undefined)).toEqual({ is: 'unsaid' }); expect(pack(null)).toEqual({ is: 'unreadable' });
  const bad = { valid: false, problem: 'entry_changed', broken_at: 4 };
  expect(pack({ checked_at: at, department: bad, platform: good })).toEqual({ is: 'failed', checked_at: at, failures: [{ log: 'department', problem: 'entry_changed', broken_at: 4 }] });
  expect(pack({ checked_at: at, department: bad, platform: { valid: false, problem: 'not_checked', broken_at: null } })).toMatchObject({ is: 'failed', failures: [{ log: 'department' }, { log: 'platform', problem: 'not_checked' }] });
  expect(pack({ checked_at: at, department: good, platform: { valid: false, problem: 'something_new', broken_at: null } })).toMatchObject({ is: 'failed' });
});
it('never takes a wrong form for a pass', () => {
  const d = { checked_at: at, department: good, platform: good };
  for (const x of [{}, [], true, 'valid', 1, { ...d, checked_at: undefined }, { ...d, checked_at: 'soon' }, { ...d, platform: undefined }, { ...d, department: null }, { ...d, department: { ...good, valid: 'true' } }, { ...d, department: { ...good, valid: 1 } }, { ...d, platform: { valid: true } },
    { ...d, platform: { ...good, problem: 'shortened' } }, { ...d, platform: { ...good, broken_at: 3 } }, { ...d, platform: { valid: false, problem: null, broken_at: null } }, { ...d, platform: { valid: false, problem: 'entry_changed', broken_at: '4' } }]) expect(pack(x), JSON.stringify(x)).toEqual({ is: 'unreadable' });
});
it('does not take a time that does not exist', () => {
  const when = (checked_at: string) => pack({ checked_at, department: good, platform: good }).is;
  for (const x of ['2026-02-30T00:00:00Z', '2026-02-29T00:00:00Z', '2026-04-31T10:00:00+08:00', '2026-13-01T00:00:00Z', '2026-12-26T24:00:00Z', '2026-12-26T10:60:00Z', '2026-12-26T10:00:00+99:00', '2026-12-26T00:30:00+08:00', '2026-12-26T11:00:00.1234567890Z', '2026-12-26', '2026-12-26T10:00:00', '26 Dec 2026', '']) expect(when(x), x).toBe('unreadable');
  for (const x of [at, '2028-02-29T23:59:59Z', '2026-12-26T11:00:00.123Z', '2026-12-26T11:00:00.123456789Z']) expect(when(x), x).toBe('passed');
});
it('does not pass over a member that it does not know', () => {
  const d = { checked_at: at, department: good, platform: good }, bad = { valid: false, problem: 'shortened', broken_at: null };
  for (const x of [{ ...d, archive: bad }, { ...d, archive: good }, { ...d, note: null }, { ...d, department: { ...good, warning: 'x' } }, { ...d, platform: { ...bad, more: 1 } }]) expect(pack(x), JSON.stringify(x)).toEqual({ is: 'unreadable' });
});
describe('the comparison of the records with the log', () => {
  it('passes only when nothing differs and nothing was left out', () => {
    expect(made({ seq: 9, problems: [], not_checked: [] })).toEqual({ is: 'agree' });
    expect(made({ seq: 9, problems: [], not_checked: ['certificates'] })).toEqual({ is: 'partly', not_checked: ['certificates'] });
    expect(made({ seq: 9, problems: ['The record of the item is not in the audit log.'], not_checked: ['certificates'] })).toEqual({ is: 'contradict', problems: ['The record of the item is not in the audit log.'], not_checked: ['certificates'] });
  });
  it('tells what is not there from what has a wrong form', () => { expect(made(undefined)).toEqual({ is: 'unsaid' }); expect(made(null)).toEqual({ is: 'unreadable' }); });
  it('never takes a wrong form for a pass', () => {
    const d = { seq: 9, problems: [], not_checked: [] };
    for (const x of [{}, [], true, 'ok', { ...d, seq: undefined }, { ...d, seq: '9' }, { ...d, seq: -1 }, { ...d, seq: 1.5 }, { ...d, problems: undefined }, { ...d, problems: null }, { ...d, problems: 'none' }, { ...d, problems: [''] }, { ...d, problems: [1] }, { ...d, not_checked: undefined }, { ...d, not_checked: [null] }, { ...d, more: 1 }]) expect(made(x), JSON.stringify(x)).toEqual({ is: 'unreadable' });
  });
});
it('has words for every problem, and neutral ones for a new one', () => {
  expect(new Set(PROBLEMS.map((p) => chainProblem(p, null))).size).toBe(PROBLEMS.length);
  expect(chainProblem('not_checked', null)).toBe('The check could not be done. That is not a pass.'); expect(chainProblem('something_new', null)).toBe('The check found a problem.'); expect(chainProblem('something_new', 7)).toBe('The check found a problem at entry 7.');
});
describe('in Malay', () => {
  beforeAll(() => { vi.stubGlobal('localStorage', { getItem: () => 'ms' }); vi.stubGlobal('navigator', { language: 'en' }); renderToStaticMarkup(createElement(LangProvider, null, null)); });
  it('has words for every problem too', () => { expect(new Set(PROBLEMS.map((p) => chainProblem(p, null))).size).toBe(PROBLEMS.length); expect(chainProblem('not_checked', null)).toBe('Semakan tidak dapat dibuat. Ini tidak bermakna log itu lulus.'); expect(chainProblem('something_new', null)).toBe('Semakan menemui masalah.'); });
});
