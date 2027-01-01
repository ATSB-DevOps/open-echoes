import { D, I, U, W } from '../../mock/data.ts';
import { AGREED } from './agreed.ts';
import { AUDIT } from './audit.ts';
import { FINDINGS } from './findings.ts';
import { RECORDING } from './recording.ts';
import { INTERRUPTED } from './interrupted.ts';
import { SPEAKERS } from './speakers.ts';
import { TRACES } from './traces.ts';
import { FINAL } from './final.ts';
import { REPAIRS } from './repairs.ts';
import { REPLACED } from './replaced.ts';
import { BATCHES } from './batches.ts';
import { DOCS } from './docs.ts';
import { SEEN } from './seen.ts';
import { ENDURANCE } from './endurance.ts';
import { BASE, control, need, until, Visit } from './lib.ts';
import { bytes, certifyMarked, code, drawOn, flow, gone, lit, now, PASSWORD, prove, readChange, signAs, state, takeBack, text, type Flow } from './steps.ts';
const wordless = flow('picture without words', async (v) => {
  const path = '/items/' + I.doc;
  await v.page.route('**' + path + '/segments*', async (route) => {
    await route.fulfill({ json: { items: [], transcript_version: 1, open_marks: 0 } });
  });
  await v.go(path);
  await text(v.page, v.t('Check the original file and open Pictures.', 'Semak fail asal dan buka Gambar.')).waitFor();
  await v.check('wordless file');
});
const pictures = flow('picture review', async (v) => {
  await v.go('/items/' + I.doc + '?tab=pictures');
  const p = v.page;
  await p.locator('.picture img').waitFor();
  await v.check('pictures');
  await p.locator('.picture > button').press('Enter');
  await p.locator('dialog img').waitFor(); await p.keyboard.press('Escape');
  await v.button('Correct', 'Betulkan').click();
  await p.locator('dialog textarea[name=description]').fill('A white van.');
  await p.locator('dialog button[type=submit]').click();
  await text(p, 'A white van.').waitFor();
  await v.check('corrected picture');
  await v.button('Reject', 'Tolak').click();
  await p.locator('dialog textarea[name=reason]').fill('Not clear enough.');
  await p.locator('dialog button[type=submit]').click();
  await text(p, v.t('Rejected by Aisyah', 'Ditolak oleh Aisyah')).waitFor();
  await text(p, 'Not clear enough.').waitFor();
  await p.locator('.picture summary').click();
  await p.locator('.picture details').getByText('A blue van.').waitFor();
  await p.locator('.picture summary').click();
  await v.button('Confirm', 'Sahkan huraian').click();
  await p.locator('.picture strong').filter({ hasText: v.t('Checked by', 'Disemak oleh') }).waitFor();
  await p.evaluate(() => { document.documentElement.style.fontSize = '150%'; });
  await v.check('large picture labels');
  await v.button('Describe pictures', 'Huraikan gambar').click();
  await p.locator('dialog').filter({ hasText: '(3)' }).waitFor();
  await p.keyboard.press('Escape');
});


const signIn = flow('signing in with an emailed code', async (v, tag) => {
  const p = v.page;
  v.allowed.push(/40[01] \(/, /410 \(/, /503 \(/);
  await p.goto(BASE + '/items/' + I.interview);
  await p.locator('input[type=email]').waitFor(); await v.check('sign-in');
  await v.field('Email', 'E-mel').fill('aisyah@example.test'); await v.field('Password', 'Kata laluan').fill('wrong'); await p.locator('button[type=submit]').click();
  await p.getByRole('alert').first().waitFor();
  await v.field('Password', 'Kata laluan').fill(PASSWORD); await p.locator('button[type=submit]').click();
  await code(p).waitFor();
  need(await code(p).getAttribute('autocomplete') === 'one-time-code', 'the code field takes the code from the phone');
  need(await p.getByRole('button', { name: /60 s|5\d s/ }).isDisabled(), 'another code can be asked for only after the wait');
  need((await p.locator('main').textContent())!.includes('a*****@example.test'), 'it says where the code went');
  await v.shot(tag + 'code'); await v.check('code');
  await code(p).fill('111111'); await p.getByRole('alert').first().waitFor();
  need(await code(p).inputValue() === '', 'a wrong code is cleared for the next try');
  // A pasted code with a space goes straight through.
  await code(p).focus();
  await p.evaluate(() => { const i = document.querySelector<HTMLInputElement>('input[name=code]')!; Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(i, ' 123 456 '); i.dispatchEvent(new Event('input', { bubbles: true })); });
  await p.locator('h1').filter({ hasText: 'Tan Wei Kiat' }).waitFor();
  // The session ends elsewhere: the page says so and comes back to the same place.
  await control('sign-out-all');
  await v.go('/workspaces');
  await text(p, v.t('Your session ended', 'Sesi anda tamat')).waitFor();
  await control('set', { mailDown: true });
  await v.field('Email', 'E-mel').fill('aisyah@example.test'); await v.field('Password', 'Kata laluan').fill(PASSWORD); await p.locator('button[type=submit]').click();
  await text(p, v.t('Echoes cannot send email right now', 'Echoes tidak dapat menghantar e-mel sekarang')).waitFor();
  await v.shot(tag + 'mail-down');
  // Someone with an authenticator app still gets in while mail is down.
  await v.field('Email', 'E-mel').fill('chong@example.test'); await v.field('Password', 'Kata laluan').fill(PASSWORD); await p.locator('button[type=submit]').click();
  await code(p).fill('123456');
  await p.locator('h1').filter({ hasText: v.t('My work', 'Kerja saya') }).waitFor();
  need(await p.locator('a[href="/add"]').count() === 0, 'a viewer is not offered to add things');
}, { as: null });

const links = flow('invitation, password reset and first set-up', async (v, tag) => {
  const p = v.page;
  v.allowed.push(/40[013] \(/, /410 \(/);
  await p.goto(BASE + '/invite#invite-token');
  const pair = p.locator('input[type=password]');
  await pair.nth(0).fill('short'); await v.check('invite'); await v.shot(tag + 'invite');
  await pair.nth(0).fill('a longer pass phrase'); await pair.nth(1).fill('a longer pass phrase'); await p.locator('button[type=submit]').click();
  await code(p).fill('123456'); await p.locator('h1').filter({ hasText: v.t('My work', 'Kerja saya') }).waitFor();
  need(!p.url().includes('token'), 'the token is not left in the address');
  await v.context.clearCookies();
  await p.goto(BASE + '/forgot'); await p.locator('input[type=email]').fill('devi@example.test'); await p.locator('button[type=submit]').click();
  await text(p, v.t('no link is sent', 'tiada pautan dihantar')).waitFor(); await v.check('forgot');
  await p.goto(BASE + '/reset#reset-token'); await pair.nth(0).fill('another long phrase'); await pair.nth(1).fill('another long phrase'); await p.locator('button[type=submit]').click();
  await p.locator('h1').filter({ hasText: v.t('Password changed', 'Kata laluan telah ditukar') }).waitFor();
  await control('set', { setup: true });
  await p.goto(BASE + '/'); await p.locator('h1').filter({ hasText: v.t('Set up Echoes', 'Sediakan Echoes') }).waitFor(); await v.check('setup'); await v.shot(tag + 'setup');
  await v.field('Setup code', 'Kod pemasangan').fill('setup-token'); await v.field('Organisation', 'Organisasi').fill('Example'); await v.field('Your name', 'Nama anda').fill('Farid'); await v.field('Your email', 'E-mel anda').fill('admin@example.test');
  await pair.nth(0).fill('a longer pass phrase'); await pair.nth(1).fill('a longer pass phrase'); await v.field('First department', 'Jabatan pertama').fill('Enforcement');
  need(await p.locator('button[type=submit]').isDisabled(), 'it has to be said who runs the department'); await p.locator('input[value=no]').check(); await v.check('setup, filled in'); await v.shot(tag + 'setup-filled'); await p.locator('button[type=submit]').click();
  await p.locator('.qr').waitFor(); await v.check('enrol'); await v.shot(tag + 'enrol');
  await code(p).fill('123456'); await p.locator('h1').filter({ hasText: v.t('My work', 'Kerja saya') }).waitFor();
}, { as: null });

const upload = flow('sending a file in parts', async (v, tag) => {
  const p = v.page;
  v.allowed.push(/ERR_EMPTY_RESPONSE|ERR_CONNECTION_RESET|ERR_CONTENT_LENGTH|ERR_FAILED/, /404 \(/);
  const file = { name: 'call.wav', mimeType: 'audio/wav', buffer: bytes(5_400_000) };
  await v.go('/add?workspace=' + W.case);
  await p.locator('input[type=file][accept]').setInputFiles(file);
  await text(p, 'call.wav').waitFor(); await v.check('add, chosen'); await v.shot(tag + 'add-chosen'); await p.locator('input[value=internal]').check();
  await p.locator('details.again summary').click();
  const more = p.locator('.targets select');
  await more.selectOption('fr'); await more.selectOption('zh-Hant');
  await p.locator('.targets .hint').waitFor();
  await p.locator('.targets input:checked').last().click();
  need(await p.locator('.targets input:checked').count() === 1, 'removing one target keeps the other');
  const request = p.waitForRequest((r) => r.method() === 'POST' && r.url().endsWith('/uploads'));
  await control('set', { failUntil: Date.now() + 4000, partDelay: 250, checkMs: 1500 });
  await v.button('Send', 'Hantar').click();
  const body = (await request).postDataJSON() as { options: { translate_to: string[] }; language_hints: string[] };
  need(body.options.translate_to.join() === 'fr' && !body.language_hints.includes('fr'), 'a target is never a speech hint');
  await p.locator('.upload.sending').waitFor();
  await v.shot(tag + 'sending', false);
  const seen: number[] = [];
  await until(async () => { const x = p.locator('.upload progress'); if (await x.count()) seen.push(Number(await x.first().getAttribute('value') ?? 0)); return await p.locator('.upload.waiting').count() > 0; }, 'the broken part leaves it waiting');
  await v.shot(tag + 'waiting', false);
  await p.locator('.upload.checking').waitFor({ timeout: 20_000 });
  await p.locator('.upload.done').waitFor(); await v.shot(tag + 'sent', false);
  const parts = (await state()).parts.map((x) => Number(x.split(':')[1]));
  need(parts.join() === '0,1,2,3,4,5', 'each part arrived once, in order: ' + parts.join());
  await p.locator('.upload.done a').click();
  await p.locator('h1').filter({ hasText: 'call' }).waitFor();
});

const resume = flow('carrying on with a file after the page was closed', async (v, tag) => {
  const p = v.page;
  v.allowed.push(/404 \(/, /ERR_ABORTED/);
  const buffer = bytes(4_300_000), name = 'interview.wav', mimeType = 'audio/wav';
  await v.go('/add?workspace=' + W.case);
  await p.locator('input[type=file][accept]').setInputFiles({ name, mimeType, buffer });
  await p.locator('input[value=internal]').check(); await control('set', { partDelay: 400 });
  await v.button('Send', 'Hantar').click();
  await until(async () => (await state()).parts.length >= 2, 'two parts have arrived');
  p.once('dialog', (d) => void d.accept());
  await p.goto(BASE + '/');
  await v.link('', '').count();
  await text(p, v.t('Sending stopped part-way', 'Penghantaran terhenti separuh jalan')).waitFor();
  await v.check('half-sent file'); await v.shot(tag + 'half-sent');
  const before = (await state()).parts.length;
  const pick = p.locator('.ledger input[type=file]');
  await pick.setInputFiles({ name, mimeType, buffer: bytes(4_300_000, 99) });
  await text(p, v.t('This is not the same file', 'Ini bukan fail yang sama')).waitFor(); await v.shot(tag + 'other-file', false);
  need((await state()).parts.length === before, 'nothing of the wrong file was sent');
  await v.button('Hide', 'Sembunyi').click();
  await pick.setInputFiles({ name, mimeType, buffer });
  await p.locator('.upload.done').waitFor({ timeout: 20_000 });
  const parts = (await state()).parts.map((x) => Number(x.split(':')[1]));
  need(new Set(parts).size === 5 && parts.length <= 6, 'only missing parts were sent: ' + parts.join());
});

const record = flow('recording that survives a closed page', async (v, tag) => {
  const p = v.page;
  await v.go('/add?how=record&workspace=' + W.case);
  await v.button('Start recording', 'Mula merakam').click();
  await p.locator('.rec-dot').waitFor();
  await v.check('recording'); await v.shot(tag + 'recording');
  await v.button('Pause', 'Jeda').click(); await v.button('Carry on', 'Sambung').click();
  await until(async () => /0:0[4-9]/.test(await p.locator('.rec-time').textContent() ?? ''), 'a piece is saved on the device', 15_000);
  // Moving about does not stop it, and a strip says it is still running.
  await v.go('/workspaces'); await text(p, v.t('Go to the recording', 'Pergi ke rakaman')).waitFor(); await v.shot(tag + 'recording-elsewhere', false);
  // The page dies in the middle.
  p.once('dialog', (d) => void d.accept());
  await p.goto('about:blank'); await p.goto(BASE + '/');
  await text(p, v.t('Not sent yet', 'Belum dihantar')).waitFor(); await v.check('recovered'); await v.shot(tag + 'recovered');
  const sealed = await p.evaluate(async () => {
    const names = (await indexedDB.databases()).map((d) => d.name!); let clear = false, pieces = 0;
    for (const n of names) {
      const db = await new Promise<IDBDatabase>((r, x) => { const q = indexedDB.open(n); q.onsuccess = () => r(q.result); q.onerror = () => x(new Error('open')); });
      for (const s of db.objectStoreNames) { const all = await new Promise<unknown[]>((r) => { const q = db.transaction(s).objectStore(s).getAll(); q.onsuccess = () => r(q.result as unknown[]); });
        for (const row of all) for (const x of Object.values(row as object)) { if (x instanceof ArrayBuffer || x instanceof Uint8Array) { pieces++; const b = new Uint8Array(x instanceof Uint8Array ? x : x); if (b[0] === 0x1a && b[1] === 0x45 && b[2] === 0xdf) clear = true; } if (x instanceof CryptoKey && x.extractable) clear = true; if (x instanceof Blob) clear = true; } }
      db.close();
    }
    return { clear, pieces };
  });
  need(sealed.pieces > 0 && !sealed.clear, 'the sound is kept only encrypted: ' + JSON.stringify(sealed));
  await v.link('Send it', 'Hantar').click();
  // Nobody pressed Stop, so it does not pass for a recording that somebody ended.
  await p.locator('form .notice').filter({ hasText: v.t('This recording stopped by itself', 'Rakaman ini terhenti sendiri') }).filter({ hasText: v.t('The page was closed', 'Halaman ditutup') }).waitFor();
  await p.locator('select[required]').selectOption(W.case);
  await v.field('Title', 'Tajuk').fill('Recovered interview'); await p.locator('input[value=internal]').check(); await v.shot(tag + 'recording-send');
  await v.button('Send', 'Hantar').click();
  await p.locator('.upload.done').waitFor({ timeout: 20_000 });
  await v.go('/'); await v.settle();
  need(await p.getByText(v.t('Not sent yet', 'Belum dihantar')).count() === 0, 'the copy on the device is gone once the server has it');
});

const review = flow('checking a transcript', async (v, tag, look) => {
  const p = v.page, wide = look.width >= 960;
  await v.go('/items/' + I.interview);
  await p.locator('.seg').first().waitFor();
  // Playback lights the word that is spoken.
  await v.button('Play', 'Main').click();
  await until(async () => (await now(p)) >= 1, 'the time moves'); const first = await lit(p);
  await until(async () => await lit(p).catch(() => first) !== first, 'the lit word moves on');
  await v.shot(tag + 'playing', false);
  await v.button('Pause', 'Jeda').click();
  // A click on a word plays from it.
  await p.locator('.seg').nth(2).locator('.w').nth(4).click();
  await until(async () => (await now(p)) >= 14, 'it jumped to the word'); await p.waitForTimeout(250);
  need(await p.locator('.seg').nth(2).locator('.w.on').count() === 1, 'the word is lit in that passage');
  if (wide) {
    await p.locator('h1').click();
    const playing = () => p.locator('.play').getAttribute('aria-label').then((x) => x === v.t('Pause', 'Jeda'));
    if (!await playing()) { await p.keyboard.press('Space'); await until(playing, 'Space plays'); }
    await p.keyboard.press('Space'); await until(async () => !await playing(), 'Space pauses');
    const at = await now(p); await p.keyboard.press('j'); need(at - await now(p) >= 2, 'J goes back 3 seconds');
    await p.keyboard.press(']'); need(await p.locator('.speed select').inputValue() === '1.25', '] is faster'); await p.keyboard.press('[');
    await p.keyboard.press('n'); await p.locator('.w.mark').first().waitFor(); need((await p.locator('.w.mark').allTextContents()).join(' ') === 'four hundred', 'N finds the next words to check: ' + (await p.locator('.w.mark').allTextContents()).join(' '));
    await p.keyboard.press('e'); await p.locator('.seg-area').waitFor();
    await v.shot(tag + 'editing', false); await p.evaluate(() => scrollTo(0, 0)); await v.check('editing');
    await p.keyboard.press('Escape'); await gone(p, '.seg-area');
  } else {
    await v.shot(tag + 'phone', false);
    await p.locator('.flag-btn').click(); await p.locator('.w.mark').first().waitFor();
  }
  // Correct a passage.
  const third = p.locator('.seg').nth(2);
  await third.scrollIntoViewIfNeeded(); await third.getByRole('button', { name: v.t('Edit this passage', 'Sunting petikan ini') }).click();
  await p.locator('.seg-area').fill('Nama saya Tan Wei Kiat. Saya akauntan kanan di Seri Bayu Holdings, sejak tahun 2019.');
  await p.keyboard.press('Control+Enter'); await gone(p, '.seg-area');
  need(await third.evaluate((e) => e.classList.contains('edited')), 'edited text looks different from machine text');
  // Two people at once: the second one keeps their words and sees the other's.
  v.allowed.push(/409 \(/);
  await third.getByRole('button', { name: v.t('Edit this passage', 'Sunting petikan ini') }).click();
  await p.evaluate(async (id) => { const list = await (await fetch('/api/v1/items/' + id + '/segments')).json() as { items: { id: string; revision: number }[] }; const g = list.items[2]!; await fetch('/api/v1/segments/' + g.id, { method: 'PATCH', headers: { 'Content-Type': 'application/json', 'X-Echoes': '1' }, body: JSON.stringify({ text: 'Teks daripada orang lain.', expected_revision: g.revision }) }); }, I.interview);
  await p.locator('.seg-area').fill('Teks saya sendiri.'); await v.button('Save passage', 'Simpan petikan').click();
  await text(p, 'Teks daripada orang lain.').waitFor(); await v.shot(tag + 'conflict', false); await v.check('conflict');
  need(await p.locator('.seg-area').inputValue() === 'Teks saya sendiri.', 'my words are kept');
  await v.button('Save mine over it', 'Simpan teks saya').click(); await gone(p, '.seg-area');
  // Accept words that are right.
  const doubt = p.locator('.seg').filter({ has: p.locator('.w.d') }).first(); await doubt.scrollIntoViewIfNeeded(); const flags = await p.locator('.flag-btn .tnum').textContent();
  await doubt.getByRole('button', { name: v.t('Text is right', 'Teks betul') }).click();
  await until(async () => (await p.locator('.flag-btn .tnum').textContent()) !== flags, 'the count goes down');
  // Name a speaker once, everywhere.
  await v.button('Name the speakers', 'Namakan penutur').click();
  await p.locator('dialog input').nth(1).fill('Tan Wei Kiat'); await p.locator('dialog select').nth(1).selectOption('witness'); await v.check('speakers'); await v.shot(tag + 'speakers', false);
  await v.button('Save names', 'Simpan nama').click(); await gone(p, 'dialog[open]');
  need(await p.locator('.seg-who', { hasText: 'Tan Wei Kiat' }).count() > 1, 'the name is on every passage');
  // Where a passage came from.
  await p.locator('.seg').nth(2).getByRole('button', { name: v.t('Where did this come from?', 'Dari mana datangnya ini?') }).click();
  await p.locator('.trace').waitFor(); await p.locator('.trace .diff').first().waitFor(); await v.check('lineage'); await v.shot(tag + 'lineage', false);
  await p.locator('.trace').getByRole('button', { name: v.t('Close', 'Tutup') }).click();
});

const rtl = flow('translation into Urdu', async (v, _tag, look) => {
  const p = v.page;
  await v.go('/items/' + I.interview + '?tab=translation');
  const into = p.locator('main form select');
  const names = await into.locator('optgroup option').allTextContents();
  need(names.length === 31 && names.join() === [...names].sort((a, b) => a.localeCompare(b, look.lang)).join(), 'local language order');
  await into.selectOption('ur');
  await v.button('Translate', 'Terjemah').click();
  const line = p.locator('.line .seg-text[lang=ur][dir=rtl]').first();
  await line.waitFor();
  need(await line.evaluate((e) => getComputedStyle(e).textAlign) === 'right', 'right aligned translation');
  await v.check('Urdu');
});

const translate = flow('translating, summary and facts', async (v, tag) => {
  const p = v.page;
  await v.go('/items/' + I.interview + '?tab=translation');
  const into = p.locator('main form select');
  need(await into.locator('optgroup option').count() === 31, 'all other languages');
  await into.selectOption('ur');
  await text(p, v.t('Have a speaker', 'Minta penutur')).waitFor();
  await into.selectOption('en'); await v.shot(tag + 'translate', false);
  await v.button('Translate', 'Terjemah').click();
  await p.locator('.seg.two').first().waitFor(); await v.check('translation'); await v.shot(tag + 'translation', false);
  await p.locator('.seg.two').first().getByRole('button', { name: v.t('Correct this translation', 'Betulkan terjemahan ini') }).click();
  await v.button('Find in transcript', 'Cari dalam transkrip').click();
  const local = p.locator('.find-bar input');
  await local.fill('investigating');
  await p.locator('.line-edit textarea').fill('Good morning. I am the investigating officer.'); await v.button('Save translation', 'Simpan terjemahan').click();
  await p.locator('.line .rule.edited').waitFor();
  await p.locator('.seg.two').first().locator('.line mark').filter({ hasText: 'investigating' }).waitFor();
  await local.press('Escape'); await gone(p, '.find-bar');
  await p.locator('.seg.two').first().getByRole('button', { name: v.t('Changes to this translation', 'Perubahan pada terjemahan ini') }).click();
  await p.locator('.line-past ins').first().waitFor(); need(await p.locator('.line-past li').count() === 2, 'the wording of the machine and the correction'); await text(p, v.t('Changed by Aisyah Rahman', 'Diubah oleh Aisyah Rahman')).waitFor(); await v.check('line history'); await v.shot(tag + 'line-history', false);
  await v.go('/items/' + I.interview + '?tab=summary'); await p.locator('.item-panel .btn.primary').first().click();
  await p.locator('.points li').first().waitFor();
  await p.locator('.unlinked summary').click(); await p.locator('.unlinked li').first().waitFor(); await v.check('summary'); await v.shot(tag + 'summary', false);
  await p.locator('.unlinked summary').click();
  await p.locator('.points .source').first().click();
  await p.locator('.seg.active').waitFor(); await until(async () => (await now(p)) > 20, 'the source plays'); await v.button('Pause', 'Jeda').click();
  await v.go('/items/' + I.interview + '?tab=facts'); await p.locator('.item-panel .btn.primary').first().click();
  await p.locator('.fact-groups').waitFor(); await p.locator('.alike').first().waitFor(); await v.check('facts'); await v.shot(tag + 'facts', false);
});

const certify = flow('certifying what someone else checked', async (v, tag, look) => {
  const p = v.page;
  await v.go('/items/' + I.interview); await p.locator('.seg').first().waitFor();
  // Someone who made the last edit is told why they cannot certify it.
  const other = await new Visit(look).open(); await other.signIn('aisyah'); await other.go('/items/' + I.interview);
  await p.locator('.seg').first().getByRole('button', { name: v.t('Edit this passage', 'Sunting petikan ini') }).click();
  await p.locator('.seg-area').fill('Selamat pagi. Saya Badrul Hisham, pegawai penyiasat.'); await v.button('Save passage', 'Simpan petikan').click(); await gone(p, '.seg-area');
  need(await v.button('Certify', 'Sahkan').count() === 0, 'an operator is not offered to certify');
  const a = other.page;
  await until(async () => (await a.locator('.seg').first().textContent())!.includes('penyiasat.') && await a.locator('.seg.edited').count() > 0, 'the edit shows for the other person by itself');
  await readChange(other); await certifyMarked(other);
  await a.locator('.seg.certified').first().waitFor(); await other.shot(tag + 'certified', false);
  need(await a.getByRole('button', { name: v.t('Edit this passage', 'Sunting petikan ini') }).count() === 0, 'certified text cannot be edited');
  await p.locator('.seg.certified').first().waitFor();
  v.problems.push(...other.problems); await other.close();
}, { as: 'badrul' });

const statement = flow('a statement from draft to evidence pack', async (v, tag, look) => {
  const p = v.page; v.allowed.push(/ERR_INCOMPLETE_CHUNKED_ENCODING/); // The server closes the event stream when the device is handed over.
  await v.go('/items/' + I.interview + '?tab=statements');
  await v.button('Write the draft', 'Tulis draf').click();
  await p.locator('.block').first().waitFor({ timeout: 15_000 }); await v.settle();
  await v.check('draft'); await v.shot(tag + 'draft');
  await p.locator('.block .source').first().click(); await p.locator('.said').waitFor(); await v.shot(tag + 'draft-source', false);
  await v.button('Send to review', 'Hantar untuk semakan').click();
  await p.locator('.field-error').first().waitFor();
  const fields = p.locator('.sheet-fields input'); await fields.nth(1).fill('850101-14-5555'); await fields.nth(2).fill(v.t('Accountant', 'Akauntan'));
  const answer = p.locator('.block textarea:not(.q)').first(); await answer.fill(await answer.inputValue() + v.t(' I report to the managing director.', ' Saya melapor kepada pengarah urusan.'));
  need(await p.locator('.block').first().locator('.rule.edited').count() === 1, 'a changed answer is no longer shown as the machine\'s');
  await v.button('Send to review', 'Hantar untuk semakan').click();
  await v.button('Read it back to the witness', 'Bacakan kepada saksi').click();
  await p.locator('.read-block').first().waitFor();
  await p.locator('.read-block').nth(1).getByRole('button', { name: v.t('Correct 2', 'Betulkan 2') }).click();
  await p.locator('.read-block textarea').fill(v.t('In the first week of March. The invoice came by email, for RM420,000.', 'Pada minggu pertama bulan Mac. Invois itu dihantar melalui e-mel untuk RM420,000.')); await v.button('Done', 'Selesai').click();
  await p.locator('.read-block .diff ins').first().waitFor();
  await v.page.locator('[data-agree=readback] input').check();
  await v.check('read-back'); await v.shot(tag + 'read-back');
  await v.button('Record the reading', 'Rekodkan bacaan').click();
  await v.button('Hand the device to the witness', 'Serahkan peranti kepada saksi').click();
  await p.locator('.pad canvas').waitFor();
  need(await p.locator('nav:visible').count() === 0, 'the witness sees no menu');
  await p.getByLabel(v.t('Full name', 'Nama penuh')).fill('Tan Wei Kiat');
  need(await v.button('Sign', 'Tandatangan').isDisabled(), 'an empty pad cannot be sent');
  await drawOn(p); await p.locator('form input[type=checkbox]').check(); await v.check('signing'); await v.shot(tag + 'signing');
  await v.button('Sign', 'Tandatangan').click(); await p.locator('.sign-done').waitFor(); await v.shot(tag + 'signed', false);
  await takeBack(v);
  await v.link('Officer signs', 'Pegawai menandatangani').click(); await p.locator('.pad canvas').waitFor();
  // The officer uses a picture of a thumbprint.
  await p.locator('input[value=thumbprint]').check(); const png = await p.evaluate(() => { const c = document.createElement('canvas'); c.width = c.height = 300; const g = c.getContext('2d')!; g.fillStyle = '#fff'; g.fillRect(0, 0, 300, 300); g.strokeStyle = '#223'; g.lineWidth = 5; for (let r = 14; r < 120; r += 13) { g.beginPath(); g.ellipse(150, 150, r * 0.8, r, 0.3, 0.4, 6); g.stroke(); } return c.toDataURL('image/png').split(',')[1]!; });
  await p.locator('form input[type=file]').setInputFiles({ name: 'thumb.png', mimeType: 'image/png', buffer: Buffer.from(png, 'base64') }); await p.locator('.thumb').waitFor();
  await p.locator('form input[type=checkbox]').check(); await v.shot(tag + 'thumbprint'); await v.button('Sign', 'Tandatangan').click(); await p.locator('.signatures img').nth(1).waitFor();
  // Whoever wrote it does not lock it.
  need(await v.button('Lock the statement', 'Kunci pernyataan').count() === 0, 'the writer cannot lock it');
  const boss = await new Visit(look).open(); await boss.signIn('aisyah'); await boss.go(new URL(p.url()).pathname + new URL(p.url()).search);
  await boss.button('Lock the statement', 'Kunci pernyataan').click(); await boss.button('Lock for good', 'Kunci selamanya').click(); await boss.page.locator('.sheet-paper.sealed').waitFor(); v.problems.push(...boss.problems); await boss.close();
  await p.locator('.sheet-paper.sealed').waitFor(); await v.check('locked'); await v.shot(tag + 'locked');
  need(await p.locator('.signatures img').count() === 2, 'both signatures are on the statement');
  await v.button('Make the evidence pack', 'Buat pakej bukti').click();
  const link = p.locator('a[href*="/exports/"]').first(); await link.waitFor();
  const got = p.waitForEvent('download'); await link.click(); need((await got).suggestedFilename().endsWith('.zip'), 'the pack is downloaded');
  if (look.width >= 960) { const more = v.button('Add a further statement', 'Tambah pernyataan lanjut'); await more.click(); await v.button('Start it', 'Mulakan').click(); await text(p, v.t('Adds to an earlier statement', 'Tambahan kepada pernyataan terdahulu')).waitFor(); }
}, { as: 'badrul' });

/** Someone saves a newer version while a person reads the older one, and the page has not heard of it. */
const stale = flow('nobody approves words they did not see', async (v, tag, look) => {
  const p = v.page; v.allowed.push(/409 \(/);
  await v.go('/items/' + I.interview); await p.locator('.seg').first().waitFor();
  await v.button('Certify', 'Sahkan').click(); await control('touch-item', { id: I.interview, add: 'Sila jawab.' }); await p.keyboard.press('Escape'); await certifyMarked(v);
  await p.locator('dialog .changes ins').filter({ hasText: 'Sila jawab.' }).waitFor(); await v.check('text changed'); await v.shot(tag + 'text-changed', false);
  await v.button('Go to it', 'Pergi ke situ').click(); await gone(p, 'dialog[open]'); await p.locator('.seg').nth(1).filter({ hasText: 'Sila jawab.' }).waitFor(); need(await p.locator('.seg.certified').count() === 0, 'nothing was certified');
  await readChange(v); await certifyMarked(v); await p.locator('.seg.certified').first().waitFor();
  // A statement: at every step.
  const w = await new Visit(look).open(); w.allowed.push(/409 \(|ERR_INCOMPLETE_CHUNKED_ENCODING/); await w.signIn('badrul'); const q = w.page;
  await w.go('/items/' + I.interview + '?tab=statements'); await w.button('Write the draft', 'Tulis draf').click(); await q.locator('.block').first().waitFor({ timeout: 15_000 });
  const fields = q.locator('.sheet-fields input'); await fields.nth(1).fill('850101-14-5555'); await fields.nth(2).fill('Akauntan'); await w.button('Save', 'Simpan').click(); await w.button('Saved', 'Disimpan').waitFor();
  await control('touch-statement', { add: 'First.' }); await w.button('Send to review', 'Hantar untuk semakan').click();
  await q.locator('dialog .changes ins').filter({ hasText: 'First.' }).waitFor(); await w.check('statement changed'); await w.shot(tag + 'statement-changed', false); await w.button('I have read the change', 'Saya telah membaca perubahan ini').click();
  await until(async () => (await q.locator('.block textarea:not(.q)').nth(1).inputValue()).includes('First.'), 'the newer words are on the page'); await w.button('Send to review', 'Hantar untuk semakan').click();
  const read = async () => { await w.button('Read it back to the witness', 'Bacakan kepada saksi').click(); await q.locator('.read-block').first().waitFor(); await w.page.locator('[data-agree=readback] input').check(); };
  await read(); await control('touch-statement', { add: 'Second.' }); await w.button('Record the reading', 'Rekodkan bacaan').click();
  await q.locator('.changes ins').filter({ hasText: 'Second.' }).waitFor(); await w.check('reading stopped'); await w.shot(tag + 'reading-stopped', false); await w.button('I have read the change', 'Saya telah membaca perubahan ini').click();
  await read(); await w.button('Record the reading', 'Rekodkan bacaan').click();
  const sign = () => signAs(w, 'Tan Wei Kiat');
  await w.button('Hand the device to the witness', 'Serahkan peranti kepada saksi').click(); await q.locator('.pad canvas').waitFor(); await control('touch-statement', { add: 'Third.' }); await sign();
  await q.locator('h1').filter({ hasText: w.t('The statement changed', 'Pernyataan telah berubah') }).waitFor(); await w.check('signing stopped'); await w.shot(tag + 'signing-stopped', false);
  await takeBack(w); need(await q.locator('.signatures img').count() === 0, 'nothing was signed'); await readChange(w);
  await w.button('Hand the device to the witness', 'Serahkan peranti kepada saksi').click(); await sign(); await q.locator('.sign-done').waitFor(); await takeBack(w);
  await w.link('Officer signs', 'Pegawai menandatangani').click(); await sign(); await q.locator('.signatures img').nth(1).waitFor();
  await v.go(new URL(q.url()).pathname + new URL(q.url()).search); await v.button('Lock the statement', 'Kunci pernyataan').click(); await control('touch-statement', { add: 'Fourth.' }); await v.button('Lock for good', 'Kunci selamanya').click();
  await p.locator('dialog .changes ins').filter({ hasText: 'Fourth.' }).waitFor(); await v.button('I have read the change', 'Saya telah membaca perubahan ini').click(); need(await p.locator('.sheet-paper.sealed').count() === 0, 'nothing was locked');
  await v.button('Lock the statement', 'Kunci pernyataan').click(); await v.button('Lock for good', 'Kunci selamanya').click(); await p.locator('.sheet-paper.sealed').waitFor();
  v.problems.push(...w.problems); await w.close();
});

const partialSearch = flow('similar results and unsearched items', async (v) => {
  const p = v.page;
  let scoped = false;
  await p.route('**/api/v1/search', async (route) => {
    scoped = (route.request().postDataJSON() as { workspace_id?: string }).workspace_id === W.case;
    await route.fulfill({ json: { items: [{ item_id: I.interview, title: 'Minutes', snippet: '', segment_id: null, start_ms: null, similar: true }], truncated: !scoped, unsearched: scoped ? 0 : 37 } });
  });
  await v.go('/search');
  const field = v.field('Words to find', 'Perkataan yang dicari');
  await field.fill('xinutes'); await field.press('Enter');
  await text(p, v.t('37 older items were not searched', '37 item lama tidak dicari')).waitFor();
  await text(p, v.t('similar spelling', 'ejaan serupa')).waitFor();
  await v.check('similar and partial results');
  await v.field('Case or project', 'Kes atau projek').selectOption(W.case);
  await until(async () => scoped, 'a smaller search');
  await text(p, v.t('37 older items were not searched', '37 item lama tidak dicari')).waitFor({ state: 'detached' });
  need(!p.url().includes('xinutes'), 'no query in address');
}, { widths: [360, 1440] });

const findTranscript = flow('find in 3000 lines', async (v) => {
  const p = v.page;
  await p.setViewportSize({ width: 360, height: 800 });
  await p.route('**/items/' + I.long + '/segments', async (route) => {
    const response = await route.fetch();
    const data = await response.json() as { items: import('../../src/lib/types.ts').Segment[] };
    const line = data.items[0]!;
    data.items = Array.from({ length: 3000 }, (_, i) => ({
      ...line, idx: i, id: '00000000-0000-4000-8000-' + String(i).padStart(12, '0'),
      start_ms: i * 3600, end_ms: i * 3600 + 3000, words: [],
      text: i === 2800 ? 'meeting lavender' : i === 1900 ? 'meeting xavender' : 'No match',
    }));
    await route.fulfill({ response, json: data });
  });
  await v.go('/items/' + I.long);
  const button = v.button('Find in transcript', 'Cari dalam transkrip');
  await button.focus(); await p.keyboard.press('Enter');
  const box = p.locator('.find-bar input');
  await box.waitFor();
  const before = await now(p);
  await p.keyboard.type('lavender meet');
  await p.locator('.find-bar [role=status]').filter({ hasText: '2' }).waitFor();
  await p.keyboard.press('Enter');
  await p.locator('.found[data-index="2800"] mark').first().waitFor();
  await v.check('far match');
  await p.keyboard.press('Enter');
  await p.locator('.found[data-index="1900"] mark').first().waitFor();
  await p.keyboard.press('Shift+Enter');
  await p.locator('.found[data-index="2800"] mark').first().waitFor();
  need(await now(p) === before, 'player stays put');
  await p.keyboard.press('Escape'); await gone(p, '.find-bar');
  need(!p.url().includes('lavender'), 'no words in address');
}, { widths: [360, 1440] });

const long = flow('a three-hour recording', async (v, tag) => {
  const p = v.page;
  await v.go('/items/' + I.long); await p.locator('.seg').first().waitFor();
  const rows = await p.evaluate(async (id) => ((await (await fetch('/api/v1/items/' + id + '/segments')).json()) as { items: unknown[] }).items.length, I.long);
  const nodes = () => p.evaluate(() => ({ all: document.querySelectorAll('*').length, rows: document.querySelectorAll('.seg').length }));
  need(rows > 1500, 'the recording is long: ' + rows);
  need((await nodes()).rows < 60, 'only the rows on the screen exist: ' + JSON.stringify(await nodes()));
  // Jump to 2:30:00 with the slider keys' own road: the player.
  await p.locator('.wave-whole').focus(); await p.keyboard.press('End'); await p.keyboard.press('PageDown'); await v.button('Play', 'Main').click();
  await p.locator('.seg.active .w.on').waitFor({ timeout: 10_000 }); need(await now(p) > 10_000, 'near the end'); await v.shot(tag + 'end', false);
  // Frames while playing and scrolling.
  const slow = await p.evaluate(async () => { const gaps: number[] = []; let last = performance.now(); const step = document.documentElement.scrollHeight / 240; for (let i = 0; i < 180; i++) { window.scrollTo(0, i * step); await new Promise(requestAnimationFrame); const t = performance.now(); gaps.push(t - last); last = t; } gaps.sort((a, b) => a - b); return { median: gaps[90]!, p95: gaps[171]!, worst: gaps[179]! }; });
  console.log('     three hours, ' + rows + ' passages: frame median ' + slow.median.toFixed(1) + ' ms, 95% ' + slow.p95.toFixed(1) + ' ms, worst ' + slow.worst.toFixed(1) + ' ms');
  need(slow.median < 34 && slow.p95 < 70, 'scrolling is smooth: ' + JSON.stringify(slow));
  need((await nodes()).rows < 60, 'and still only a few rows exist');
  await p.locator('.follow button').click().catch(() => {}); await v.button('Pause', 'Jeda').click();
});

const live = flow('live progress after a broken connection', async (v, _tag, look) => {
  const p = v.page;
  v.allowed.push(/ERR_INCOMPLETE_CHUNKED_ENCODING|ERR_EMPTY_RESPONSE|ERR_CONNECTION_RESET|ERR_FAILED/);
  await v.go('/items/' + I.interview + '?tab=translation'); await p.locator('main form select').selectOption('en');
  await v.button('Translate', 'Terjemah').click(); await p.locator('.seg.two').first().waitFor();
  await control('cut-streams');
  // Something happens while the line is down; it must still arrive.
  const other = await new Visit(look).open(); await other.signIn('badrul');
  await other.page.evaluate(async (id) => { await fetch('/api/v1/items/' + id, { method: 'PATCH', headers: { 'Content-Type': 'application/json', 'X-Echoes': '1' }, body: JSON.stringify({ title: 'Renamed meanwhile' }) }); }, I.interview); await other.close();
  await p.locator('h1').filter({ hasText: 'Renamed meanwhile' }).waitFor({ timeout: 15_000 });
  need((await state()).lastEventIds.some((x) => Number(x) > 0), 'it asked for what it missed with Last-Event-ID');
});

const admin = flow('administration with a fresh code', async (v, tag) => {
  const p = v.page;
  v.allowed.push(/400 \(/);
  await v.go('/settings');
  need(await text(p, 'generativelanguage.googleapis.com').isVisible(), 'what leaves the server is listed');
  await v.field('Google key', 'Kunci Google').fill('AIzaExampleKey9999'); await v.button('Save AI settings', 'Simpan tetapan AI').click();
  await code(p).waitFor(); await v.check('step-up'); await v.shot(tag + 'step-up', false);
  await prove(p, '000000'); await p.locator('dialog').getByRole('alert').first().waitFor(); await prove(p); await gone(p, 'dialog[open]');
  await text(p, '9999').waitFor(); need(!(await p.content()).includes('AIzaExampleKey'), 'the key is not on the page any more');
  await v.button('Change', 'Ubah').click(); await p.locator('input[value=smtp]').check(); await v.field('Mail server', 'Pelayan e-mel').fill('smtp.example.test'); await v.field('User name', 'Nama pengguna').fill('echoes'); await v.check('mail settings'); await v.shot(tag + 'mail-settings', false);
  await v.button('Continue', 'Teruskan').click(); await code(p).waitFor(); await prove(p); await gone(p, 'dialog[open]'); await text(p, 'smtp.example.test').waitFor();
  await v.button('Send test email', 'Hantar e-mel ujian').click(); await p.getByRole('status').filter({ hasText: /admin@example\.test|250|OK|dihantar|sent/i }).first().waitFor(); await v.shot(tag + 'mail-test', false);
  // People.
  await v.go('/people'); await v.button('Invite someone', 'Jemput seseorang').first().click();
  await v.field('Full name', 'Nama penuh').fill('Elena Tan'); await v.field('Work email', 'E-mel kerja').fill('elena@example.test'); need(await p.locator('dialog select').first().locator('option').count() === 2, 'only a department without an admin can be given one here'); await p.locator('dialog select').first().selectOption(D.legal); await text(p, v.t('They become the first admin', 'Mereka menjadi pentadbir pertama')).waitFor(); await v.check('invite someone');
  await p.locator('dialog').getByRole('button', { name: v.t('Invite', 'Jemput'), exact: true }).click(); await p.locator('dialog').getByText(v.t('The invitation was sent to', 'Jemputan telah dihantar ke')).first().waitFor(); await p.keyboard.press('Escape'); await gone(p, 'dialog[open]');
  // Emergency access.
  await v.go('/emergency'); await p.locator('main select').first().selectOption(D.enforcement); await p.locator('main textarea').fill('The case officer is in hospital and the court needs the file today.');
  await v.button('Open emergency access', 'Buka akses kecemasan').click(); await code(p).waitFor(); await prove(p); await p.locator('.strip').waitFor(); await v.check('emergency open'); await v.shot(tag + 'emergency-open');
  await p.locator('.strip button').click(); await gone(p, '.strip');
  // A key for another system.
  await v.go('/integrations'); await v.button('Connect a system', 'Sambung sistem').click(); await p.locator('dialog input').first().fill('Case system'); await p.locator('dialog button[type=submit]').click(); await p.locator('main section h2').filter({ hasText: 'Case system' }).waitFor();
  await v.button('Make a key', 'Buat kunci').click(); await v.shot(tag + 'key', false); await v.check('make a key'); await p.locator('dialog input').first().fill('Production'); await p.locator('dialog input[type=checkbox]').first().check(); await p.locator('dialog button[type=submit]').click();
  await code(p).waitFor(); await prove(p); await p.locator('dialog .secret').waitFor(); await v.shot(tag + 'key-once', false); await v.check('key shown once');
}, { as: 'admin' });

const own = flow('my account and the audit log', async (v, tag, look) => {
  const p = v.page;
  await v.go('/account');
  await v.button('Use an authenticator app', 'Guna aplikasi pengesah').click(); await p.locator('dialog .qr').waitFor(); await v.check('authenticator'); await v.shot(tag + 'authenticator', false);
  await code(p).fill('654321'); await v.button('Continue', 'Teruskan').click(); await text(p, v.t('Confirm with your old method', 'Sahkan dengan cara lama anda')).waitFor(); await prove(p); await gone(p, 'dialog[open]');
  await text(p, v.t('You use an authenticator app', 'Anda menggunakan aplikasi pengesah')).waitFor();
  await v.go('/audit'); await p.locator('.log summary').first().click(); await v.button('Check that it is intact', 'Semak keutuhan log').click(); await p.locator('.notice.good').waitFor(); await v.check('audit'); await v.shot(tag + 'audit', false);
  const heads = p.waitForEvent('download'); await v.link('Download the signed end of this log', 'Muat turun hujung log yang ditandatangani').click(); need((await heads).suggestedFilename() === 'audit-heads.json', 'the signed end can be kept elsewhere');
  await control('set', { problem: 'shortened' }); await v.button('Check that it is intact', 'Semak keutuhan log').click(); await p.locator('.notice.danger').filter({ hasText: v.t('Entries are missing from the end', 'Catatan di hujung log telah hilang') }).waitFor(); await v.check('audit, shortened'); await v.shot(tag + 'audit-shortened', false);
  await v.go('/ai-use'); await p.locator('summary').filter({ hasText: v.t('Outcome unknown', 'Hasil tidak diketahui') }).click(); await text(p, v.t('no answer was recorded', 'tiada jawapan direkodkan')).waitFor(); await v.check('outcome unknown'); await v.shot(tag + 'outcome-unknown', false);
  await v.go('/glossary'); await p.locator('main button').filter({ hasText: v.t('Add', 'Tambah') }).first().click(); const gl = p.locator('dialog'); need(await gl.locator('select').last().inputValue() === 'internal', 'a term is internal unless someone says otherwise'); await v.check('add a term'); await v.shot(tag + 'glossary-term', false); await p.keyboard.press('Escape');
  await v.go('/check'); await p.locator('main input[type=file]').setInputFiles({ name: 'other.bin', mimeType: 'application/octet-stream', buffer: bytes(300_000) }); await p.locator('main .notice, main .panel').first().waitFor(); await v.shot(tag + 'check', false);
  await v.go('/reports'); await v.button('Make the report', 'Buat laporan').click(); await p.locator('a[href*="/reports/runs/"]').waitFor(); await v.check('report made');
  const run = { id: 'r1', kind: 'evidence_status', format: 'pdf', scope_name: 'Enforcement', from: '2026-11-30T16:00:00Z', to: '2026-12-10T16:00:00Z', status: 'done', error: null, schedule_id: null, created_at: '2026-12-11T01:00:00Z', size: null, sha256: null };
  await control('set', { runs: [{ ...run, run_by: { id: U.aisyah, name: 'Aisyah Rahman' } }, { ...run, id: 'r2', run_by: { id: U.badrul, name: 'Badrul Hisham' } }, { ...run, id: 'r3', format: 'csv', run_by: { id: U.badrul, name: 'Badrul Hisham' } }] }); await v.go('/dashboard'); await v.go('/reports');
  await text(p, v.t('The file was removed', 'Fail telah dibuang')).waitFor(); await text(p, v.t('Made with the access of Badrul Hisham', 'Dibuat dengan akses Badrul Hisham')).waitFor(); need(await p.locator('a[href*="/reports/runs/"]').count() === 1, 'only a file that can be had is offered'); await v.check('files that are gone');
  if (look.width < 960) { await p.locator('.dock button').click(); await p.locator('.sheet').waitFor(); await v.check('menu'); await v.shot(tag + 'menu', false); await p.locator('.sheet a[href="/search"]').click(); await gone(p, 'dialog[open]'); }
  await v.go('/account'); const other = v.t('Bahasa Malaysia', 'English'); await p.locator('.lang-switch').first().click(); await until(async () => (await p.locator('html').getAttribute('lang')) === (look.lang === 'en' ? 'ms' : 'en'), 'the language changes to ' + other);
});

const offline = flow('no network', async (v, tag) => {
  const p = v.page;
  v.allowed.push(/ERR_INTERNET_DISCONNECTED|ERR_FAILED|Failed to fetch|504/);
  await p.evaluate(() => navigator.serviceWorker.ready.then(() => undefined));
  await v.context.setOffline(true); await p.locator('.strip.offline').waitFor(); await v.check('offline strip');
  await p.reload(); await p.locator('h1').filter({ hasText: v.t('Echoes is out of reach', 'Echoes tidak dapat dihubungi') }).waitFor(); await v.check('offline page'); need((await p.locator('main').boundingBox())!.width > Math.min(640, v.look.width * 0.9), 'it has the width of the screen'); await v.shot(tag + 'offline');
  await v.button('Start recording', 'Mula merakam').click(); await p.locator('.rec-dot').waitFor(); await p.waitForTimeout(5200); await v.button('Stop and save', 'Berhenti dan simpan').click(); await p.locator('.notice.good').waitFor(); await v.shot(tag + 'offline-recorded');
  await v.context.setOffline(false); await v.button('Try now', 'Cuba sekarang').click().catch(() => {});
  await p.locator('h1').filter({ hasText: v.t('My work', 'Kerja saya') }).waitFor({ timeout: 15_000 }); await text(p, v.t('Not sent yet', 'Belum dihantar')).waitFor();
});

const warnings = flow('warnings about a damaged source', async (v, tag) => {
  const p = v.page, box = p.getByTestId('warnings'); v.allowed.push(/409 \(/);
  const acknowledge = async (note: string) => {
    await box.getByRole('button', { name: v.t('Acknowledge', 'Ambil maklum') }).first().click();
    await p.locator('dialog textarea').fill('x'); need(await p.locator('dialog button[type=submit]').isDisabled(), 'a real note is needed');
    await p.locator('dialog textarea').fill(note); await v.check('acknowledge'); await v.shot(tag + 'acknowledge', false); await p.locator('dialog button[type=submit]').click(); await gone(p, 'dialog[open]');
  };
  await v.go('/items/' + I.damaged); await p.locator('.seg').first().waitFor(); await box.waitFor();
  need((await box.textContent())!.includes(v.t('1 min 14 s of 2 min 0 s could be read', '1 min 14 s daripada 2 min 0 s dapat dibaca')), 'it says how much was read');
  need(await box.locator('.notice').count() === 2, 'the informational one is not up here'); need(await v.button('Certify', 'Sahkan').count() === 0, 'no certifying while a warning is open');
  await v.check('warnings'); await v.shot(tag + 'warnings', false);
  // The server says no as well, also to a page that is out of date.
  const code409 = await p.evaluate(async (id) => { const r = await fetch('/api/v1/items/' + id + '/certify', { method: 'POST', headers: { 'Content-Type': 'application/json', 'X-Echoes': '1' }, body: JSON.stringify({ expected_transcript_version: 1, warnings_read: [] }) }); return r.status + ' ' + ((await r.json()) as { error: { code: string } }).error.code; }, I.damaged);
  need(code409 === '409 warnings_open', 'the server refuses: ' + code409);
  await box.locator('.notice').nth(1).locator('.source').nth(1).click(); await until(async () => (await now(p)) >= 46, 'the link plays from just before the place'); need(await now(p) < 52, 'and not from somewhere else'); await v.button('Pause', 'Jeda').click();
  await acknowledge('Asked the guard for the original.'); await until(async () => await box.locator('.notice').count() === 1, 'the first one is settled');
  await acknowledge('Listened to both places.'); await gone(p, '[data-testid=warnings]'); await v.button('Certify', 'Sahkan').waitFor();
  await v.go('/items/' + I.damaged + '?tab=details'); await text(p, 'Asked the guard for the original.').waitFor(); await text(p, v.t('1 more sound track', '1 lagi trek bunyi')).waitFor(); await v.check('settled warnings'); await v.shot(tag + 'settled');
  // A document: the link goes to the page, and a page without text gets no link.
  await v.go('/items/' + I.scan); await box.waitFor(); const links = await box.locator('.source').allTextContents();
  need(links.join() === v.t('Page 2,Page 1', 'Halaman 2,Halaman 1'), 'links only to pages that have text: ' + links.join()); await v.shot(tag + 'scan');
  await v.go('/items/' + I.slides); await box.waitFor(); await box.locator('.source').filter({ hasText: v.t('Slide 2', 'Slaid 2') }).click(); await text(p, v.t('Slide 2, picture 1', 'Slaid 2, gambar 1')).waitFor(); await v.check('slides'); await v.shot(tag + 'slides', false);
  // A translated file has its own, and they do not stop certifying.
  await v.go('/items/' + I.doc + '?tab=translation'); await p.locator('main form select').selectOption('ms'); await v.button('Translate', 'Terjemah').click();
  await v.button('Make translated file', 'Buat fail terjemahan').click(); await box.waitFor(); need((await box.textContent())!.includes(v.t('2 files placed inside', '2 fail yang diletakkan')), 'the warning of the file shows'); need(await v.button('Certify', 'Sahkan').count() === 1, 'certifying is still possible'); await v.check('file warnings'); await v.shot(tag + 'file-warnings');
  await v.go('/workspaces/' + W.case); await p.locator('.ledger li', { hasText: 'Delivery note' }).getByText(v.t('2 warnings', '2 amaran')).waitFor();
}, {});

const disposal = flow('keeping, disposal and its certificate', async (v, tag) => {
  const p = v.page;
  await v.go('/items/' + I.doc + '?tab=evidence'); await v.button('Make the sheet', 'Buat helaian').click(); await text(p, 'notice-of-inquiry-section-90a.pdf').waitFor(); await v.check('evidence'); await v.shot(tag + 'section-90a');
  await v.go('/items/' + I.doc + '?tab=details'); await text(p, v.t('This must be kept until', 'mesti disimpan hingga')).waitFor(); need(await v.button('Dispose', 'Lupuskan').count() === 0, 'nothing is destroyed before its date');
  await v.go('/items/' + I.scan + '?tab=details'); await v.button('Dispose', 'Lupuskan').click(); await p.locator('dialog textarea').fill('The retention period is over.'); await p.locator('dialog button[type=submit]').click();
  await prove(p); await gone(p, 'dialog[open]'); await v.button('Make the certificate', 'Buat sijil').click(); await text(p, 'delivery-note-scanned-disposal.pdf').waitFor();
  need(await v.button('Dispose', 'Lupuskan').count() === 0, 'it cannot be disposed of twice'); await v.check('disposed'); await v.shot(tag + 'disposed');
}, {});

const stop = flow('stopping work that is running', async (v, tag) => {
  const p = v.page, halt = async () => { await v.button('Stop', 'Hentikan').first().click(); await p.locator('dialog button[type=submit]').click(); await gone(p, 'dialog[open]'); };
  await v.go('/items/' + I.working); await v.button('Stop', 'Hentikan').waitFor(); await v.check('running'); await v.shot(tag + 'running', false);
  await halt(); await p.locator('.notice', { hasText: v.t('Stopped', 'Dihentikan') }).waitFor(); await v.button('Try again', 'Cuba lagi').waitFor(); await v.check('stopped'); await v.shot(tag + 'stopped', false);
  await control('set', { workMs: 6000 });
  await v.button('Try again', 'Cuba lagi').click(); await v.button('Stop', 'Hentikan').waitFor();
  await v.go('/items/' + I.interview + '?tab=translation'); await p.locator('main form select').selectOption('en'); await v.button('Translate', 'Terjemah').click(); await halt();
  await p.locator('main form select').waitFor(); need(await p.locator('.seg.two').count() === 0, 'no translation came of it');
}, {});

const sandbox = flow('a worker without the full file sandbox', async (v, tag) => {
  await v.go('/monitoring'); const n = v.page.locator('.notice', { hasText: 'worker-2' }); await n.waitFor();
  need(await v.page.locator('.notice', { hasText: 'worker-1' }).count() === 0, 'only the worker it is about'); need(await v.page.locator('.part.bad', { hasText: 'worker-2' }).count() === 0, 'it is not shown as a failure');
  need((await n.textContent())!.includes('Landlock'), 'it says how to complete it'); await v.check('sandbox'); await v.shot(tag + 'sandbox');
}, { as: 'admin' });

const limits = flow('people see only what they may', async (v) => {
  const p = v.page;
  v.allowed.push(/40[34] \(/);
  await v.go('/items/' + I.damaged); await p.getByTestId('warnings').waitFor(); need(await v.button('Acknowledge', 'Ambil maklum').count() === 0, 'a viewer reads warnings but does not settle them');
  await v.go('/items/' + I.interview); await p.locator('.seg').first().waitFor();
  need(await p.getByRole('button', { name: v.t('Edit this passage', 'Sunting petikan ini') }).count() === 0, 'a viewer cannot edit');
  need(await v.button('Certify', 'Sahkan').count() === 0, 'or certify');
  await v.go('/items/' + I.interview + '?tab=evidence'); await v.button('Download original', 'Muat turun fail asal').or(p.getByRole('link', { name: 'Download original' })).first().waitFor(); need(await v.button('Make the evidence pack', 'Buat pakej bukti').count() === 0 && await v.button('Word', 'Word').count() === 0, 'or make files');
  await v.go('/workspaces'); need(await p.getByText('Teluk Merbau').count() === 0, 'a sealed case is not shown');
  await v.go('/workspaces/' + W.sealed); await text(p, v.t('does not exist, or you do not have access', 'tidak wujud, atau anda tiada akses')).waitFor();
  await v.go('/settings'); need(await p.locator('main form').count() === 0, 'settings are closed to a viewer');
  need(U.chong !== U.aisyah, 'two people');
}, { as: 'chong', widths: [1440] });

const restore = flow('access after an account was reset', async (v, tag, look) => {
  const p = v.page;
  await control('suspend', { user: U.badrul });
  const w = await new Visit(look).open(); await w.signIn('badrul'); const q = w.page;
  await q.locator('.strip').filter({ hasText: w.t('Your access to Enforcement is paused', 'Akses anda kepada Enforcement dijeda') }).waitFor(); need(await q.getByText(w.t('no access yet', 'belum mempunyai akses')).count() === 0, 'it does not say something else as well'); await w.check('waiting for access'); await w.shot(tag + 'access-paused', false);
  await v.go('/account'); await v.go('/'); await v.link('See who', 'Lihat siapa').click(); const list = p.getByTestId('restorations'); await list.waitFor(); await v.check('restorations'); await v.shot(tag + 'restorations', false);
  await list.getByRole('button').first().click(); await v.check('restore'); await v.shot(tag + 'restore', false); await p.locator('dialog button[type=submit]').click(); await gone(p, '[data-testid=restorations]');
  await w.button('Check again', 'Semak semula').click(); await gone(q, '.strip'); await w.go('/workspaces'); await text(q, 'Seri Bayu Holdings').waitFor();
  v.problems.push(...w.problems); await w.close();
});
const separation = flow('running the system is not seeing its material', async (v, tag, look) => {
  const p = v.page; v.allowed.push(/40[034] \(/);
  await v.go('/people?access=' + D.enforcement); await text(p, v.t('Only the admins of this department give', 'Hanya pentadbir jabatan ini memberi')).waitFor(); need(await v.button('Give access', 'Beri akses').count() === 0, 'no way to give access');
  const refused = await p.evaluate(async (id) => (await fetch('/api/v1/grants', { method: 'POST', headers: { 'Content-Type': 'application/json', 'X-Echoes': '1' }, body: JSON.stringify({ email: 'admin@example.test', scope: 'department', scope_id: id, role: 'admin' }) })).status, D.enforcement); need(refused === 403, 'and the server refuses it too');
  // A department with neither admin nor items gets its first one.
  await v.go('/people?access=' + D.legal); const none = p.getByTestId('no-admin'); await none.waitFor(); await v.check('no admin yet'); await v.shot(tag + 'no-admin', false);
  await none.locator('input').fill('nobody@example.test'); await none.locator('button').click(); await text(p, v.t('Invite them first', 'Jemput mereka dahulu')).waitFor();
  await none.locator('input').fill('admin@example.test'); await none.locator('button').click(); await gone(p, '[data-testid=no-admin]');
  await v.go('/governance'); await text(p, v.t('also platform admin', 'juga pentadbir sistem')).waitFor(); await v.check('governance'); await v.shot(tag + 'governance-admins', false);
  // A sign-in group that leads into a department.
  await v.go('/settings'); await v.field('Group name', 'Nama kumpulan').fill('enforcement-staff'); const row = p.locator('form.form-row').filter({ has: v.field('Group name', 'Nama kumpulan') }); await row.locator('select').first().selectOption(D.enforcement); await row.locator('button').click();
  await text(p, v.t('Waiting for the department', 'Menunggu jabatan')).waitFor(); await v.check('rule waiting'); await v.shot(tag + 'rule-waiting');
  const w = await new Visit(look).open(); await w.signIn('aisyah'); const q = w.page; await w.go('/people?access=' + D.enforcement); const rules = q.getByTestId('group-rules'); await rules.waitFor(); await w.check('rule to approve'); await w.shot(tag + 'rule-approve');
  await rules.getByRole('button').first().click(); await q.locator('dialog button[type=submit]').click(); await text(q, w.t('Through the sign-in group enforcement-staff', 'Melalui kumpulan log masuk enforcement-staff')).waitFor(); await w.check('rule in use');
  // A new department asks for its first admin at once.
  await v.go('/departments'); await v.button('Add a department', 'Tambah jabatan').click(); await p.locator('dialog input').fill('Audit'); await p.locator('dialog button[type=submit]').click(); await p.getByTestId('no-admin').locator('input').waitFor(); await v.check('new department'); await v.shot(tag + 'new-department', false);
  // The health page names an unknown proxy.
  await control('set', { proxy: { address: '172.20.0.5' } }); await v.go('/monitoring'); await p.locator('.notice').filter({ hasText: 'ECHOES_TUNNEL_FROM' }).waitFor(); await v.check('unknown proxy'); await v.shot(tag + 'unknown-proxy', false);
  v.problems.push(...w.problems); await w.close();
}, { as: 'admin' });
const orphaned = flow('a department whose admin has left', async (v, tag, look) => {
  const p = v.page, none = p.getByTestId('no-admin');
  const propose = async () => { await v.go('/people?access=' + D.enforcement); await none.locator('input').fill('badrul@example.test'); await none.locator('textarea').fill('Aisyah left the Commission on Friday.'); await none.locator('button[type=submit]').click(); await text(p, v.t('Proposed: ', 'Dicadangkan: ')).waitFor(); };
  await control('orphan', {}); await v.go('/people?access=' + D.enforcement); await none.waitFor(); await v.check('orphaned'); await v.shot(tag + 'orphaned', false);
  await propose(); await text(p, v.t('There is no second system administrator', 'Tiada pentadbir sistem kedua')).waitFor(); need(await v.button('Approve', 'Luluskan').count() === 0, 'nobody approves their own proposal'); await p.evaluate(() => { window.scrollTo(0, 0); }); await v.check('proposed'); await v.shot(tag + 'proposed', false);
  const w = await new Visit(look).open(); await w.signIn('aisyah'); const q = w.page; await q.locator('.strip').filter({ hasText: 'Badrul Hisham' }).waitFor(); await w.check('proposal strip'); await w.shot(tag + 'proposal-strip', false);
  await w.button('Object', 'Bantah').click(); await q.locator('dialog textarea').fill('He is under investigation himself.'); await w.check('object'); await w.shot(tag + 'object', false); await q.locator('dialog button[type=submit]').click(); await gone(q, '.strip'); v.problems.push(...w.problems); await w.close();
  await v.go('/account'); await v.go('/people?access=' + D.enforcement); await none.locator('input').waitFor();
  // With a second administrator it is the other one who approves.
  await control('reset'); await control('orphan', { second: true }); await v.context.clearCookies(); await v.signIn('admin'); await propose(); await text(p, v.t('Another system administrator has to approve', 'Pentadbir sistem lain perlu meluluskannya')).first().waitFor();
  const c = await new Visit(look).open(); await c.signIn('chong'); await c.go('/people?access=' + D.enforcement); await c.button('Approve', 'Luluskan').click(); await c.check('approve'); await c.page.locator('dialog button[type=submit]').click(); await gone(c.page, '[data-testid=no-admin]'); v.problems.push(...c.problems); await c.close();
  await v.go('/account'); await v.go('/people?access=' + D.enforcement); await text(p, v.t('Only the admins of this department give', 'Hanya pentadbir jabatan ini memberi')).waitFor();
}, { as: 'admin' });

const masks = flow('reviewing masks', async (v) => {
  await v.go('/items/' + I.doc + '?tab=details');
  await text(v.page, v.t('What the AI sees', 'Apa yang AI lihat')).press('Enter');
  await v.button('Review the list','Semak senarai').press('Enter');
  await v.field('Mask this too','Samarkan ini juga').fill('Farida');
  await v.button('Add to list','Tambah ke senarai').press('Enter');
  await v.button('Do not mask this','Jangan samarkan ini').waitFor();
  await v.check('mask review');
  await v.button('Do not mask this','Jangan samarkan ini').press('Enter');
  await v.button('Do not mask this','Jangan samarkan ini').waitFor({state:'hidden'});
  await v.button('Make a redacted copy','Buat salinan disunting').waitFor();
});

const maskingRules = flow('trying masking rules', async (v) => {
  await v.go('/departments?open=' + D.enforcement);
  await text(v.page, v.t('Masking rules', 'Peraturan penyamaran')).press('Enter');
  await v.button('Read rules', 'Baca peraturan').press('Enter');
  await v.field('Word or pattern', 'Perkataan atau pola').fill('Farida');
  await v.button('Add rule', 'Tambah peraturan').press('Enter');
  await v.field('Try it', 'Cuba').fill('Farida');
  await v.button('Show masked text', 'Tunjukkan teks tersamar').press('Enter');
  await v.check('department masking rules');
  await v.button('Save masking rules', 'Simpan peraturan penyamaran').press('Enter');
  await text(v.page, v.t('Masking rules saved', 'Peraturan penyamaran disimpan')).waitFor();
}, { as: 'aisyah' });

export const FLOWS: Flow[] = [partialSearch, findTranscript, maskingRules, masks, pictures, wordless, rtl, signIn, links, upload, resume, record, review, translate, certify, statement, stale, long, live, admin, own, offline, limits, warnings, disposal, stop, sandbox, restore, separation, orphaned, ...ENDURANCE, ...RECORDING, ...INTERRUPTED, ...TRACES, ...FINAL, ...REPAIRS, ...REPLACED, ...SEEN, ...BATCHES, ...DOCS, ...FINDINGS, ...SPEAKERS, ...AGREED, ...AUDIT];
