import { say } from './i18n';
import type { Job } from './types';

interface Failure { log: 'department' | 'platform'; problem: string; broken_at: number | null }
/** Whether the audit logs passed their check when a pack was made. */
export type PackCheck = { is: 'passed' } | { is: 'unsaid' } | { is: 'unreadable' } | { is: 'failed'; checked_at: string; failures: Failure[] };

const isObject = (x: unknown): x is Record<string, unknown> => typeof x === 'object' && x !== null && !Array.isArray(x);
/** Exactly these members. One more could be a log that failed and that this page knows nothing about. */
const only = (x: Record<string, unknown>, ...names: string[]) => Object.keys(x).length === names.length && names.every((n) => Object.hasOwn(x, n));
/** A time that exists. Date alone would quietly turn 30 February into 2 March. */
function isTime(x: unknown): x is string {
  const m = typeof x === 'string' ? /^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d)(?:\.\d{1,9})?Z$/.exec(x) : null;
  if (!m || Number.isNaN(Date.parse(x as string))) return false;
  const plain = new Date(m[1] + 'Z');
  return !Number.isNaN(plain.getTime()) && plain.toISOString().slice(0, 19) === m[1];
}
function chain(x: unknown): { valid: boolean; problem: string | null; broken_at: number | null } | null {
  if (!isObject(x) || !only(x, 'valid', 'problem', 'broken_at') || typeof x.valid !== 'boolean') return null;
  const { valid, problem, broken_at } = x;
  if (broken_at !== null && !(typeof broken_at === 'number' && Number.isSafeInteger(broken_at) && broken_at >= 0)) return null;
  // One that passed has no problem, and one that did not says which.
  if (valid ? problem !== null || broken_at !== null : typeof problem !== 'string' || !problem) return null;
  return { valid, problem: problem as string | null, broken_at };
}
/** What audit_check says. undefined: it is not there. Nothing is taken for granted about the form, because a mistake here would look like a pass. */
export function packCheck(found: unknown): PackCheck {
  if (found === undefined) return { is: 'unsaid' };
  if (!isObject(found) || !only(found, 'checked_at', 'department', 'platform') || !isTime(found.checked_at)) return { is: 'unreadable' };
  const department = chain(found.department), platform = chain(found.platform);
  if (!department || !platform) return { is: 'unreadable' };
  const failures = ([['department', department], ['platform', platform]] as const).flatMap(([log, c]) => (c.valid ? [] : [{ log, problem: c.problem!, broken_at: c.broken_at }]));
  return failures.length ? { is: 'failed', checked_at: found.checked_at, failures } : { is: 'passed' };
}

/** Whether the records in a pack agree with the audit log. "partly" says of what nothing could be compared. */
export type RecordsCheck = { is: 'agree' } | { is: 'unsaid' } | { is: 'unreadable' } | { is: 'partly'; not_checked: string[] } | { is: 'contradict'; problems: string[]; not_checked: string[] };
const sentences = (x: unknown): x is string[] => Array.isArray(x) && x.every((s) => typeof s === 'string' && !!s.trim());
/** As packCheck, for record_check: the comparison with the log. */
export function recordsCheck(found: unknown): RecordsCheck {
  if (found === undefined) return { is: 'unsaid' };
  if (!isObject(found) || !only(found, 'seq', 'problems', 'not_checked')) return { is: 'unreadable' };
  const { seq, problems, not_checked } = found;
  if (!(typeof seq === 'number' && Number.isSafeInteger(seq) && seq >= 0) || !sentences(problems) || !sentences(not_checked)) return { is: 'unreadable' };
  return problems.length ? { is: 'contradict', problems, not_checked } : not_checked.length ? { is: 'partly', not_checked } : { is: 'agree' };
}

/** Only "passed" may look like a pass. */
export type PackState = 'passed' | 'incomplete' | 'contradicted' | 'failed' | 'unreadable';
export interface PackResult { is: PackState; logs: PackCheck; records: RecordsCheck }
/** The same answer as the checkers give, in the same order: crates/api/tests/pack_checks.json holds the cases for all three. Null when the job is not a finished evidence pack. */
export function packResult(job: Pick<Job, 'kind' | 'status' | 'result'> & { audit_check?: unknown; record_check?: unknown }): PackResult | null {
  const said = job.audit_check !== undefined || job.record_check !== undefined;
  if (job.kind !== 'export' || job.status !== 'done' || (!said && !job.result?.name.toLowerCase().endsWith('.zip'))) return null;
  const logs = packCheck(job.audit_check), records = recordsCheck(job.record_check);
  const is = logs.is === 'unreadable' || records.is === 'unreadable' ? 'unreadable' : logs.is === 'failed' ? 'failed' : records.is === 'contradict' ? 'contradicted' : logs.is === 'passed' && records.is === 'agree' ? 'passed' : 'incomplete';
  return { is, logs, records };
}
/** For a job from the API. It sends null for what a pack does not say, where the pack itself has no such member. */
export const resultOf = (job: Job) => packResult({ ...job, audit_check: job.audit_check ?? undefined, record_check: job.record_check ?? undefined });

/** What is wrong with an audit log, in words. */
export function chainProblem(problem: string | null, broken_at: number | null): string {
  switch (problem) {
    case 'shortened': return say('Entries are missing from the end.', 'Catatan di hujung log telah hilang.');
    case 'no_checkpoint': return say('The log of the whole system has not been signed for over an hour, so a missing end would not show.', 'Log seluruh sistem belum ditandatangani melebihi sejam, jadi kehilangan di hujung tidak akan dikesan.');
    case 'checkpoint_missing': return say('A signed checkpoint is missing.', 'Satu titik semak bertandatangan telah hilang.');
    case 'not_checked': return say('The check could not be done. That is not a pass.', 'Semakan tidak dapat dibuat. Ini tidak bermakna log itu lulus.');
    case 'entry_changed': case null: return broken_at === null ? say('The chain is broken.', 'Rantaian terputus.') : say('An entry was changed: the chain breaks at entry ' + broken_at + '.', 'Satu catatan telah diubah: rantaian terputus pada catatan ' + broken_at + '.');
    default: return say('The check found a problem', 'Semakan menemui masalah') + (broken_at === null ? '' : say(' at entry ' + broken_at, ' pada catatan ' + broken_at)) + '.';
  }
}
