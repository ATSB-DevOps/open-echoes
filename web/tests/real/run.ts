/**
 * The app against the real server, in the container test stack (deploy/test). Real people, each at their own device, work through
 * one case from the first start to the evidence pack. Google and the mail service are stand-ins inside the stack.
 *
 *   npm run test:real                       needs a stack that was never set up
 *   npm run test:real -- --fresh            empties the test stack first (only the compose project echoes-test)
 *   npm run test:real -- --join             joins a stack that deploy/test/smoke.py has filled: a department, people and a case of its own, and
 *                                           nothing that was there before is changed
 *   npm run test:real -- --from=statement   carries on with what an earlier run left, --only=search runs one step
 *
 * Another copy: ECHOES_REAL_URL, ECHOES_REAL_MAIL, ECHOES_REAL_FOLDER, and ECHOES_REAL_STACK, the name of its compose project.
 */
import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { launch, SHOTS, type Look } from '../browser/lib.ts';
import { BASE, Person, setTag, type Who } from './people.ts';
import { STEPS, setDepartment } from './steps.ts';
import type { Stage, Known } from './steps.ts';
import { speech } from './things.ts';

process.env.NODE_TLS_REJECT_UNAUTHORIZED = '0'; // the certificate of the test stack is its own
process.removeAllListeners('warning'); process.on('warning', () => {});
const args = process.argv.slice(2), value = (n: string) => args.find((a) => a.startsWith('--' + n + '='))?.split('=')[1];
const root = new URL('../../..', import.meta.url).pathname, folder = process.env.ECHOES_REAL_FOLDER ?? '/tmp/echoes-web-real', known = folder + '/known.json';
const from = value('from'), only = value('only'), names = STEPS.map((s) => s.name);
for (const n of [from, only]) if (n && !names.includes(n)) { console.log('There is no step ' + n + '. The steps are: ' + names.join(', ')); process.exit(2); }

if (args.includes('--fresh') && args.includes('--join')) { console.log('--fresh empties the stack, --join keeps what is there. Choose one.'); process.exit(2); }
if (args.includes('--fresh') && process.env.ECHOES_REAL_URL) { console.log('--fresh is only for echoes-test at its own address.'); process.exit(2); }
if (args.includes('--fresh')) {
  const run = (cmd: string, a: string[], env = {}) => execFileSync(cmd, a, { cwd: root, env: { ...process.env, ...env }, stdio: 'ignore' });
  const compose = ['compose', '-p', 'echoes-test', '--env-file', 'deploy/test/test.env', '-f', 'compose.yaml', '-f', 'deploy/test/compose.test.yaml'];
  run('docker', [...compose, 'down', '-v']);
  run('deploy/init.sh', ['localhost'], { ECHOES_SECRETS_DIR: 'secrets-test', ECHOES_HEADS_FOLDER: 'secrets-test/heads' });
  run('docker', [...compose, 'up', '-d', '--no-build', '--wait']);
}
if (!from && !only) {
  rmSync(folder, { recursive: true, force: true });
  const status = await (await fetch(BASE + '/api/v1/status')).json() as { setup_required?: boolean };
  if (args.includes('--join') === !!status.setup_required) { console.log(status.setup_required ? 'There is nothing to join: the test stack was never set up.' : 'The test stack is already set up. Run again with --join to work beside what is there, with --fresh to empty it, or with --from=<step>.'); process.exit(2); }
}
mkdirSync(folder, { recursive: true, mode: 0o700 });
const browser = await launch(speech(folder));
const here = new Map<Who, Person>();
const stage: Stage = {
  browser, root, folder, shots: SHOTS,
  known: (existsSync(known) ? JSON.parse(readFileSync(known, 'utf8')) : {}) as Known,
  async at(who, look = {}) {
    const full: Look = { width: 1440, lang: 'en', theme: 'light', ...look }, was = here.get(who);
    if (was && JSON.stringify(was.look) === JSON.stringify(full)) return was;
    if (was) { await was.keep(); stage.found.push(...was.problems); await was.close(); }
    const p = await new Person(who, full, folder).arrive();
    here.set(who, p);
    return p;
  },
  found: [], notes: [],
};
if (args.includes('--join') && !stage.known.tag) stage.known.tag = 'w' + new Date().toISOString().slice(5, 19).replace(/\D/g, '');
if (stage.known.tag) { setTag(stage.known.tag); setDepartment('Web test ' + stage.known.tag); }
let failed = 0, passed = 0;
for (const s of STEPS.slice(from ? names.indexOf(from) : 0).filter((x) => (only ? x.name === only : x.name !== (stage.known.tag ? 'setup' : 'join')))) {
  const began = Date.now(), bad: string[] = [];
  try { await s.run(stage); } catch (e) {
    bad.push(e instanceof Error ? e.stack ?? e.message : String(e));
    for (const [who, p] of here) await p.shot('real-failed-' + s.name + '-' + who, false).catch(() => {});
  }
  for (const [who, p] of here) { await p.keep(); bad.push(...p.problems.splice(0).map((x) => who + ': ' + x)); }
  bad.push(...stage.found.splice(0));
  writeFileSync(known, JSON.stringify(stage.known));
  console.log((bad.length ? 'FAIL ' : 'ok   ') + s.name + ' (' + (Date.now() - began) + ' ms): ' + s.about);
  for (const n of stage.notes.splice(0)) console.log('     ' + n);
  for (const b of new Set(bad)) console.log('     ' + b.replaceAll('\n', '\n     '));
  if (bad.length) failed++; else passed++;
  if (bad.length && args.includes('--stop')) break;
}
await browser.close();
console.log(passed + ' passed, ' + failed + ' failed. Pictures are in ' + SHOTS);
process.exitCode = failed ? 1 : 0;
