import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { beforeAll, describe, expect, it, vi } from 'vitest';
import { ApiError, parseError } from '../../src/lib/api';
import { IN_MALAY } from '../../src/lib/errors';
import { errorText, fieldLabel, problemText, sentBackText, statementState } from '../../src/lib/format';
import { LangProvider } from '../../src/lib/i18n';

const e = (code: string, message = 'The words of the server.') => new ApiError(409, code, message);
const unsigned = () => parseError(409, '{"error":{"code":"signatures_missing","message":"x","signers":["interpreter","officer","<b>"]}}');
it('names exactly those whose signatures are missing', () => { expect(unsigned().signers).toEqual(['interpreter', 'officer']); expect(errorText(unsigned())).toBe('It cannot be locked yet. Still to sign: interpreter, officer.'); });
it('says why a version was sent back, and whom it concerns', () => {
  expect(sentBackText({ code: 'signer_refused', signer: 'witness' })).toBe('The witness did not want to sign, or took the signature back.'); expect(sentBackText({ code: 'signature_invalid', signer: 'interpreter' })).toBe('The signature of the interpreter was not valid.'); expect(sentBackText({ code: null, signer: null })).toBe('Sent back for changes.');
});
it('puts only the labels that are ours into the language of the page', () => { expect(fieldLabel('Rujukan kes')).toEqual({ text: 'Case reference', ours: true }); expect(fieldLabel('Badge of the officer')).toEqual({ text: 'Badge of the officer', ours: false }); });
it('says why a signature was refused', () => { expect(errorText(e('handover_needed'))).toMatch(/only after the device has been handed over/); expect(errorText(e('already_signed'))).toMatch(/already been given/); expect(errorText(e('signer_not_needed'))).toBe('This version was read back without an interpreter, so the interpreter does not sign it.'); });
it('says in which records a pack differs from the log', () => {
  const s = '11111111-1111-4111-8111-111111111111', x = problemText({ code: 'record_differs', message: 'No pack can be made until this is looked into. The acknowledgement of the warning media_damaged is not the one that the audit log names. The read-backs of the statement ' + s + ' are not the ones that the audit log names. Something newer.' })!;
  expect(x).toBe('No pack can be made until this is looked into. The acknowledgement of the warning "Damaged sound" is not the one that the audit log names. The read-backs of the statement ' + s + ' are not the ones that the audit log names. Something newer.');
});
it('tells what the server names one by one, also the two halves of "missing"', () => {
  const id = '22222222-2222-4222-8222-222222222222', x = problemText({ code: 'record_differs', message: 'The records of this item contradict the audit log. The record of the item is not what the audit log says it was after its last change. Pass 2 of the transcript with its revisions was changed between two entries of the audit log. The model call ' + id + ' is missing. The audit log names it. The original file is not the one that the record of the item names.' })!;
  expect(x).toBe('The records of this item contradict the audit log. The record of the item is not what the audit log says it was after its last change. Pass 2 of the transcript with its revisions was changed between two entries of the audit log. The model call ' + id + ' is missing. The audit log names it. The original file is not the one that the record of the item names.');
});
it('says why a signature or an old translation was refused', () => { for (const c of ['signature_not_visible', 'signature_unreadable', 'rendition_stale', 'earlier_transcript']) expect(errorText(e(c)), c).not.toBe('The words of the server.'); });
it('says how far a statement in a list is', () => {
  const s = (status: 'signed' | 'locked' | 'read_back', done?: number, all?: number) => statementState({ status, ...(done === undefined ? {} : { signatures_done: done, signatures_needed: all! }) });
  expect(s('signed', 1, 2)).toBe('1 of 2 signed'); expect(s('signed', 2, 2)).toBe('Signed'); expect(s('signed')).toBe('Signed'); expect(s('read_back', 0, 3)).toBe('Read back'); expect(s('locked', 2, 3)).toBe('Locked, 2 of 3 signed');
});
it('shows the words of the server in English', () => { expect(errorText(e('last_admin'))).toBe('The words of the server.'); expect(errorText(e('forbidden'))).toBe('The words of the server.'); });
const more = 'signer_not_needed report_removed run_it_yourself handed_over open_marks reason_required revision_conflict version_conflict rate_limited invalid_code held_elsewhere recording_gone still_recording copy_kept'.split(' ');
it('has its own words where the server sends none', () => { for (const c of more.slice(-4)) expect(errorText(e(c, '')), c).not.toMatch(/could not do this/); });
describe('in Malay', () => {
  it('has words for the codes of handover, certificates and recordings', () => { for (const c of more) expect(errorText(e(c)), c).not.toBe('The words of the server.'); });
  beforeAll(() => { vi.stubGlobal('localStorage', { getItem: () => 'ms' }); vi.stubGlobal('navigator', { language: 'en' }); renderToStaticMarkup(createElement(LangProvider, null, null)); });
  it('has its own words for the codes of the server', () => { for (const [code, ms] of Object.entries(IN_MALAY)) expect(errorText(e(code)), code).toBe(ms); });
  it('says in Malay why any job of the worker or the model failed', () => { for (const code of 'result_refused worker_storage model_busy model_unavailable model_error model_key_refused model_billing model_refused model_empty model_output_invalid invalid_citations file_too_complex file_too_large xml_refused rendition_stale earlier_transcript'.split(' ')) expect(problemText({ code, message: 'The words of the server.' }), code).not.toBe('The words of the server.'); });
  it('names those who have not signed', () => expect(errorText(unsigned())).toBe('Ia belum boleh dikunci. Belum menandatangani: jurubahasa, pegawai.'));
  it('says something general when the role does not allow it', () => expect(errorText(e('forbidden'))).toBe('Peranan anda tidak membenarkan tindakan ini.'));
  it('keeps the words of the server for a code it does not know', () => expect(errorText(e('brand_new'))).toBe('The words of the server.'));
});
