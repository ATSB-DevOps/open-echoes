import { I } from '../../mock/data.ts';
import { api, NET } from './audit.ts';
import { control, need, until, Visit } from './lib.ts';
import { make, voice } from './speakers.ts';
import { flow, gone, prove, text, type Flow } from './steps.ts';

// B-29 of the sixth audit, section 39 of the contract: whoever saves something names what was in front of him. What somebody else
// has changed is shown, and he looks again; the page never takes the newer state by itself just before it sends.

type Seg = { id: string; revision: number; text: string; speaker: string | null };
const AT = '/items/' + I.interview, edit: [string, string] = ['Edit this passage', 'Sunting petikan ini'];
const segsOf = async (v: Visit) => (await api(v, 'GET', AT + '/segments')).data.items as Seg[];
const speakersOf = async (v: Visit) => (await api(v, 'GET', AT)).data.speakers as { label: string; name: string | null; role: string | null; revision: number }[];
const second = async (v: Visit, who = 'aisyah') => { const o = await new Visit(v.look).open(); await o.signIn(who); return o; };
const ok = (r: { status: number; code: string }, what: string) => need(r.status < 300, what + ': ' + r.status + ' ' + r.code);
const looked = (v: Visit) => v.button('I have looked again', 'Saya telah menyemak semula').click();
/** From the next page on it hears of nothing that others do, as when the line has just gone. */
const deaf = async (v: Visit) => { v.allowed.push(NET); await v.page.route('**/api/v1/events', (r) => r.abort()); await control('cut-streams'); };
/** The bodies that the page sends to addresses that end like this. */
const sent = (v: Visit, method: string, end: RegExp) => { const all: Record<string, unknown>[] = []; v.page.on('request', (r) => { if (r.method() === method && end.test(new URL(r.url()).pathname)) all.push(r.postDataJSON() as Record<string, unknown>); }); return all; };
/** Another officer changes the words of one passage. */
const change = async (o: Visit, n: number, words: string) => { const g = (await segsOf(o))[n]!; ok(await api(o, 'PATCH', '/segments/' + g.id, { text: words, expected_revision: g.revision }), 'changed by another person'); return g.revision; };
const rename = async (o: Visit, n: number, name: string) => { const s = (await speakersOf(o)).map(({ revision, ...x }, i) => ({ ...x, ...(i === n ? { name } : {}), expected_revision: revision })); ok(await api(o, 'PUT', AT + '/speakers', s), 'named by another person'); };

const line = flow('B29a: a correction of a translation is about the original that was beside it', async (v, tag) => {
  const p = v.page, box = p.locator('.line-edit textarea'), note = p.getByTestId('source-moved'), save = p.locator('.line-edit .button.primary, .line-edit button').filter({ hasText: v.t('Save', 'Simpan') }), puts = sent(v, 'PATCH', /renditions.*segments/), o = await second(v);
  const correct = (n: number) => p.locator('.seg.two').nth(n).getByRole('button', { name: v.t('Correct this translation', 'Betulkan terjemahan ini') }).click();
  await v.go(AT + '?tab=translation'); await p.locator('main form select').selectOption('en'); await v.button('Translate', 'Terjemah').click(); await p.locator('.seg.two').first().waitFor();
  await correct(2); await box.fill('Mine.'); const was = await change(o, 2, 'Something else was said.');
  await note.filter({ hasText: 'Something else was said.' }).waitFor(); need(await save.first().isDisabled(), 'it waits until he has looked'); await box.press('Control+Enter'); await p.waitForTimeout(300); need(puts.length === 0, 'also from the keyboard'); await v.check('the original changed'); await v.shot(tag + 'source-moved', false);
  await looked(v); await gone(p, '[data-testid=source-moved]'); need(await box.inputValue() === 'Mine.', 'his words stay'); await save.first().click(); await gone(p, '.line-edit'); need(puts.at(-1)!.expected_source_revision === was + 1, 'and names what he compared it with: ' + JSON.stringify(puts));
  // The same when the page has not heard of it: the server refuses, and only then it is shown.
  await deaf(v); await p.reload(); await p.locator('.seg.two').first().waitFor(); await correct(3); await box.fill('Mine too.'); const before = puts.length; await change(o, 3, 'Changed unnoticed.'); await save.first().click(); await note.filter({ hasText: 'Changed unnoticed.' }).waitFor();
  await p.locator('.line-edit').getByText(v.t('Nothing was done, because', 'Tiada apa-apa dilakukan, kerana')).waitFor(); need(puts.length === before + 1, 'it is not sent again by itself'); await v.check('refused'); await looked(v); await save.first().click(); await gone(p, '.line-edit'); await p.locator('.seg.two').nth(3).getByText('Mine too.').waitFor(); await o.close();
}, { as: 'badrul', widths: [1440, 360] });

const passage = flow('B29b: another speaker, and the passage that is joined, are those that were on the screen', async (v, tag) => {
  const p = v.page, note = p.getByTestId('speaker-moved'), save = v.button('Save passage', 'Simpan petikan'), puts = sent(v, 'PATCH', /segments/), joins = sent(v, 'POST', /merge-next/), o = await second(v), open = (n: number) => p.locator('.seg').nth(n).getByRole('button', { name: v.t(...edit) }).click();
  const g = (await segsOf(v))[2]!, all = await speakersOf(v), at = all.findIndex((s) => s.label !== g.speaker && !s.name); await v.go(AT); await open(2); await p.locator('.seg.editing select').selectOption(all[at]!.label); await rename(o, at, 'Chong Mei Ling');
  await note.filter({ hasText: 'Chong Mei Ling' }).waitFor(); need(await save.isDisabled(), 'it waits until he has looked'); await v.check('the speaker has another name'); await v.shot(tag + 'speaker-moved', false); await looked(v); await save.click(); await gone(p, '.seg-area'); need(puts.length === 1 && puts[0]!.expected_speaker_revision === all[at]!.revision + 1, 'named as he saw him: ' + JSON.stringify(puts));
  // Two passages of one speaker. The second is changed, and the page has not heard of it.
  await voice(4, all[0]!.label); await voice(5, all[0]!.label); await deaf(v); await v.go('/workspaces'); await v.go(AT); await open(4); await change(o, 5, 'Not what he saw.'); await v.button('Join with next', 'Cantum dengan seterusnya').click();
  await p.locator('.seg.editing').getByText(v.t('Nothing was done, because', 'Tiada apa-apa dilakukan, kerana')).waitFor(); await p.locator('.seg').nth(5).getByText('Not what he saw.').waitFor(); need(joins.length === 1 && (await segsOf(v)).length > 5, 'nothing was joined'); await v.check('not joined');
  await v.button('Join with next', 'Cantum dengan seterusnya').click(); await gone(p, '.seg-area'); need((await segsOf(v))[4]!.text.endsWith('Not what he saw.'), 'then it is, with the words he has seen'); await o.close();
}, { as: 'badrul', widths: [1440, 360] });

const names = flow('B29c: two people who name the speakers do not write over each other unseen', async (v, tag) => {
  const p = v.page, d = p.locator('dialog[open]'), note = d.getByTestId('name-moved'), save = d.locator('button[type=submit]'), row = (n: number) => d.locator('.speaker-row input').nth(n), o = await second(v), open = () => p.locator('.speakers button').click();
  await v.go(AT); await open(); await row(1).fill('Tan Wei Kiat'); await rename(o, 1, 'Tan Wei Ming'); await rename(o, 2, 'Kavitha Raman');
  await note.filter({ hasText: 'Tan Wei Ming' }).waitFor(); need(await save.isDisabled(), 'one of the two has to be chosen'); need(await row(1).inputValue() === 'Tan Wei Kiat' && await row(2).inputValue() === 'Kavitha Raman', 'mine stays, and what I did not touch follows'); await v.check('named by somebody else'); await v.shot(tag + 'name-moved', false);
  await d.getByRole('button', { name: v.t('Keep mine', 'Kekalkan yang saya') }).click(); await save.click(); await gone(p, 'dialog[open]'); need((await speakersOf(v)).slice(1).map((s) => s.name).join() === 'Tan Wei Kiat,Kavitha Raman', 'saved, without taking the other name away');
  await deaf(v); await p.reload(); await open(); await row(1).fill('Tan W. K.'); await rename(o, 1, 'Tan Junior'); await save.click(); await note.filter({ hasText: 'Tan Junior' }).waitFor(); need((await speakersOf(v))[1]!.name === 'Tan Junior', 'refused when the page had not heard of it'); await v.check('refused');
  await d.getByRole('button', { name: v.t('Use theirs', 'Guna yang mereka') }).click(); need(await row(1).inputValue() === 'Tan Junior', 'theirs is taken'); await save.click(); await gone(p, 'dialog[open]'); await o.close();
}, { as: 'badrul', widths: [1440, 360] });

const statement = flow('B29d: an answer is saved with the words of the recording that it was written from', async (v, tag) => {
  const p = v.page, note = p.locator('.blocks > li').first().getByTestId('source-moved'), box = p.locator('.blocks textarea').nth(1), o = await second(v), id = await make(v, 'in_review'), first = (await segsOf(v))[2]!, puts = sent(v, 'PUT', /statements/); await v.go('/statements/' + id); await box.waitFor();
  await change(o, 2, 'It was in April, not in March.'); await note.filter({ hasText: 'April' }).waitFor(); await box.fill('It was in March.'); await p.waitForTimeout(13_000); need(puts.length === 0, 'it is not saved by itself before he has looked'); await v.check('the recording changed'); await v.shot(tag + 'statement-source', false);
  await looked(v); await gone(p, '[data-testid=source-moved]'); await box.fill('It was in April.'); await v.button('Save', 'Simpan').click(); await v.button('Saved', 'Disimpan').waitFor(); need((puts.at(-1)!.seen_segments as Record<string, number>)[first.id] === first.revision + 1, 'it names what he has seen');
  await deaf(v); await p.reload(); await box.waitFor(); await change(o, 2, 'It was in May.'); const n = puts.length; await box.fill('It was in April, he said.'); await v.button('Save', 'Simpan').click(); await note.filter({ hasText: 'May.' }).waitFor(); await text(p, v.t('Nothing was done, because', 'Tiada apa-apa dilakukan, kerana')).waitFor(); need(puts.length === n + 1, 'it is not sent again by itself'); await v.check('refused');
  await looked(v); await v.button('Saved', 'Disimpan').waitFor({ timeout: 20_000 }); need(await box.inputValue() === 'It was in April, he said.', 'and then it is saved'); await o.close();
}, { as: 'badrul', widths: [1440, 360] });

const unknown = flow('B29e: who said it is confirmed for the words that were read, and a statement is sent back with the signatures that were seen', async (v) => {
  const p = v.page, d = p.locator('dialog[open]'), asks = sent(v, 'POST', /confirm-speaker/), backs = sent(v, 'POST', /return/); await voice(2); const id = await make(v, 'in_review'), o = await second(v); await deaf(v); await v.go('/statements/' + id);
  const tick = d.locator('input[type=checkbox]'), go = d.getByRole('button', { name: v.t('Confirm this part', 'Sahkan bahagian ini') }); await v.button('Confirm who said it', 'Sahkan siapa yang menuturkannya').click(); await tick.check(); await change(o, 2, 'Quite another thing.'); await go.click();
  await d.getByText('Quite another thing.').first().waitFor(); await d.getByTestId('agree-again').waitFor(); need(asks.length === 1 && await go.isDisabled(), 'the word is taken back'); await v.check('not confirmed'); await tick.check(); await go.click(); await gone(p, 'dialog[open]'); await p.getByTestId('speaker-settled').waitFor();
  await voice(2, 'Speaker 1'); const x = await make(v, 'read_back'), back = d.getByRole('button', { name: v.t('Send back', 'Kembalikan'), exact: true }); await v.go('/statements/' + x); await v.button('Send back for changes', 'Kembalikan untuk pembetulan').click(); await d.locator('input[value=text_wrong]').check(); await control('sign-all', { id: x }); await back.click();
  await d.getByText(v.t('Nothing was sent back', 'Tiada apa-apa dikembalikan')).waitFor(); need(backs.length === 1 && (await api(v, 'GET', '/statements/' + x)).data.status !== 'draft', 'signatures are not thrown away unseen'); await d.getByRole('button', { name: v.t('Cancel', 'Batal') }).click(); if (await v.button('Drop it', 'Buang').count()) await v.button('Drop it', 'Buang').click(); await gone(p, 'dialog[open]');
  // The words stay, but an answer rests on another passage now: the device is not handed over for that before he has seen it.
  const y = await make(v, 'read_back'), hands = sent(v, 'POST', /handover/); await v.go('/statements/' + y); await v.button('Hand the device to the witness', 'Serahkan peranti kepada saksi').waitFor(); await control('relink'); await v.button('Hand the device to the witness', 'Serahkan peranti kepada saksi').click();
  await p.getByTestId('quiet').filter({ hasText: v.t('Nothing was done.', 'Tiada apa-apa dilakukan.') }).filter({ hasText: v.t('Part 2', 'Bahagian 2') }).waitFor(); need(hands.length === 1 && await p.locator('.pad canvas').count() === 0, 'it is not sent again by itself'); await v.check('not handed over'); await v.button('Hand the device to the witness', 'Serahkan peranti kepada saksi').click(); await p.locator('.pad canvas').waitFor(); await o.close();
}, { as: 'badrul', widths: [1440] });

const certify = flow('B29f: certifying, reopening and disposing hold for what was on the screen', async (v, tag) => {
  const p = v.page, d = p.locator('dialog[open]'), go = d.locator('button[type=submit], .dialog-actions button').last(), words = sent(v, 'POST', /certify/), o = await second(v, 'badrul'); await deaf(v);
  // Somebody keeps a word in dispute. No word changes, so that nobody could tell from the text.
  await v.go(AT); await v.button('Certify', 'Sahkan').click(); const g = ((await api(o, 'GET', AT + '/segments')).data.items as { id: string; revision: number; words: { d?: boolean }[] }[]).find((x) => x.words.some((w) => w.d))!; ok(await api(o, 'PATCH', '/segments/' + g.id, { accept_words: true, expected_revision: g.revision }), 'settled by another person');
  await d.locator('input[type=checkbox]').check(); await d.locator('textarea, input:not([type=checkbox])').first().fill('Enough for this.'); await go.click(); await d.getByText(v.t('It was not certified.', 'Ia tidak disahkan.')).waitFor(); need(words.length === 1 && (await api(v, 'GET', AT)).data.status === 'needs_review', 'it is not sent again by itself'); await v.check('not certified'); await v.shot(tag + 'certify-again', false);
  await d.getByRole('button', { name: v.t('Cancel', 'Batal') }).click(); await v.button('Drop it', 'Buang').click(); await gone(p, 'dialog[open]');
  // A warning is answered while the question is open: its note belongs to what is certified.
  const item = '/items/' + I.slides; await control('item', { id: I.slides, set: { warnings: [] } }); await control('warn', { id: I.slides, code: 'chart_text_skipped', serious: false, params: {} }); await v.go(item); await v.button('Certify', 'Sahkan').click(); const w = ((await api(o, 'GET', item)).data.warnings as { id: string }[])[0]!; ok(await api(o, 'POST', item + '/warnings/' + w.id + '/acknowledge', { note: 'The chart was typed in by hand.' }), 'answered');
  await go.click(); await d.getByText('The chart was typed in by hand.').waitFor(); await d.getByTestId('look-again').waitFor(); need((await api(v, 'GET', item)).data.status === 'needs_review', 'not before he has read it'); await v.check('a note came meanwhile'); await looked(v); await go.click(); await gone(p, 'dialog[open]'); need((words.at(-1)!.warnings_read as string[]).join() === w.id, 'and names it');
  // Reopened and certified anew by others.
  await p.getByRole('tab', { name: v.t('Details', 'Butiran') }).click(); await v.button('Reopen', 'Buka semula').click(); await d.locator('textarea, input').first().fill('A name is wrong.'); await control('item', { id: I.slides, set: { certification: { id: 'another', note: null, open_marks: 0, self_certified: false } } }); await go.click(); await d.getByTestId('look-again').waitFor(); need((await api(v, 'GET', item)).data.status === 'certified', 'the newer one is not taken back unseen'); await v.check('certified anew'); await d.getByRole('button', { name: v.t('Cancel', 'Batal') }).click(); await v.button('Drop it', 'Buang').click(); await gone(p, 'dialog[open]');
  // Something in the item changes between the two steps of its destruction.
  const scan = '/items/' + I.scan; await v.go(scan + '?tab=details'); await v.button('Dispose', 'Lupuskan').click(); await d.locator('textarea').fill('Kept long enough by the rules.'); await go.click(); await d.locator('input').first().waitFor(); ok(await api(o, 'PATCH', scan, { title: 'Delivery note, needed for the appeal' }), 'renamed by another person');
  await prove(p); await d.getByTestId('agree-again').waitFor(); await d.getByText('needed for the appeal').waitFor(); need((await api(v, 'GET', scan)).data.status === 'needs_review', 'nothing is destroyed'); await v.check('not destroyed'); await v.shot(tag + 'dispose-again', false); await o.close();
}, { as: 'aisyah', widths: [1440] });

const strict = flow('B29g: the stand-in refuses what the server refuses', async (v) => {
  const id = await make(v, 'read_back'), g = await segsOf(v), s = (await api(v, 'GET', '/statements/' + id)).data as { version: number; header: object; blocks: object[] }, bad = async (method: string, path: string, body: object, what: string, code = 'invalid_request') => { const r = await api(v, method, path, body); need(r.code === code, what + ': ' + r.status + ' ' + r.code); };
  v.allowed.push(NET);
  await bad('PATCH', '/segments/' + g[2]!.id, { speaker: (await speakersOf(v)).find((x) => x.label !== g[2]!.speaker)!.label, expected_revision: g[2]!.revision }, 'a speaker without his number');
  await bad('POST', '/segments/' + g[2]!.id + '/merge-next', { expected_revision: g[2]!.revision }, 'joined to nothing named'); await bad('POST', '/segments/' + g[2]!.id + '/merge-next', { expected_revision: g[2]!.revision, next_id: g[3]!.id, expected_next_revision: 99 }, 'joined to another', 'seen_changed');
  await bad('PUT', AT + '/speakers', (await speakersOf(v)).map(({ revision, ...x }) => { void revision; return x; }), 'names without numbers'); await bad('POST', '/statements/' + id + '/return', { code: 'text_wrong', expected_version: s.version }, 'sent back without the signatures'); await bad('POST', '/statements/' + id + '/return', { code: 'text_wrong', expected_version: s.version, expected_signatures: 2 }, 'with others', 'seen_changed');
  await bad('POST', AT + '/exports', { format: 'evidence_pack', rendition_id: id }, 'a pack with a translation'); const same = await api(v, 'PATCH', '/segments/' + g[0]!.id, { accept_words: true, expected_revision: g[0]!.revision }), again = await api(v, 'PATCH', '/segments/' + g[0]!.id, { accept_words: true, expected_revision: same.data.revision }); need(again.data.revision === same.data.revision, 'keeping what nobody disputes changes nothing');
}, { as: 'badrul', widths: [1440] });

const looks = flow('A document says that looks can carry meaning, a recording does not', async (v, tag) => {
  const p = v.page, hint = p.getByTestId('looks'), doc = '/items/' + I.slides, before = v.t('compare with the original before you certify.', 'bandingkan dengan yang asal sebelum anda mengesahkannya.');
  await control('item', { id: I.slides, set: { warnings: [] } }); await v.go(doc); await hint.filter({ hasText: before }).waitFor(); await v.check('document'); await v.shot(tag + 'looks', false);
  await v.button('Certify', 'Sahkan').click(); const d = p.locator('dialog[open]'); await d.getByTestId('looks-certify').waitFor(); need(await d.locator('input[type=checkbox]').count() === 0, 'no tick more'); await v.check('certify a document'); await v.shot(tag + 'looks-certify', false);
  await d.locator('button[type=submit], .dialog-actions button').last().click(); await gone(p, 'dialog[open]'); await hint.waitFor(); need(!(await hint.innerText()).includes(before), 'not before what is done');
  await v.go(AT); await p.getByRole('tab', { name: v.t('Transcript', 'Transkrip') }).waitFor(); await v.button('Certify', 'Sahkan').click(); await d.waitFor(); need(await hint.count() + await d.getByTestId('looks-certify').count() === 0, 'nothing about looks at a recording');
}, { as: 'aisyah', widths: [1440, 360] });

const earlier = flow('What belongs to an earlier transcript is shown as that, and no file is made of it', async (v, tag) => {
  const p = v.page, note = p.getByTestId('earlier'), again = v.button('Translate again', 'Terjemah semula'), word = p.getByRole('button', { name: 'Word', exact: true }), doc = '/items/' + I.doc; v.allowed.push(/409/);
  await v.go(doc + '?tab=translation'); await p.locator('main form select').first().selectOption('ms'); await v.button('Translate', 'Terjemah').click(); await v.button('Make translated file', 'Buat fail terjemahan').click(); await v.link('Download translated file', 'Muat turun fail terjemahan').waitFor();
  await p.getByRole('tab', { name: v.t('Summary', 'Ringkasan') }).click(); await v.button('Summarise', 'Ringkaskan').click(); await p.locator('.points li').first().waitFor(); await control('new-pass', { id: I.doc });
  await note.waitFor(); need(await p.locator('.points li').count() > 0 && await p.locator('.points .source').count() === 0 && !(await p.locator('.points').innerText()).includes(v.t('No source', 'Tiada sumber')), 'read, without places that are not here'); await v.check('an earlier summary');
  await p.getByRole('tab', { name: v.t('Translation', 'Terjemahan') }).click(); await p.getByTestId('earlier-lines').waitFor(); await note.waitFor(); const shut = async () => need(await v.link('Download translated file', 'Muat turun fail terjemahan').count() + await p.locator('main a[href*="/renditions/"]').count() + await p.locator('.seg, .line').count() + await p.getByTestId('old-file').count() === 0, 'no file, and not beside the text'); await shut(); need(await p.getByTestId('earlier-lines').locator('li').count() > 0, 'it can be read'); await v.check('an earlier translation'); await v.shot(tag + 'earlier', false);
  await p.getByRole('tab', { name: v.t('Evidence', 'Bukti') }).click(); const pick = v.field('What to include', 'Apa yang dimasukkan'); await pick.selectOption({ index: 1 }); await note.waitFor(); need(await word.isDisabled() && await p.getByTestId('out-of-date').count() === 0, 'and there is no all the same'); await v.check('no export of it'); await v.shot(tag + 'earlier-evidence', false);
  const old = ((await api(v, 'GET', doc)).data.renditions as { id: string; kind: string; earlier: boolean }[]).filter((r) => r.earlier); need(old.length === 3 && (await api(v, 'POST', doc + '/exports', { format: 'docx', rendition_id: old.find((r) => r.kind === 'translation')!.id, allow_stale: true })).code === 'earlier_transcript', 'the stand-in refuses it like the server');
  await v.link('Go to the translation', 'Pergi ke terjemahan').click(); await again.click(); await p.locator('.seg.two').first().waitFor(); await gone(p, '[data-testid=earlier-lines]'); await p.getByTestId('earlier-file').waitFor(); await v.check('an earlier file'); await v.button('Make translated file again', 'Buat semula fail terjemahan').click(); await v.link('Download translated file', 'Muat turun fail terjemahan').waitFor(); need(await p.getByTestId('earlier-file').count() === 0, 'the new one is given out');
}, { as: 'badrul', widths: [1440, 360] });

const follows = flow('D-16: who changed only the words follows the speaker that another person names', async (v, tag) => {
  const p = v.page, puts = sent(v, 'PATCH', /segments/), area = p.locator('.seg-area'), theirs = p.getByTestId('theirs-speaker'), over = v.button('Save mine over it', 'Simpan teks saya'), o = await second(v);
  const give = async (n: number, label: string) => { const g = (await segsOf(o))[n]!; ok(await api(o, 'PATCH', '/segments/' + g.id, { speaker: label, expected_revision: g.revision, expected_speaker_revision: (await speakersOf(o)).find((s) => s.label === label)!.revision }), 'another speaker'); };
  const g = (await segsOf(v))[2]!, all = (await speakersOf(v)).map((s) => s.label), others = all.filter((x) => x !== g.speaker); await v.go(AT); const open = (n: number) => p.locator('.seg').nth(n).getByRole('button', { name: v.t(...edit) }).click();
  await open(2); await area.fill('Only the words.'); await give(2, others[0]!); await theirs.waitFor(); need(await p.locator('.seg.editing select').inputValue() === others[0], 'it follows'); await v.check('only the words'); await v.shot(tag + 'both-speakers', false); await over.click(); await gone(p, '.seg-area');
  const now = (await segsOf(v))[2]!; need(puts.length === 1 && !('speaker' in puts[0]!) && now.speaker === others[0] && now.text === 'Only the words.', 'saved at once, and the speaker stays: ' + JSON.stringify(puts));
  // Both chose another one.
  await open(2); await p.locator('.seg.editing select').selectOption(g.speaker); const third = all.find((x) => x !== g.speaker && x !== others[0]); if (third) { await give(2, third); await theirs.filter({ hasText: v.t('You chose:', 'Anda memilih:') }).waitFor(); await v.check('both chose'); }
  await p.locator('.seg.editing .btn').first().click(); await gone(p, '.seg-area'); need((await segsOf(v))[2]!.speaker === g.speaker && typeof puts.at(-1)!.expected_speaker_revision === 'number', 'mine, as I saw him'); await o.close();
}, { as: 'badrul', widths: [1440, 360] });

const remake = flow('D-19: a new file does not repeat an agreement that is gone', async (v) => {
  const p = v.page, box = p.getByTestId('out-of-date'), tick = box.locator('input[type=checkbox]'), again = v.button('Make a new one', 'Buat yang baharu'), asks = sent(v, 'POST', /exports/), o = await second(v);
  await v.go(AT + '?tab=translation'); await p.locator('main form select').selectOption('en'); await v.button('Translate', 'Terjemah').click(); await p.locator('.seg.two').first().waitFor(); await change(o, 2, 'Something else was said.');
  await v.go(AT + '?tab=evidence'); await v.field('What to include', 'Apa yang dimasukkan').selectOption({ index: 1 }); await tick.check(); await p.getByRole('button', { name: 'Word', exact: true }).click(); await p.getByText(/OUT-OF-DATE \S+\.docx/).first().waitFor({ timeout: 15_000 });
  await change(o, 3, 'And this as well.'); await p.getByTestId('older').first().waitFor(); await box.getByTestId('agree-again').waitFor(); need(await again.count() === 0 && asks.length === 1, 'it is not offered without the tick'); await v.check('the agreement is gone');
  await tick.check(); await again.click(); await p.waitForTimeout(500); need(JSON.stringify(asks.map((x) => [x.format, x.allow_stale])) === '[["docx",true],["docx",true]]', 'with a new tick it is'); await o.close();
}, { as: 'badrul', widths: [1440] });

const meanwhile = flow('D-13: one letter typed while a dialog is saving is not dropped without a question', async (v) => {
  const p = v.page, d = p.locator('dialog[open]'), box = p.locator('.speaker-row input').nth(1), keep = v.button('Keep editing', 'Terus menyunting'), open = () => p.locator('.speakers button').click(); await v.go(AT);
  let bad = false; await p.route('**/speakers', async (r) => { await new Promise((f) => setTimeout(f, 900)); if (bad) await r.abort(); else await r.continue(); });
  await open(); await box.fill('First'); await v.button('Save names', 'Simpan nama').click(); const got = p.waitForResponse((r) => r.url().endsWith('/speakers')); await box.press('End'); await box.pressSequentially('X'); await got; await p.waitForTimeout(500);
  await p.keyboard.press('Escape'); await keep.click(); need(await box.inputValue() === 'FirstX', 'it is still there'); await v.button('Save names', 'Simpan nama').click(); await gone(p, 'dialog[open]'); need((await speakersOf(v))[1]!.name === 'FirstX', 'and is saved next');
  // Back to what was sent, but that was refused: it is not saved either.
  bad = true; v.allowed.push(NET); await open(); await box.fill('Second'); await v.button('Save names', 'Simpan nama').click(); await box.press('End'); await box.pressSequentially('Y'); await d.locator('.notice.danger').waitFor(); await box.press('Backspace'); await p.keyboard.press('Escape'); await keep.click(); need(await box.inputValue() === 'Second', 'asked, because nothing was saved');
  await p.keyboard.press('Escape'); await v.button('Drop it', 'Buang').click(); await gone(p, 'dialog[open]'); await open(); await p.keyboard.press('Escape'); await gone(p, 'dialog[open]');
}, { as: 'badrul', widths: [1440, 360] });

const kept = flow('B-41: an earlier translation, summary and list of facts can still be opened after a new one was made', async (v, tag) => {
  const p = v.page, doc = '/items/' + I.doc, words = 'Birch corrected in March', note = p.getByTestId('earlier'), pick = p.getByTestId('versions').locator('select'), old = p.getByTestId('earlier-lines'), tab = (en: string, ms: string) => p.getByRole('tab', { name: v.t(en, ms) }).click();
  const all = async (kind: string) => ((await api(v, 'GET', doc)).data.renditions as { id: string; kind: string; created_at: string }[]).filter((r) => r.kind === kind).sort((a, b) => a.created_at.localeCompare(b.created_at));
  const shut = async () => need(await v.link('Download translated file', 'Muat turun fail terjemahan').count() + await v.button('Make translated file', 'Buat fail terjemahan').count() + await p.locator('main a[href*="/renditions/"]').count() + await p.locator('.seg').count() === 0, 'to be read only, without a file');
  await v.go(doc + '?tab=translation'); await p.locator('main form select').first().selectOption('ms'); await v.button('Translate', 'Terjemah').click(); await p.locator('.seg.two').first().waitFor(); need(await pick.count() === 0, 'one alone is no choice'); await control('touch-line', { at: 0, text: words });
  await tab('Summary', 'Ringkasan'); await v.button('Summarise', 'Ringkaskan').click(); await p.locator('.points li').first().waitFor(); await tab('Facts', 'Fakta'); await p.locator('main form button[type=submit]').click(); await p.locator('main form').waitFor({ state: 'hidden' }); await p.locator('.machine-note').waitFor();
  await control('new-pass', { id: I.doc }); const [first] = await all('translation');
  // A new one of each. What was made before is not replaced by it.
  await tab('Translation', 'Terjemahan'); await v.button('Translate again', 'Terjemah semula').click(); await p.locator('.seg.two').first().waitFor(); need(await p.getByText(words).count() === 0, 'the newest is shown');
  await tab('Evidence', 'Bukti'); await v.field('What to include', 'Apa yang dimasukkan').selectOption(first!.id); await v.link('Go to the translation', 'Pergi ke terjemahan').click();
  await old.getByText(words).waitFor(); await note.waitFor(); await shut(); await v.check('the one that the link names'); await v.shot(tag + 'earlier-kept', false);
  await p.reload(); await old.getByText(words).waitFor(); await note.waitFor(); await shut(); await v.button('Show the newest', 'Tunjukkan yang terbaharu').click(); await p.locator('.seg.two').first().waitFor(); need(await old.count() + await note.count() === 0, 'back to the newest');
  // Not of an earlier transcript, but not the newest either.
  await v.button('Make translated file', 'Buat fail terjemahan').waitFor(); const second = (await all('translation')).at(-1)!; ok(await api(v, 'POST', doc + '/renditions', { kind: 'translation', language: 'ms' }), 'another'); await pick.locator('option').nth(2).waitFor({ state: 'attached' }); await pick.selectOption(second.id);
  await p.getByTestId('not-newest').waitFor(); await old.waitFor(); await shut(); need(await note.count() === 0, 'it is of this transcript'); await v.check('not the newest');
  for (const [en, ms, kind] of [['Summary', 'Ringkasan', 'summary'], ['Facts', 'Fakta', 'extraction']] as const) {
    await tab(en, ms); await note.waitFor(); await p.locator('details.again summary').click(); await p.locator('details.again button[type=submit]').click(); await pick.waitFor(); await p.locator('.machine-note').waitFor(); await gone(p, '[data-testid=earlier]');
    const [one] = await all(kind); await pick.selectOption(one!.id); await note.waitFor(); await p.reload(); await note.waitFor(); need(await pick.inputValue() === one!.id && await p.locator('main .source').count() === 0 && await p.locator('details.again').count() === 0, 'the same one after loading again'); await v.check('an earlier ' + kind);
  }
}, { as: 'badrul', widths: [1440, 360] });
const marks = flow('D-20: an earlier translation keeps the marks of its own lines, and the way to them', async (v, tag) => {
  const p = v.page, pick = p.getByTestId('versions').locator('select'), old = p.getByTestId('earlier-lines'), has = (id: string) => p.getByTestId(id), row = (n: number) => old.locator('li').nth(n - 1), words = async (n: number, text: string) => { const l = p.locator('.seg.two').nth(n - 1); await l.getByRole('button', { name: v.t('Correct this translation', 'Betulkan terjemahan ini') }).click(); await p.locator('.line-edit textarea').fill(text); await v.button('Save translation', 'Simpan terjemahan').click(); await gone(p, '.line-edit'); };
  const o = await second(v), made = async () => (await api(v, 'GET', AT)).data.renditions as { id: string; kind: string; status: string }[], again = async () => { const n = (await made()).length; await v.button('Translate again', 'Terjemah semula').click(); await until(async () => { const l = await made(); return l.length > n && l.every((r) => r.status === 'done'); }, 'made again', 15_000); };
  await v.go(AT + '?tab=translation'); await p.locator('main form select').selectOption('en'); await v.button('Translate', 'Terjemah').click(); await p.locator('.seg.two').first().waitFor(); await words(4, 'Written by a person.'); await change(o, 3, 'Passage four, changed.'); await v.button('Translate again', 'Terjemah semula').waitFor(); await again();
  // The second one: a correction that was left, other numbers, and a line whose original changes afterwards.
  const chosen = (await made()).filter((r) => r.kind === 'translation').at(-1)!.id; await control('odd-numbers', { at: [2] }); await change(o, 2, 'Changed at 9000.'); await p.reload(); await has('old-line').waitFor(); await has('left-line').waitFor();
  // The same line can be named for both.
  const both = p.locator('.seg.two').nth(1); need(await both.getByTestId('odd-numbers').count() === 1, 'other numbers'); await change(o, 1, 'Changed as well.'); await both.getByTestId('old-line').waitFor(); need(await both.getByTestId('odd-numbers').count() === 1, 'the numbers are still named'); await again();
  await pick.selectOption(chosen); await p.reload(); await old.waitFor(); need(await pick.inputValue() === chosen, 'the one that the address names');
  need(await row(2).getByTestId('odd-numbers').count() === 1 && await row(3).getByTestId('old-line').count() === 1 && await row(4).getByTestId('left-line').count() === 1 && await old.locator('.seg-note').count() === 4, 'each mark on its line: ' + await old.locator('.seg-note').count()); await v.check('marks of an earlier version'); await v.shot(tag + 'earlier-marks', false);
  for (const [list, n] of [['odd-list', 2], ['left-list', 4]] as const) { const b = has(list).getByRole('button', { name: v.t('Passage ', 'Petikan ') + n, exact: true }); await b.focus(); await p.keyboard.press('Enter'); await until(() => row(n).evaluate((e) => e === document.activeElement && e.getBoundingClientRect().top >= 0 && e.getBoundingClientRect().bottom <= innerHeight), 'it leads to its own line ' + n); }
  await v.shot(tag + 'earlier-line', false);
  need(await v.button('Correct this translation', 'Betulkan terjemahan ini').count() === 0, 'still to be read only');
  await control('new-pass', { id: AT.split('/').at(-1)! }); await p.reload(); await p.getByTestId('earlier').waitFor(); await old.waitFor(); need(await old.getByTestId('old-line').count() === 2 && await old.locator('.seg-note').count() === 4, 'the marks stay after a new transcript: ' + await old.locator('.seg-note').count()); await o.close();
}, { as: 'badrul', widths: [1440, 360] });

const current = flow('D-21: a change of the transcript marks the open translation, summary and facts at once, and drafts stay', async (v, tag) => {
  const p = v.page, o = await second(v), mark = p.getByTestId('old-line'), box = p.locator('.line-edit textarea'), at = async (n: number) => mark.count().then((c) => c === n), tab = (en: string, ms: string) => p.getByRole('tab', { name: v.t(en, ms) }).click();
  await v.go(AT + '?tab=translation'); await p.locator('main form select').selectOption('en'); await v.button('Translate', 'Terjemah').click(); await p.locator('.seg.two').first().waitFor();
  await p.locator('.seg.two').nth(0).getByRole('button', { name: v.t('Correct this translation', 'Betulkan terjemahan ini') }).click(); await box.fill('Not saved yet.');
  await change(o, 2, 'Changed at 9000.'); await until(() => at(1), 'marked without loading the page again'); await p.locator('.seg.two').nth(2).filter({ has: mark }).waitFor();
  // It is out of date already, and still the next line is marked as well.
  await change(o, 3, 'And this one.'); await until(() => at(2), 'and the next one'); need(await box.inputValue() === 'Not saved yet.', 'what was typed stays'); await v.check('marked at once'); await v.shot(tag + 'marked-at-once', false);
  await v.button('Save translation', 'Simpan terjemahan').click(); await gone(p, '.line-edit'); await p.locator('.seg.two').nth(0).getByText('Not saved yet.').waitFor();
  // By the person himself, on the page of the transcript.
  await tab('Transcript', 'Transkrip'); await p.locator('.seg').nth(1).getByRole('button', { name: v.t(...edit) }).click(); await p.locator('.seg-area').fill('My own change.'); await v.button('Save passage', 'Simpan petikan').click(); await gone(p, '.seg-area'); await tab('Translation', 'Terjemahan'); await until(() => at(3), 'after his own change');
  for (const [en, ms, kind] of [['Summary', 'Ringkasan', 'summary'], ['Facts', 'Fakta', 'extraction']] as const) {
    await tab(en, ms); await p.locator('main form button[type=submit]').click(); await p.locator('.machine-note').waitFor(); const id = ((await api(v, 'GET', AT)).data.renditions as { id: string; kind: string }[]).find((r) => r.kind === kind)!.id;
    const asked = p.waitForRequest((r) => r.method() === 'GET' && r.url().endsWith('/renditions/' + id), { timeout: 8000 }); await change(o, 5, 'Changed for ' + kind); await asked;
  }
  await o.close();
}, { as: 'badrul', widths: [1440, 360] });

export const SEEN: Flow[] = [marks, current, kept, line, passage, names, statement, unknown, certify, strict, looks, earlier, follows, remake, meanwhile];
