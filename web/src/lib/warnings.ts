import { num } from './format';
import { say } from './i18n';
import type { Capture, SourceWarning } from './types';

/** Where in the source to look: a time in a recording, a page of a document, or a slide. */
export type Spot = { ms: number } | { page: number } | { slide: number } | /** A passage, counted from 1. */ { line: number };
/** Whether a passage of a document stands on that page or slide. */
export const isAt = (s: { page: number } | { slide: number }, locator: string | null) => new RegExp('^' + ('page' in s ? 'page' + s.page : 'slide' + s.slide) + '(\\D|$)').test(locator ?? '');
export interface Told { what: string; todo: string }

const numbers = (x: unknown): number[] => (Array.isArray(x) ? x.filter((v): v is number => typeof v === 'number' && Number.isFinite(v)) : typeof x === 'number' ? [x] : []);
const starts = (x: unknown): number[] => (Array.isArray(x) ? x.map((r: unknown) => (Array.isArray(r) ? r[0] as unknown : r)).filter((v): v is number => typeof v === 'number' && Number.isFinite(v)) : []);
/** A figure may come as a number or as the list it counts. */
const count = (x: unknown): number | null => (Array.isArray(x) ? x.length : typeof x === 'number' && Number.isFinite(x) ? x : null);

/** 74 s is "1 min 14 s": exact, because here the difference matters. */
export function exactLength(ms: number): string {
  const s = Math.max(0, Math.round(ms / 1000)), h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60);
  return (h ? h + say(' h ', ' j ') : '') + (h || m ? m + ' min ' : '') + (s % 60) + ' s';
}
/** What a device says about sound that is not there. The places are those where it noticed. */
const lostSound = (n: number, ms: number | undefined) => say((ms ? 'about ' + exactLength(ms) + ' of sound' : 'sound') + ' is missing or silent, noticed at ' + places(n), (ms ? 'kira-kira ' + exactLength(ms) + ' bunyi' : 'bunyi') + ' tiada atau senyap, dikesan di ' + places(n));
/** "page 3", "pages 2, 3 and 5"; a long list is cut short. */
const pages = (list: number[]) => (list.length ? listed(list, 'page', 'pages', 'halaman') : say('some pages', 'beberapa halaman'));
function listed(list: number[], one: string, many: string, ms: string): string {
  const shown = list.slice(0, 8).map(String), more = list.length - shown.length;
  const last = more ? say(more + ' more', more + ' lagi') : shown.length > 1 ? shown.pop()! : '';
  return say(list.length === 1 ? one : many, ms) + ' ' + shown.join(', ') + (last ? say(' and ', ' dan ') + last : '');
}
const places = (n: number | null) => (n === null ? say('some places', 'beberapa tempat') : n === 1 ? say('1 place', '1 tempat') : say(num(n) + ' places', num(n) + ' tempat'));

/** "sheet3/rows4-9" is "sheet 3, rows 4 to 9". Sheets and slides come as numbers, because a name can itself be a secret. */
function hiddenAt(x: unknown): string {
  const list = (Array.isArray(x) ? x : []).flatMap((v) => {
    const m = /^(sheet|slide)(\d+)(?:\/(rows|columns)(\d+)(?:-(\d+))?)?$/.exec(String(v));
    if (!m) return [];
    const at = (m[1] === 'sheet' ? say('sheet ', 'helaian ') : say('slide ', 'slaid ')) + m[2];
    if (!m[3]) return [at];
    const name = (n: string) => (m[3] === 'columns' ? letters(Number(n)) : n), many = m[5] && m[5] !== m[4];
    return [at + ', ' + (m[3] === 'rows' ? say(many ? 'rows ' : 'row ', 'baris ') : say(many ? 'columns ' : 'column ', 'lajur ')) + name(m[4]!) + (many ? say(' to ', ' hingga ') + name(m[5]!) : '')];
  });
  const more = list.length - 8;
  return list.length ? ': ' + list.slice(0, 8).join('; ') + (more > 0 ? say(' and ' + more + ' more', ' dan ' + more + ' lagi') : '') : '';
}
/** Column 28 is AB, as in a spreadsheet. */
const letters = (n: number): string => (n < 1 ? '' : letters(Math.floor((n - 1) / 26)) + String.fromCharCode(65 + ((n - 1) % 26)));

export function tell(w: Pick<SourceWarning, 'code' | 'params'>): Told {
  const p = w.params;
  switch (w.code) {
    case 'media_incomplete': {
      const all = numbers(p.expected_ms)[0], got = numbers(p.decoded_ms)[0];
      return {
        what: say('This recording appears to be damaged.', 'Rakaman ini nampaknya rosak.') + (all !== undefined && got !== undefined ? say(' ' + exactLength(got) + ' of ' + exactLength(all) + ' could be read.', ' Hanya ' + exactLength(got) + ' daripada ' + exactLength(all) + ' dapat dibaca.') : say(' Only part of it could be read.', ' Hanya sebahagian dapat dibaca.')),
        todo: say('What was said after that is not in the text. If there is another copy of the recording, add that one.', 'Apa yang dituturkan selepas itu tiada dalam teks. Jika ada salinan lain rakaman ini, tambah salinan itu.'),
      };
    }
    case 'media_damaged': return {
      what: say('The sound is damaged in ' + places(count(p.gaps)) + '.', 'Bunyi rosak di ' + places(count(p.gaps)) + '.'),
      todo: say('Words may be missing there. Listen around each place, and use another copy of the recording if there is one.', 'Mungkin ada perkataan yang hilang di situ. Dengar di sekitar setiap tempat, dan guna salinan lain rakaman jika ada.'),
    };
    case 'earlier_interruption_reported': {
      const n = count(p.missing) ?? 0, ms = numbers(p.missing_ms)[0], many = (count(p.earlier) ?? 1) > 1;
      const said = [n > 0 ? lostSound(n, ms) : '', p.ended_by_itself === true ? say('it ended by itself', 'ia terhenti sendiri') : ''].filter(Boolean).join(say(', and ', ', dan '));
      return {
        what: say(many ? num(count(p.earlier)!) + ' earlier uploads of this recording came with a report of an interruption' : 'An earlier upload of this recording came with a report of an interruption', many ? num(count(p.earlier)!) + ' muat naik terdahulu bagi rakaman ini disertai laporan gangguan' : 'Muat naik terdahulu bagi rakaman ini disertai laporan gangguan') + (said ? say(many ? '. The latest said: ' : ': ', many ? '. Yang terkini menyatakan: ' : ': ') + said : '') + '.',
        todo: (p.report_given === true ? say('This upload came with a different report. ', 'Muat naik ini disertai laporan yang berbeza. ') : p.report_given === false ? say('This upload came without a report. ', 'Muat naik ini tidak disertai laporan. ') : '') + say('Ask whoever sent it why it was sent again and which is right, and note the answer.', 'Tanya orang yang menghantarnya mengapa ia dihantar semula dan yang mana betul, dan catat jawapannya.'),
      };
    }
    case 'recording_length_differs': {
      const said = numbers(p.reported_ms)[0], real = numbers(p.measured_ms)[0], known = said !== undefined && real !== undefined, longer = known && real > said;
      return {
        what: !known ? say('The recording is longer or shorter than the device reported.', 'Rakaman ini lebih panjang atau lebih pendek daripada yang dilaporkan oleh peranti.')
          : say('The recording is ' + (longer ? 'longer' : 'shorter') + ' than the device reported: it lasts ' + exactLength(real) + ', and by the report it should last ' + exactLength(said) + '.', 'Rakaman ini lebih ' + (longer ? 'panjang' : 'pendek') + ' daripada yang dilaporkan oleh peranti: tempohnya ' + exactLength(real) + ', sedangkan mengikut laporan ia sepatutnya ' + exactLength(said) + '.'),
        todo: say('The file may have been changed, or the clock of the device was set while it recorded.', 'Fail mungkin telah diubah, atau jam peranti ditetapkan semula semasa merakam.') + (p.pauses_known === false ? say(' The device did not say how long it was paused.', ' Peranti tidak menyatakan berapa lama ia dijeda.') : '') + say(' Ask whoever recorded it, and note the answer.', ' Tanya orang yang merakamnya, dan catat jawapannya.'),
      };
    }
    case 'recording_interrupted': {
      const n = count(p.missing) ?? 0, ms = numbers(p.missing_ms)[0];
      const lost = n > 0 ? lostSound(n, ms) : '', itself = p.ended_by_itself === true ? say('the recording ended by itself', 'rakaman terhenti sendiri') : '';
      return {
        what: say('The recording device reported: ', 'Peranti rakaman melaporkan: ') + ([lost, itself].filter(Boolean).join(say(', and ', ', dan ')) || say('the recording was interrupted', 'rakaman terganggu')) + '.',
        todo: say('What is missing can be spread in short pieces over the time before each place. It is not in the text, nor is what was said after the end, and Echoes cannot check what the device reports. Ask the people who were there, and note what is missing.', 'Apa yang hilang mungkin berlaku sedikit demi sedikit dalam tempoh sebelum setiap tempat. Ia tiada dalam teks, begitu juga apa yang dituturkan selepas rakaman tamat, dan Echoes tidak dapat menyemak laporan peranti itu. Tanya orang yang hadir, dan catat apa yang tiada.'),
      };
    }
    case 'second_model_heard_more': return {
      what: say('The second model heard speech that is missing from this text, in ' + places(count(p.ranges)) + '.', 'Model kedua mendengar pertuturan yang tiada dalam teks ini, di ' + places(count(p.ranges)) + '.'),
      todo: say('Listen there and add what was said.', 'Dengar di situ dan tambah apa yang dituturkan.'),
    };
    case 'words_stretched': {
      const n = count(p.ranges);
      return {
        what: say('In ' + places(n) + ' the speech model spread a single word over more than 30 seconds. The passage there shows only the first 30 seconds.', 'Di ' + places(n) + ', model pertuturan meregangkan satu perkataan melebihi 30 saat. Petikan di situ hanya menunjukkan 30 saat pertama.'),
        todo: say('Other words may be missing. Listen to the whole stretch and add what was said.', 'Mungkin ada perkataan lain yang hilang. Dengar keseluruhan bahagian itu dan tambah apa yang dituturkan.'),
      };
    }
    case 'join_uncertain': return {
      what: say('A long recording is transcribed in parts that overlap. In ' + places(count(p.at_ms)) + ' two parts disagree about what was said.', 'Rakaman panjang ditranskripsi dalam bahagian yang bertindih. Di ' + places(count(p.at_ms)) + ', dua bahagian tidak sepadan tentang apa yang dituturkan.'),
      todo: say('Some words may appear twice there, or be missing. Listen and correct the text.', 'Sesetengah perkataan mungkin muncul dua kali di situ, atau hilang. Dengar dan betulkan teks.'),
    };
    case 'other_audio_tracks': {
      const n = count(p.tracks);
      return {
        what: n === 1 ? say('This file has 1 more sound track, which was not transcribed.', 'Fail ini mempunyai 1 lagi trek bunyi yang tidak ditranskripsi.')
          : say('This file has ' + (n === null ? 'other' : num(n) + ' more') + ' sound tracks, which were not transcribed.', 'Fail ini mempunyai ' + (n === null ? 'trek bunyi lain' : num(n) + ' lagi trek bunyi') + ' yang tidak ditranskripsi.'),
        todo: say('They may hold another speaker or an interpreter. If you need them, save each as its own file and add it.', 'Trek itu mungkin mengandungi penutur lain atau jurubahasa. Jika perlu, simpan setiap satu sebagai fail berasingan dan tambah.'),
      };
    }
    case 'text_layer_unreliable': return {
      what: say('The text stored in this file does not seem to match what is seen on ' + pages(numbers(p.pages)) + '.', 'Teks yang tersimpan dalam fail ini nampaknya tidak sepadan dengan apa yang dilihat pada ' + pages(numbers(p.pages)) + '.'),
      todo: say('Compare it with the original file, and correct what is wrong.', 'Bandingkan dengan fail asal, dan betulkan yang salah.'),
    };
    case 'text_layer_from_scan': return {
      what: say('The text on ' + pages(numbers(p.pages)) + ' was made by a scanner or copier, not typed. Stamps and handwriting there were not read.', 'Teks pada ' + pages(numbers(p.pages)) + ' dibuat oleh pengimbas atau mesin salin, bukan ditaip. Cop dan tulisan tangan di situ tidak dibaca.'),
      todo: say('Compare it with the original file, correct what is wrong and add what is missing.', 'Bandingkan dengan fail asal, betulkan yang salah dan tambah apa yang tiada.'),
    };
    case 'speech_without_words': return {
      what: say('Someone seems to be speaking in ' + places(count(p.ranges)) + ', but no words could be made out.', 'Seseorang nampaknya bercakap di ' + places(count(p.ranges)) + ', tetapi tiada perkataan dapat dikenal pasti.'),
      todo: say('The text says nothing about it. Listen there and add what was said.', 'Teks tidak menyebut apa-apa tentangnya. Dengar di situ dan tambah apa yang dituturkan.'),
    };
    case 'faint_words_unsure': return {
      what: say('The sound is very faint in ' + places(count(p.ranges)) + '. The words there came only when that stretch was sent by itself, and a model can make up words from faint sound.', 'Bunyi sangat perlahan di ' + places(count(p.ranges)) + '. Perkataan di situ hanya diperoleh apabila bahagian itu dihantar secara berasingan, dan model boleh mereka-reka perkataan daripada bunyi yang perlahan.'),
      todo: say('Listen there, and take out what you cannot hear.', 'Dengar di situ, dan keluarkan apa yang tidak dapat anda dengar.'),
    };
    case 'no_words_found': return { what: say('No words were found in this file. It holds pictures.', 'Tiada perkataan ditemui dalam fail ini. Fail ini mengandungi gambar.'), todo: say('Check the original file.', 'Semak fail asal.') };
    case 'page_images_not_read': return {
      what: say('There are pictures that were not read on ' + pages(numbers(p.pages)) + '.', 'Ada gambar yang tidak dibaca pada ' + pages(numbers(p.pages)) + '.'),
      todo: say('Words inside them are missing here. Look at the original file.', 'Perkataan di dalamnya tiada di sini. Lihat fail asal.'),
    };
    case 'text_not_read': {
      const n = count(p.count);
      return {
        what: n === 1 ? say('1 piece of text in this file could not be taken over. It is missing here.', '1 bahagian teks dalam fail ini tidak dapat diambil. Ia tiada di sini.')
          : say((n === null ? 'Some' : num(n)) + ' pieces of text in this file could not be taken over. They are missing here.', (n === null ? 'Beberapa' : num(n)) + ' bahagian teks dalam fail ini tidak dapat diambil. Semuanya tiada di sini.'),
        todo: say('Compare the original file with the text here from beginning to end, and add what is missing.', 'Bandingkan fail asal dengan teks di sini dari awal hingga akhir, dan tambah apa yang tiada.'),
      };
    }
    case 'cues_damaged': {
      const n = count(p.count), at = numbers(p.lines);
      return {
        what: (n === 1 ? say('1 subtitle in this file has a time that is missing or cannot be right', '1 sari kata dalam fail ini mempunyai masa yang tiada atau tidak mungkin betul')
          : say((n === null ? 'Some' : num(n)) + ' subtitles in this file have times that are missing or cannot be right', (n === null ? 'Beberapa' : num(n)) + ' sari kata dalam fail ini mempunyai masa yang tiada atau tidak mungkin betul')) + (at.length ? say(', at ', ', pada ') + listed(at, 'line', 'lines', 'baris') + say(' of the file', ' dalam fail') : '') + say('. The words were read; their times here are an estimate.', '. Perkataannya telah dibaca; masanya di sini ialah anggaran.'),
        todo: say('Open the file in a text editor, look at these places, and check the words and times there.', 'Buka fail dalam penyunting teks, lihat tempat ini, dan semak perkataan serta masanya.'),
      };
    }
    case 'drawings_not_read': return {
      what: say('There are drawings that were not read on ' + pages(numbers(p.pages)) + ', such as a signature or a remark written by hand.', 'Ada lukisan yang tidak dibaca pada ' + pages(numbers(p.pages)) + ', contohnya tandatangan atau catatan tulisan tangan.'),
      todo: say('Look at them in the original, and note what matters.', 'Lihat lukisan itu dalam fail asal, dan catat apa yang penting.'),
    };
    case 'marks_not_decided': return {
      what: say('There are boxes or marks on ' + pages(numbers(p.pages)) + ', in ' + places(count(p.count)) + '. Echoes does not decide whether something is ticked, crossed out or circled.', 'Ada kotak atau tanda pada ' + pages(numbers(p.pages)) + ', di ' + places(count(p.count)) + '. Echoes tidak menentukan sama ada sesuatu ditanda, dipotong atau dibulatkan.'),
      todo: say('Compare them with the original. A mark can change which answer counts.', 'Bandingkan dengan fail asal. Satu tanda boleh mengubah jawapan yang terpakai.'),
    };
    case 'tables_unsure': return {
      what: say('A table on ' + pages(numbers(p.pages)) + ' could not be read with certainty. A figure there may stand in the wrong column.', 'Jadual pada ' + pages(numbers(p.pages)) + ' tidak dapat dibaca dengan pasti. Angka di situ mungkin berada dalam lajur yang salah.'),
      todo: say('Compare the rows with the original.', 'Bandingkan baris itu dengan fail asal.'),
    };
    case 'table_continues': return {
      what: say('A table goes on over ' + pages(numbers(p.pages)) + ', where its column names are not printed again.', 'Jadual bersambung pada ' + pages(numbers(p.pages)) + ', dan nama lajurnya tidak dicetak semula di situ.'),
      todo: say('Look for the column names on the page where the table starts. The columns are in the same order.', 'Lihat nama lajur pada halaman tempat jadual bermula. Susunan lajurnya sama.'),
    };
    case 'looks_not_decided': {
      const at = numbers(p.paragraphs);
      return {
        what: say('This file has form fields, scripts or styles that can change how the words look, in ' + places(count(p.count)), 'Fail ini mempunyai medan borang, skrip atau gaya yang boleh mengubah rupa perkataan, di ' + places(count(p.count))) + (at.length ? ': ' + listed(at, 'paragraph', 'paragraphs', 'perenggan') + '.' : say('. They can be about any part of the file.', '. Ia boleh melibatkan mana-mana bahagian fail.')) + say(' A browser may show the words differently, also hidden or struck out.', ' Pelayar mungkin memaparkan perkataan secara berlainan, juga tersembunyi atau dipotong.'),
        todo: say('Compare the text with the original as it looks in a browser.', 'Bandingkan teks ini dengan rupa fail asal dalam pelayar.'),
      };
    }
    case 'cells_not_decided': {
      const n = count(p.count);
      return {
        what: (n === 1 ? say('Colours, a rule or a number format in this workbook can hide 1 cell, strike it out or show it with other words', 'Warna, peraturan atau format nombor dalam buku kerja ini boleh menyembunyikan 1 sel, memotongnya atau memaparkannya dengan perkataan lain')
          : say('Colours, rules or number formats in this workbook can hide ' + (n === null ? 'some' : num(n)) + ' cells, strike them out or show them with other words', 'Warna, peraturan atau format nombor dalam buku kerja ini boleh menyembunyikan ' + (n === null ? 'beberapa' : num(n)) + ' sel, memotongnya atau memaparkannya dengan perkataan lain')) + hiddenAt(p.places) + '.',
        todo: say('Open the workbook and compare these cells with the text here.', 'Buka buku kerja itu dan bandingkan sel ini dengan teks di sini.'),
      };
    }
    case 'formulas_not_judged': {
      const n = count(p.count);
      return {
        what: (n === 1 ? say('1 formula compares cells in a way that Echoes cannot follow, so its result can change through the translation', '1 formula membandingkan sel dengan cara yang tidak dapat diikuti oleh Echoes, jadi hasilnya boleh berubah kerana terjemahan')
          : say((n === null ? 'Some' : num(n)) + ' formulas compare cells in a way that Echoes cannot follow, so their results can change through the translation', (n === null ? 'Beberapa' : num(n)) + ' formula membandingkan sel dengan cara yang tidak dapat diikuti oleh Echoes, jadi hasilnya boleh berubah kerana terjemahan')) + hiddenAt(p.places) + '.',
        todo: say('Open the translated workbook, let it work out its formulas, and compare these results with the original.', 'Buka buku kerja terjemahan, biarkan formulanya dikira, dan bandingkan hasil ini dengan fail asal.'),
      };
    }
    case 'lines_not_translated': {
      const n = count(p.count);
      return {
        what: n === 1 ? say('1 passage is left in the source language, because its translation did not keep what is filled in or ticked there.', '1 petikan dibiarkan dalam bahasa asal, kerana terjemahannya tidak mengekalkan apa yang diisi atau ditanda di situ.')
          : say((n === null ? 'Some' : num(n)) + ' passages are left in the source language, because their translation did not keep what is filled in or ticked there.', (n === null ? 'Beberapa' : num(n)) + ' petikan dibiarkan dalam bahasa asal, kerana terjemahannya tidak mengekalkan apa yang diisi atau ditanda di situ.'),
        todo: say('Correct the translation of these passages, then make the file again.', 'Betulkan terjemahan petikan ini, kemudian buat semula fail itu.'),
      };
    }
    case 'ticks_to_compare': {
      const n = count(p.count);
      return {
        what: n === 1 ? say('1 passage of the translated file has several answers beside boxes.', '1 petikan dalam fail terjemahan mempunyai beberapa jawapan di sebelah kotak.')
          : say((n === null ? 'Some' : num(n)) + ' passages of the translated file have several answers beside boxes.', (n === null ? 'Beberapa' : num(n)) + ' petikan dalam fail terjemahan mempunyai beberapa jawapan di sebelah kotak.'),
        todo: say('Compare with the original that each tick stands beside the right answer.', 'Bandingkan dengan dokumen asal bahawa setiap tanda berada di sebelah jawapan yang betul.'),
      };
    }
    case 'file_repaired': return {
      what: say('This PDF is damaged. It was read as far as possible, and parts of it may be missing here.', 'PDF ini rosak. Ia dibaca setakat yang boleh, dan sebahagiannya mungkin tiada di sini.'),
      todo: say('Ask for an undamaged copy. If there is none, compare every page of the original with the text here.', 'Minta salinan yang tidak rosak. Jika tiada, bandingkan setiap halaman asal dengan teks di sini.'),
    };
    case 'descriptions_not_read': {
      const n = count(p.count);
      return { what: n === 1 ? say('1 text that is not part of the page itself was not read, such as the description of a picture, a hint in an empty field or the words on a button.', '1 teks yang bukan sebahagian daripada halaman itu sendiri tidak dibaca, contohnya keterangan gambar, petunjuk dalam medan kosong atau perkataan pada butang.')
        : say((n === null ? 'Some' : num(n)) + ' texts that are not part of the page itself were not read, such as descriptions of pictures, hints in empty fields or the words on buttons.', (n === null ? 'Beberapa' : num(n)) + ' teks yang bukan sebahagian daripada halaman itu sendiri tidak dibaca, contohnya keterangan gambar, petunjuk dalam medan kosong atau perkataan pada butang.'), todo: '' };
    }
    case 'cell_colours_not_read': {
      const n = count(p.count);
      return { what: (n === 1 ? say('1 cell has a bar, a sign or a scale of colours, which is not shown here', '1 sel mempunyai bar, tanda atau skala warna yang tidak ditunjukkan di sini')
        : say((n === null ? 'Some' : num(n)) + ' cells have bars, signs or a scale of colours, which are not shown here', (n === null ? 'Beberapa' : num(n)) + ' sel mempunyai bar, tanda atau skala warna yang tidak ditunjukkan di sini')) + hiddenAt(p.places) + '.', todo: '' };
    }
    case 'list_numbers_not_read': {
      const n = count(p.count);
      return { what: (n === 1 ? say('1 number of a list could not be worked out and is missing here.', '1 nombor senarai tidak dapat ditentukan dan tiada di sini.')
        : say((n === null ? 'Some' : num(n)) + ' numbers of lists could not be worked out and are missing here.', (n === null ? 'Beberapa' : num(n)) + ' nombor senarai tidak dapat ditentukan dan tiada di sini.')) + say(' When a text refers to a point by its number, look at the original.', ' Jika teks merujuk kepada sesuatu perkara mengikut nombor, lihat fail asal.'), todo: '' };
    }
    case 'pictures_not_read': {
      const n = count(p.count), slides = numbers(p.slides), sheets = numbers(p.sheets);
      const where = slides.length ? say(', on ', ', pada ') + listed(slides, 'slide', 'slides', 'slaid') : sheets.length ? say(', on ', ', pada ') + listed(sheets, 'sheet', 'sheets', 'helaian') : '';
      return {
        what: (n === 1 ? say('1 picture in this file was not read or translated', '1 gambar dalam fail ini tidak dibaca atau diterjemah') : say((n === null ? 'Some' : num(n)) + ' pictures in this file were not read or translated', (n === null ? 'Beberapa' : num(n)) + ' gambar dalam fail ini tidak dibaca atau diterjemah')) + where + '.',
        todo: say('Look at them in the original file. If they hold words that matter, note them.', 'Lihat gambar itu dalam fail asal. Jika ada perkataan penting di dalamnya, catatkan.'),
      };
    }
    case 'repeated_pictures_not_read': {
      const n = count(p.count);
      return { what: n === 1 ? say('1 picture that is on every page or slide, or in the header or footer, was not read. Such pictures are usually logos.', '1 gambar yang ada pada setiap halaman atau slaid, atau pada pengepala atau pengaki, tidak dibaca. Gambar sebegini biasanya logo.')
        : say((n === null ? 'Some' : num(n)) + ' pictures that are on every page or slide, or in the header or footer, were not read. Such pictures are usually logos.', (n === null ? 'Beberapa' : num(n)) + ' gambar yang ada pada setiap halaman atau slaid, atau pada pengepala atau pengaki, tidak dibaca. Gambar sebegini biasanya logo.'), todo: '' };
    }
    case 'layout_text_not_read': {
      const n = count(p.count);
      return { what: n === 1 ? say('1 piece of text that stands on the slide layouts, behind the slides, was not translated. Such text is usually a footer or a slogan.', '1 teks yang ada pada reka letak slaid, di belakang slaid, tidak diterjemah. Teks sebegini biasanya pengaki atau slogan.')
        : say((n === null ? 'Some' : num(n)) + ' pieces of text that stand on the slide layouts, behind the slides, were not translated. Such text is usually a footer or a slogan.', (n === null ? 'Beberapa' : num(n)) + ' teks yang ada pada reka letak slaid, di belakang slaid, tidak diterjemah. Teks sebegini biasanya pengaki atau slogan.'), todo: '' };
    }
    case 'part_without_words': case 'sound_without_words': return {
      what: say('There is sound in ' + places(count(p.ranges)) + ' that does not seem to be speech. No words were written for it.', 'Ada bunyi di ' + places(count(p.ranges)) + ' yang nampaknya bukan pertuturan. Tiada perkataan ditulis untuknya.'),
      todo: say('Listen there if it matters.', 'Dengar di situ jika penting.'),
    };
    case 'hidden_content': {
      const n = count(p.count), known = Array.isArray(p.places) && p.places.length > 0;
      // Words that nobody sees, in the middle of what everybody sees: white on white, under a picture, or marked as hidden.
      const words = n === null || n <= 0 ? null : n === 1 ? say('1 passage in this file cannot be seen when it is opened.', '1 petikan dalam fail ini tidak kelihatan apabila dibuka.') : say(num(n) + ' passages in this file cannot be seen when it is opened.', num(n) + ' petikan dalam fail ini tidak kelihatan apabila dibuka.');
      if (words && !known) return {
        what: words + say(' They were read, and stand in this text with a mark.', ' Petikan itu telah dibaca dan ada dalam teks ini dengan tanda.'),
        todo: say('Look at them. Somebody may have hidden them on purpose, or they may be left over from an earlier version.', 'Lihat petikan itu. Seseorang mungkin sengaja menyembunyikannya, atau ia mungkin tertinggal daripada versi terdahulu.'),
      };
      return {
        what: (words ? words + ' ' : '') + say('Parts of this file are hidden when it is opened', 'Ada bahagian fail ini yang tersembunyi apabila dibuka') + hiddenAt(p.places) + say('. They were read, and are in this text.', '. Bahagian itu telah dibaca dan ada dalam teks ini.'),
        todo: say('Whoever looks at the file does not see them. Keep that in mind when you use this text.', 'Orang yang melihat fail itu tidak nampak bahagian ini. Ambil kira perkara ini apabila menggunakan teks ini.'),
      };
    }
    case 'struck_out': {
      const n = count(p.count);
      return {
        what: say('Text is struck out in ' + places(n) + ' of this file.', 'Ada teks yang dipotong dengan garis di ' + places(n) + ' dalam fail ini.') + say(' It is not part of the text here.', ' Ia bukan sebahagian daripada teks di sini.'),
        todo: say('Choose a marked word to see what stood there, and decide which wording holds.', 'Pilih perkataan bertanda untuk melihat apa yang ada di situ, dan tentukan yang mana terpakai.'),
      };
    }
    case 'numbers_differ': {
      const n = count(p.count);
      return {
        what: n === 1 ? say('In 1 passage the translation has other numbers than the original.', 'Dalam 1 petikan, angka dalam terjemahan berlainan daripada teks asal.') : say('In ' + (n === null ? 'some' : num(n)) + ' passages the translation has other numbers than the original.', 'Dalam ' + (n === null ? 'beberapa' : num(n)) + ' petikan, angka dalam terjemahan berlainan daripada teks asal.'),
        todo: say('Compare amounts, dates and numbers with the original before you use the translation.', 'Bandingkan jumlah, tarikh dan nombor dengan teks asal sebelum menggunakan terjemahan ini.'),
      };
    }
    case 'page_styles_not_read': return {
      what: say('This page has too many style rules to check them all, so hidden or struck-out text may not be marked.', 'Halaman ini mempunyai terlalu banyak peraturan gaya untuk disemak semuanya, jadi teks tersembunyi atau yang dipotong mungkin tidak ditanda.'),
      todo: say('Compare the text with the page as it looks in a browser.', 'Bandingkan teks ini dengan rupa halaman itu dalam pelayar.'),
    };
    case 'corrections_not_written': {
      const n = count(p.count);
      return {
        what: n === 1 ? say('1 correction that a person made to the translation could not be written into the translated file.', '1 pembetulan manusia pada terjemahan tidak dapat ditulis ke dalam fail terjemahan.')
          : say((n === null ? 'Some' : num(n)) + ' corrections that people made to the translation could not be written into the translated file.', (n === null ? 'Beberapa' : num(n)) + ' pembetulan manusia pada terjemahan tidak dapat ditulis ke dalam fail terjemahan.'),
        todo: say('The file names them at its beginning. Put them in by hand before you pass the file on.', 'Fail itu menyenaraikannya di bahagian awal. Masukkan sendiri sebelum anda menyerahkan fail itu.'),
      };
    }
    case 'corrections_outdated': {
      const n = count(p.count);
      return {
        what: n === 1 ? say('1 correction that a person made to the translation is older than the last change of the original. It is in the translated file as it was written.', '1 pembetulan manusia pada terjemahan dibuat sebelum teks asal diubah. Ia ada dalam fail terjemahan seperti yang ditulis.')
          : say((n === null ? 'Some' : num(n)) + ' corrections that people made to the translation are older than the last change of the original. They are in the translated file as they were written.', (n === null ? 'Beberapa' : num(n)) + ' pembetulan manusia pada terjemahan dibuat sebelum teks asal diubah. Semuanya ada dalam fail terjemahan seperti yang ditulis.'),
        todo: say('Compare them with the original as it is now. Correct the translation where needed, then make the file again.', 'Bandingkan dengan teks asal seperti sekarang. Betulkan terjemahan jika perlu, kemudian buat semula fail itu.'),
      };
    }
    case 'fields_not_shown': {
      const n = count(p.count);
      return { what: n === 1 ? say('1 hidden field of a form on this page has something in it that is not shown here. Whoever looks at the page does not see it either.', '1 medan tersembunyi dalam borang pada halaman ini mengandungi sesuatu yang tidak ditunjukkan di sini. Orang yang melihat halaman itu juga tidak nampak.')
        : say((n === null ? 'Some' : num(n)) + ' hidden fields of a form on this page have something in them that is not shown here. Whoever looks at the page does not see it either.', (n === null ? 'Beberapa' : num(n)) + ' medan tersembunyi dalam borang pada halaman ini mengandungi sesuatu yang tidak ditunjukkan di sini. Orang yang melihat halaman itu juga tidak nampak.'), todo: '' };
    }
    case 'tracked_changes': {
      const n = count(p.count);
      return {
        what: (n === 1 ? say('This file holds 1 tracked change that was never accepted or refused.', 'Fail ini mengandungi 1 perubahan yang dijejak dan belum diterima atau ditolak.')
          : say('This file holds ' + (n === null ? 'tracked changes that were' : num(n) + ' tracked changes that were') + ' never accepted or refused.', 'Fail ini mengandungi ' + (n === null ? 'perubahan' : num(n) + ' perubahan') + ' yang dijejak dan belum diterima atau ditolak.')) + say(' The text here reads as if they were accepted.', ' Teks di sini dibaca seolah-olah semuanya diterima.'),
        todo: say('Choose a marked word to see what stood there before, and decide which wording holds.', 'Pilih perkataan bertanda untuk melihat apa yang ada sebelumnya, dan tentukan yang mana terpakai.'),
      };
    }
    case 'form_not_read': return {
      what: say('This PDF is a form, and not everything filled in on it could be read.', 'PDF ini ialah borang, dan tidak semua yang diisi padanya dapat dibaca.'),
      todo: say('Open the original in Adobe Reader and compare what was filled in with the text here.', 'Buka fail asal dalam Adobe Reader dan bandingkan apa yang diisi dengan teks di sini.'),
    };
    case 'formula_results_missing': {
      const n = count(p.cells);
      return {
        what: n === 1 ? say('1 cell holds a formula whose result was never saved in the file. It is empty here, or shown as 0.', '1 sel mengandungi formula yang hasilnya tidak pernah disimpan dalam fail. Ia kosong di sini, atau dipaparkan sebagai 0.')
          : say((n === null ? 'Some' : num(n)) + ' cells hold formulas whose results were never saved in the file. They are empty here, or shown as 0.', (n === null ? 'Beberapa' : num(n)) + ' sel mengandungi formula yang hasilnya tidak pernah disimpan dalam fail. Ia kosong di sini, atau dipaparkan sebagai 0.'),
        todo: say('Open the file in a spreadsheet program, save it, and add it again.', 'Buka fail dalam program hamparan, simpan, dan tambah semula.'),
      };
    }
    case 'embedded_content_skipped': {
      const n = count(p.count);
      return {
        what: n === 1 ? say('1 file placed inside this one was not read.', '1 fail yang diletakkan di dalam fail ini tidak dibaca.') : say((n === null ? 'Other' : num(n)) + ' files placed inside this one were not read.', (n === null ? 'Fail lain' : num(n) + ' fail') + ' yang diletakkan di dalam fail ini tidak dibaca.'),
        todo: say('If they matter, take them out and add them as their own items.', 'Jika penting, keluarkan dan tambah sebagai item berasingan.'),
      };
    }
    case 'encoding_guessed': {
      const set = typeof p.charset === 'string' && /^[\w.:-]{1,40}$/.test(p.charset) ? ' (' + p.charset + ')' : '';
      return {
        what: say('This file does not say how its letters are stored, so Echoes had to guess' + set + '.', 'Fail ini tidak menyatakan cara hurufnya disimpan, jadi Echoes terpaksa meneka' + set + '.'),
        todo: say('Check that names and special letters look right.', 'Pastikan nama dan huruf khas kelihatan betul.'),
      };
    }
  }
  const note = NOTES[w.code];
  if (note) return { what: say(...note), todo: '' };
  const code = /^[a-z0-9_]{1,60}$/.test(w.code) ? ' (' + w.code + ')' : '';
  return { what: say('Something about this source needs attention' + code + '.', 'Ada perkara tentang sumber ini yang perlu perhatian' + code + '.'), todo: say('Compare the text with the original.', 'Bandingkan teks dengan yang asal.') };
}
/** Small losses that a reader should know about but that change no words. */
const NOTES: Record<string, [string, string]> = {
  table_headers_kept: ['Table column names were left as they are, because formulas use them.', 'Nama lajur jadual dikekalkan, kerana formula menggunakannya.'],
  values_used_by_formulas_kept: ['Words that formulas depend on were left as they are.', 'Perkataan yang digunakan oleh formula dikekalkan.'],
  formatting_simplified: ['Some formatting inside sentences was simplified.', 'Sebahagian format di dalam ayat dipermudah.'],
  chart_text_skipped: ['Text inside charts was not read or translated.', 'Teks di dalam carta tidak dibaca atau diterjemah.'],
  length_not_stated: ['This recording does not say how long it should be, so Echoes cannot tell whether its end is missing. Nothing else looks wrong.', 'Rakaman ini tidak menyatakan panjang sebenarnya, jadi Echoes tidak dapat memastikan sama ada bahagian akhirnya hilang. Selain itu, tiada yang nampak salah.'],
  main_text_only: ['Only the main text of this page was taken. Menus, side notes and other text on it are not here.', 'Hanya teks utama halaman ini diambil. Menu, nota sisi dan teks lain padanya tiada di sini.'],
  playback_missing: ['This recording cannot be played here, because no copy for playing could be made. The text was made from the original.', 'Rakaman ini tidak dapat dimainkan di sini, kerana salinan untuk dimainkan tidak dapat dibuat. Teks dibuat daripada fail asal.'],
  quiet_part_skipped: ['Part of this recording is almost silent and was not transcribed.', 'Sebahagian rakaman ini hampir senyap dan tidak ditranskripsi.'],
  comments_skipped: ['Comments were not translated.', 'Ulasan tidak diterjemah.'],
  drawing_text_skipped: ['Text inside drawings was not read or translated.', 'Teks di dalam lukisan tidak dibaca atau diterjemah.'],
  pivot_tables_not_updated: ['Pivot tables show their old values until they are refreshed.', 'Jadual pangsi menunjukkan nilai lama sehingga dimuat semula.'],
  external_template_removed: ['A link to a template outside the file was removed for safety.', 'Pautan kepada templat di luar fail dibuang demi keselamatan.'],
};
/** Short names for charts. */
const SHORT: Record<string, [string, string]> = {
  recording_interrupted: ['Recording interrupted', 'Rakaman terganggu'], earlier_interruption_reported: ['Interruption reported before', 'Gangguan pernah dilaporkan'], recording_length_differs: ['Length differs', 'Tempoh berbeza'], media_incomplete: ['Recording cut short', 'Rakaman tidak lengkap'], media_damaged: ['Damaged sound', 'Bunyi rosak'], text_layer_unreliable: ['Stored text does not match', 'Teks tersimpan tidak sepadan'], page_images_not_read: ['Pictures not read', 'Gambar tidak dibaca'],
  formula_results_missing: ['Formula results missing', 'Hasil formula tiada'], embedded_content_skipped: ['Files inside not read', 'Fail di dalam tidak dibaca'], encoding_guessed: ['Letters guessed', 'Huruf diteka'], other_audio_tracks: ['Other sound tracks', 'Trek bunyi lain'],
  no_words_found: ['No words found', 'Tiada perkataan ditemui'],
  pictures_not_read: ['Pictures not read', 'Gambar tidak dibaca'], form_not_read: ['Form not fully read', 'Borang tidak dibaca sepenuhnya'], length_not_stated: ['Length not stated', 'Panjang tidak dinyatakan'],
  repeated_pictures_not_read: ['Logos not read', 'Logo tidak dibaca'], main_text_only: ['Main text only', 'Teks utama sahaja'], quiet_part_skipped: ['Quiet part skipped', 'Bahagian senyap dilangkau'],
  text_layer_from_scan: ['Text from a scanner', 'Teks daripada pengimbas'], speech_without_words: ['Speech without words', 'Pertuturan tanpa perkataan'], faint_words_unsure: ['Faint words, unsure', 'Perkataan perlahan, tidak pasti'], playback_missing: ['Cannot be played', 'Tidak dapat dimainkan'], part_without_words: ['Sound without words', 'Bunyi tanpa perkataan'], sound_without_words: ['Sound without words', 'Bunyi tanpa perkataan'], struck_out: ['Struck-out text', 'Teks yang dipotong'], marks_not_decided: ['Boxes or marks to compare', 'Kotak atau tanda untuk dibandingkan'], tables_unsure: ['Tables to compare', 'Jadual untuk dibandingkan'], table_continues: ['Table goes on', 'Jadual bersambung'], looks_not_decided: ['Fields or styles to compare', 'Medan atau gaya untuk dibandingkan'], ticks_to_compare: ['Ticks to compare', 'Tanda untuk dibandingkan'], cells_not_decided: ['Cells to compare', 'Sel untuk dibandingkan'], formulas_not_judged: ['Formulas to compare', 'Formula untuk dibandingkan'], cell_colours_not_read: ['Bars and colours not shown', 'Bar dan warna tidak ditunjukkan'], lines_not_translated: ['Lines not translated', 'Baris tidak diterjemah'], numbers_differ: ['Numbers differ', 'Angka berlainan'], page_styles_not_read: ['Page styles not read', 'Gaya halaman tidak dibaca'], corrections_not_written: ['Corrections not in the file', 'Pembetulan tiada dalam fail'], words_stretched: ['A word over 30 s', 'Perkataan melebihi 30 s'], corrections_outdated: ['Older corrections', 'Pembetulan terdahulu'], fields_not_shown: ['Hidden form fields', 'Medan borang tersembunyi'], hidden_content: ['Hidden parts', 'Bahagian tersembunyi'], tracked_changes: ['Tracked changes open', 'Perubahan dijejak belum selesai'], layout_text_not_read: ['Layout text not translated', 'Teks reka letak tidak diterjemah'], text_not_read: ['Text missing', 'Teks tiada'], cues_damaged: ['Damaged subtitles', 'Sari kata rosak'], drawings_not_read: ['Drawings not read', 'Lukisan tidak dibaca'], file_repaired: ['Damaged PDF', 'PDF rosak'], descriptions_not_read: ['Descriptions not read', 'Keterangan tidak dibaca'], list_numbers_not_read: ['List numbers missing', 'Nombor senarai tiada'],
  second_model_heard_more: ['Speech left out', 'Pertuturan tertinggal'], join_uncertain: ['Uncertain joins', 'Cantuman tidak pasti'], table_headers_kept: ['Column names kept', 'Nama lajur dikekalkan'], values_used_by_formulas_kept: ['Formula words kept', 'Perkataan formula dikekalkan'],
  formatting_simplified: ['Formatting simplified', 'Format dipermudah'], chart_text_skipped: ['Chart text skipped', 'Teks carta dilangkau'], comments_skipped: ['Comments not translated', 'Ulasan tidak diterjemah'], drawing_text_skipped: ['Drawing text skipped', 'Teks lukisan dilangkau'],
  pivot_tables_not_updated: ['Pivot tables not refreshed', 'Jadual pangsi belum dimuat semula'], external_template_removed: ['Outside template removed', 'Templat luar dibuang'],
};
export const warningName = (code: string) => (SHORT[code] ? say(...SHORT[code]) : code.replaceAll('_', ' '));

/** The warning about the recording device holds only counts; its places are in what the device reported. */
export function spots(w: Pick<SourceWarning, 'code' | 'params'>, capture?: Capture | null): Spot[] {
  const p = w.params;
  if (w.code === 'recording_interrupted') return (capture?.missing ?? []).map((m) => ({ ms: m.at_ms }));
  const ms = w.code === 'media_incomplete' ? numbers(p.decoded_ms).slice(0, 1) : w.code === 'media_damaged' ? starts(p.gaps) : w.code === 'second_model_heard_more' || w.code === 'quiet_part_skipped' || w.code === 'speech_without_words' || w.code === 'faint_words_unsure' || w.code === 'part_without_words' || w.code === 'sound_without_words' || w.code === 'words_stretched' ? starts(p.ranges) : w.code === 'join_uncertain' ? starts(p.at_ms) : [];
  if (ms.length) return ms.map((x) => ({ ms: x }));
  if (w.code === 'numbers_differ' || w.code === 'corrections_not_written' || w.code === 'corrections_outdated' || w.code === 'lines_not_translated' || w.code === 'ticks_to_compare') return numbers(p.lines).map((line) => ({ line }));
  return w.code === 'text_layer_unreliable' || w.code === 'text_layer_from_scan' || w.code === 'page_images_not_read' || w.code === 'drawings_not_read' || w.code === 'marks_not_decided' || w.code === 'tables_unsure' || w.code === 'table_continues' ? numbers(p.pages).map((page) => ({ page })) : w.code === 'pictures_not_read' ? numbers(p.slides).map((slide) => ({ slide })) : w.code === 'hidden_content' && Array.isArray(p.places) ? p.places.flatMap((x) => { const m = /^slide(\d+)$/.exec(String(x)); return m ? [{ slide: Number(m[1]) }] : []; }) : [];
}
export const isOpen = (w: SourceWarning) => w.serious && !w.acknowledged_at;
