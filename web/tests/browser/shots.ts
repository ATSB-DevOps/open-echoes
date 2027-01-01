// Pictures for the README, taken from the stand-in server, so that everything in them is invented. From web/: npm run screenshots
import { I } from '../../mock/data.ts';
import { SHOTS, start, stop, Visit } from './lib.ts';

const PAGES: [name: string, path: string][] = [
  ['my-work', '/'],
  ['transcript', '/items/' + I.interview],
  ['evidence', '/items/' + I.interview + '?tab=evidence'],
  ['add', '/add'],
  ['dashboard', '/dashboard'],
];
await start();
try {
  const v = await new Visit({ width: 1440, lang: 'en', theme: 'light' }).open();
  await v.signIn();
  for (const [name, path] of PAGES) { await v.go(path); await v.page.waitForTimeout(600); await v.shot(name, false); }
  await v.close();
} finally { await stop(); }
console.log('Pictures are in ' + SHOTS);
