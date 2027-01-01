"""Fixed words in exported files, in English and Malay."""

from __future__ import annotations

_WORDS: dict[str, tuple[str, str]] = {
    "transcript": ("Transcript", "Transkrip"),
    "translation": ("Translation", "Terjemahan"),
    "summary": ("Summary", "Ringkasan"),
    "extraction": ("Facts and gaps", "Fakta dan jurang maklumat"),
    "organisation": ("Organisation", "Organisasi"),
    "department": ("Department", "Jabatan"),
    "workspace": ("Case or project", "Kes atau projek"),
    "title": ("Title", "Tajuk"),
    "file": ("Original file", "Fail asal"),
    "sha": ("SHA-256 of original", "SHA-256 fail asal"),
    "duration": ("Duration", "Tempoh"),
    "languages": ("Languages", "Bahasa"),
    "status": ("Status", "Status"),
    "certified": ("Certified by {who} on {when}", "Disahkan oleh {who} pada {when}"),
    "open_marks": (
        "When it was certified, {count} still in dispute between two readings.",
        "Semasa disahkan, {count} masih dipertikaikan antara dua bacaan.",
    ),
    "one_word": ("1 word was", "1 perkataan"),
    "words": ("{count} words were", "{count} perkataan"),
    "certify_note": ("Reason given: {note}", "Sebab yang diberikan: {note}"),
    "not_certified": ("Not certified. Draft for review.", "Belum disahkan. Draf untuk semakan."),
    "made": ("Exported", "Dieksport"),
    "made_by": ("{when} by {who}", "{when} oleh {who}"),
    "speakers": ("Speakers", "Penutur"),
    "officer": ("Officer", "Pegawai"),
    "witness": ("Witness", "Saksi"),
    "interpreter": ("Interpreter", "Jurubahasa"),
    "other": ("Other", "Lain-lain"),
    "time": ("Time", "Masa"),
    "place": ("Place", "Lokasi"),
    "speaker": ("Speaker", "Penutur"),
    "text": ("Text", "Teks"),
    "source": ("Source", "Sumber"),
    "edited": ("edited", "disunting"),
    "legend_edited": (
        "Changed by a person after the machine transcript.",
        "Diubah oleh manusia selepas transkrip mesin.",
    ),
    "legend_differs": (
        "Two speech models disagreed on these words. Check them against the recording.",
        "Dua model pertuturan tidak sepakat tentang perkataan ini. Semak dengan rakaman.",
    ),
    "new_voice": ("new voice", "suara baharu"),
    "legend_new_voice": (
        "This may be someone who spoke earlier under another label. Check who is speaking.",
        "Ini mungkin seseorang yang bercakap tadi dengan label lain. Semak siapa yang bercakap.",
    ),
    "faint": ("faint sound", "bunyi perlahan"),
    "legend_faint": (
        "The sound is faint here. Check the words against the recording.",
        "Bunyi di sini perlahan. Semak perkataan dengan rakaman.",
    ),
    "differs": ("models disagree", "model tidak sepakat"),
    "differs_document": ("readings differ", "bacaan berbeza"),
    "legend_differs_document": (
        "Two readings of the page disagree on these words, or only one of them has them. Check them against the original.",
        "Dua bacaan halaman ini tidak sepadan tentang perkataan ini, atau hanya satu bacaan mempunyainya. Semak dengan fail "
        "asal.",
    ),
    "sent_twice": ("heard at the second try", "didengar pada cubaan kedua"),
    "legend_sent_twice": (
        "The speech model gave no words here at first. They came when this part was sent again. Compare them with the recording.",
        "Model pertuturan pada mulanya tidak memberi perkataan di sini. Perkataan ini diterima apabila bahagian ini dihantar "
        "sekali lagi. Semak dengan rakaman.",
    ),
    "only_layer": ("only in the copier text", "hanya dalam teks pengimbas"),
    "legend_only_layer": (
        "Only the text that the scanner stored in the file has this. The model that read the page did not see it. Check it "
        "against the original.",
        "Hanya teks yang disimpan oleh pengimbas dalam fail mempunyai baris ini. Model yang membaca halaman tidak melihatnya. "
        "Semak dengan fail asal.",
    ),
    "only_second": ("only the second model", "model kedua sahaja"),
    "legend_only_second": (
        "Only the second speech model has these words. The first one heard nothing there, or they are too long to stand beside "
        "its words. Listen to the recording, also for who speaks.",
        "Hanya model pertuturan kedua mempunyai perkataan ini. Model pertama tidak mendengar apa-apa di situ, atau perkataan "
        "ini terlalu panjang untuk diletakkan di sebelahnya. Dengar rakaman, juga untuk mengetahui siapa yang bercakap.",
    ),
    "nobody_known": ("Speaker not known", "Penutur tidak diketahui"),
    "hidden": ("hidden in the file", "tersembunyi dalam fail"),
    "legend_hidden": (
        "The sheet, row or column is hidden. Whoever opens the file does not see this.",
        "Helaian, baris atau lajur ini tersembunyi. Sesiapa yang membuka fail tidak melihatnya.",
    ),
    "compare": ("compare with the original", "bandingkan dengan fail asal"),
    "legend_compare": (
        "A program may show this place in another way than it is read here, for example ticked, struck out or with other words. "
        "Look at it in the original file.",
        "Sesuatu program mungkin memaparkan tempat ini secara berlainan daripada yang dibaca di sini, misalnya ditanda, dipotong "
        "atau dengan perkataan lain. Lihat tempat ini dalam fail asal.",
    ),
    "unknown_mark": ("marked", "bertanda"),
    "legend_unknown_mark": (
        "This line carries a mark that this export cannot explain. Look at it in Echoes.",
        "Baris ini mempunyai tanda yang tidak dapat diterangkan dalam eksport ini. Lihat dalam Echoes.",
    ),
    "alt_second_model": ("second model", "model kedua"),
    "alt_text_layer": ("copier text", "teks pengimbas"),
    "alt_stored_value": ("stored value", "nilai tersimpan"),
    "alt_tracked_change": ("before the change", "sebelum perubahan"),
    "alt_other": ("other reading", "bacaan lain"),
    "alt_nothing": ("nothing here", "tiada di sini"),
    "legend_alt": (
        "What another reading has in place of the words before the bracket. It is not part of the text.",
        "Apa yang ada dalam bacaan lain sebagai ganti perkataan sebelum kurungan. Ia bukan sebahagian daripada teks.",
    ),
    "legend_run": (
        "The words between these signs belong together. The bracket behind them says what another reading has in place of all of "
        "them. The signs are not part of the text.",
        "Perkataan di antara tanda ini ialah satu kumpulan. Kurungan selepasnya menunjukkan apa yang ada dalam bacaan lain "
        "sebagai ganti kesemuanya. Tanda ini bukan sebahagian daripada teks.",
    ),
    "legend_own_signs": (
        "Echoes wrote what stands between these signs: the time or place, the speaker and the marks. Where the document or the "
        "recording has such a sign itself, a backslash stands before it.",
        "Echoes menulis apa yang ada di antara tanda ini: masa atau tempat, penutur dan tanda semakan. Jika dokumen atau rakaman "
        "itu sendiri mempunyai tanda seperti ini, ada garis condong terbalik di hadapannya.",
    ),
    "legend_voice": (
        "Who speaks stands only in the voice tag of a cue, never in its text.",
        "Nama penutur hanya ada dalam tag suara sari kata, bukan dalam teksnya.",
    ),
    "legend_other_signs": (
        "Such a sign with a backslash before it stands in the other reading itself. It does not end the bracket of Echoes.",
        "Tanda dengan garis condong terbalik di hadapannya memang ada dalam bacaan lain itu sendiri. Ia tidak menamatkan "
        "kurungan Echoes.",
    ),
    "legend_own_signs_styled": (
        "The document or the recording itself has such signs. The marks of this export are smaller than the text and have "
        "another colour.",
        "Dokumen atau rakaman itu sendiri mempunyai tanda seperti ini. Tanda eksport ini lebih kecil daripada teks dan berlainan "
        "warna.",
    ),
    "speaker_unknown": ("Not established who said this", "Belum dipastikan siapa yang berkata begini"),
    "legend_speaker_unknown": (
        "It is not established who said these words. The recording does not show clearly who speaks there, and nobody has "
        "confirmed it.",
        "Belum dipastikan siapa yang mengucapkan perkataan ini. Rakaman tidak menunjukkan dengan jelas siapa yang bercakap di "
        "situ, dan belum ada sesiapa yang mengesahkannya.",
    ),
    "tables_cut": (
        "This PDF does not show all rows. Rows are left out in: {tables}. The Excel file of this report has all of them.",
        "PDF ini tidak menunjukkan semua baris. Ada baris yang tidak dimasukkan dalam: {tables}. Fail Excel laporan ini "
        "mengandungi semuanya.",
    ),
    "rows_left_out": (
        "This table has {all} rows. The PDF shows the first {shown}. The Excel file of this report has all of them.",
        "Jadual ini mempunyai {all} baris. PDF ini menunjukkan {shown} baris pertama. Fail Excel laporan ini mengandungi semua "
        "baris.",
    ),
    "shortened": ("shortened", "dipendekkan"),
    "shortened_remark": ("shortened here, all of it is in Echoes", "dipendekkan di sini, teks penuh ada dalam Echoes"),
    "no_role": ("Role not recorded", "Peranan tidak direkodkan"),
    "unknown_role": ("Role not known to this export: {code}", "Peranan tidak dikenali eksport ini: {code}"),
    "no_method": ("Kind of signature not recorded", "Jenis tandatangan tidak direkodkan"),
    "unknown_method": (
        "Kind of signature not known to this export: {code}",
        "Jenis tandatangan tidak dikenali eksport ini: {code}",
    ),
    "no_status": ("Status not recorded", "Status tidak direkodkan"),
    "unknown_status": ("Status not known to this export: {code}", "Status tidak dikenali eksport ini: {code}"),
    "no_time": ("Time not recorded", "Masa tidak direkodkan"),
    "legend": ("Marks in the text", "Tanda dalam teks"),
    "warnings": ("Warnings about the source", "Amaran tentang sumber"),
    "acknowledged": ("Acknowledged by {who} on {when}.", "Diambil maklum oleh {who} pada {when}."),
    "not_acknowledged": ("Not acknowledged yet.", "Belum diambil maklum."),
    "for_information": ("For information.", "Untuk makluman."),
    "no_warnings": ("No warnings were recorded.", "Tiada amaran direkodkan."),
    "legend_rough": ("Time is approximate.", "Masa ialah anggaran."),
    "machine_translation": (
        "Machine translation. The source text prevails.",
        "Terjemahan mesin. Teks sumber diguna pakai jika terdapat perbezaan.",
    ),
    "machine_translation_corrected": (
        'Machine translation, except the lines marked "edited", which a person corrected. The source text prevails.',
        'Terjemahan mesin, kecuali baris bertanda "disunting" yang telah dibetulkan oleh manusia. Teks sumber diguna pakai jika '
        "terdapat perbezaan.",
    ),
    "machine_translation_corrected_places": (
        "Machine translation, except in these places, where a person corrected it: {places}. The source text prevails.",
        "Terjemahan mesin, kecuali di tempat berikut yang telah dibetulkan oleh manusia: {places}. Teks sumber diguna pakai jika "
        "terdapat perbezaan.",
    ),
    "corrections_left_out": (
        "Corrections by a person that could not be written into this file: {places}.",
        "Pembetulan oleh manusia yang tidak dapat ditulis ke dalam fail ini: {places}.",
    ),
    "corrections_older": (
        "Lines marked as edited for an earlier wording were corrected before the source text was changed. Compare them with it.",
        "Baris yang bertanda disunting untuk teks terdahulu telah dibetulkan sebelum teks sumber diubah. Bandingkan dengan teks "
        "sumber.",
    ),
    "corrections_older_places": (
        "The source text was changed after a person corrected these places, so compare them with it: {places}.",
        "Teks sumber diubah selepas tempat berikut dibetulkan oleh manusia, jadi bandingkan dengannya: {places}.",
    ),
    "older": ("source line changed", "baris sumber diubah"),
    "legend_older": (
        "Something in the source line was changed after this line was translated: its words, who speaks, which readings were "
        "settled, or how it is divided. Compare the two.",
        "Sesuatu dalam baris sumber diubah selepas baris ini diterjemah: perkataannya, siapa yang bercakap, bacaan yang "
        "diputuskan, atau pembahagiannya. Bandingkan kedua-duanya.",
    ),
    "older_lines": (
        "NOT UP TO DATE: something in the transcript was changed after this translation was made. Compare the lines marked "
        '"source line changed" with their source.',
        'TIDAK TERKINI: sesuatu dalam transkrip diubah selepas terjemahan ini dibuat. Bandingkan baris bertanda "baris sumber '
        'diubah" dengan sumbernya.',
    ),
    "replaced": ("replaces a correction", "menggantikan pembetulan"),
    "legend_replaced": (
        "A person had corrected an earlier translation of this line. The source line was changed afterwards, and this is a new "
        "machine translation.",
        "Terjemahan terdahulu bagi baris ini pernah dibetulkan oleh manusia. Baris sumber diubah selepas itu, dan ini terjemahan "
        "mesin yang baharu.",
    ),
    "corrections_replaced": (
        'Lines marked "replaces a correction" were translated again by a machine after their source line was changed. What a '
        "person had written there is kept with the earlier translation.",
        'Baris bertanda "menggantikan pembetulan" diterjemah semula oleh mesin selepas baris sumbernya diubah. Tulisan manusia '
        "yang asal disimpan bersama terjemahan terdahulu.",
    ),
    "older_whole": (
        "NOT UP TO DATE: this does not match the transcript as it is now. Something in it was changed afterwards, or a part was "
        "never translated. Compare it with the source.",
        "TIDAK TERKINI: ini tidak sepadan dengan transkrip yang ada sekarang. Sesuatu di dalamnya diubah selepas itu, atau ada "
        "bahagian yang tidak pernah diterjemah. Bandingkan dengan sumbernya.",
    ),
    "translation_corrected": (
        "Each line of this translation was corrected by a person. The source text prevails.",
        "Setiap baris terjemahan ini telah dibetulkan oleh manusia. Teks sumber diguna pakai jika terdapat perbezaan.",
    ),
    "no_answer": ("(no answer written)", "(tiada jawapan ditulis)"),
    "not_translated": ("No translation of this line.", "Tiada terjemahan bagi baris ini."),
    "machine_transcript": (
        "The text was written by a machine from the recording.",
        "Teks ini ditulis oleh mesin berdasarkan rakaman.",
    ),
    "machine_transcript_corrected": (
        'The text was written by a machine from the recording, except the segments marked "edited", which a person changed or '
        "confirmed.",
        'Teks ini ditulis oleh mesin berdasarkan rakaman, kecuali segmen bertanda "disunting" yang diubah atau disahkan oleh '
        "manusia.",
    ),
    "machine_made": (
        "Written by a machine from the transcript. Check each point against its source.",
        "Ditulis oleh mesin berdasarkan transkrip. Semak setiap perkara dengan sumbernya.",
    ),
    "type": ("Type", "Jenis"),
    "fact": ("Fact", "Fakta"),
    "where": ("Where", "Di mana"),
    "gaps": ("Open questions", "Soalan yang belum terjawab"),
    "why": ("Why it matters", "Sebab ia penting"),
    "page_of": ("Page", "Halaman"),
    "of": ("of", "daripada"),
    "statement": ("Statement", "Pernyataan"),
    "statement_no": ("Statement ID", "ID pernyataan"),
    "version": ("Version", "Versi"),
    "supplementary": ("Supplementary to statement {id}", "Tambahan kepada pernyataan {id}"),
    "draft": ("Draft", "Draf"),
    "in_review": ("In review", "Dalam semakan"),
    "read_back": ("Read back", "Telah dibacakan semula"),
    "signed": ("Signed", "Ditandatangani"),
    "locked": ("Locked", "Dikunci"),
    "locked_on": ("Locked on {when}", "Dikunci pada {when}"),
    "lock_failed": ("Lock check failed", "Semakan kunci gagal"),
    "lock_broken": (
        "The check of the lock failed. The text of this statement or its records are not the same as when it was locked. Do not "
        "rely on this document. Call your administrator.",
        "Semakan kunci gagal. Teks pernyataan ini atau rekodnya tidak sama seperti semasa ia dikunci. Jangan bergantung pada "
        "dokumen ini. Hubungi pentadbir anda.",
    ),
    "lock_unchecked": (
        "The lock was not checked here. This document cannot say whether the text is still the same as when it was locked.",
        "Kunci tidak disemak di sini. Dokumen ini tidak dapat menyatakan sama ada teksnya masih sama seperti semasa ia dikunci.",
    ),
    "was_locked": ("The record says that it was locked on {when}", "Rekod menyatakan bahawa ia dikunci pada {when}"),
    "final_unknown": (
        "This export cannot tell whether this statement is final. Look at it in Echoes.",
        "Eksport ini tidak dapat menentukan sama ada pernyataan ini muktamad. Lihat dalam Echoes.",
    ),
    "fields_unknown": (
        "The record of this statement has fields that this export does not know and does not print: {names}. Look at it in "
        "Echoes.",
        "Rekod pernyataan ini mempunyai medan yang tidak dikenali dan tidak dicetak oleh eksport ini: {names}. Lihat dalam "
        "Echoes.",
    ),
    "block_fields_unknown": (
        "This part has fields that this export does not know and does not print: {names}. Look at it in Echoes.",
        "Bahagian ini mempunyai medan yang tidak dikenali dan tidak dicetak oleh eksport ini: {names}. Lihat dalam Echoes.",
    ),
    "block_unknown": (
        "This export does not know this kind of part: {code}. It may hold more than what is printed here.",
        "Eksport ini tidak mengenali jenis bahagian ini: {code}. Kandungannya mungkin lebih daripada yang dicetak di sini.",
    ),
    "words_begin": (
        "The text of the statement begins here. All of it stands beside this line.",
        "Teks pernyataan bermula di sini. Kesemuanya berada di sebelah garisan ini.",
    ),
    "words_end": (
        "The text of the statement ends here. Nothing below belongs to it.",
        "Teks pernyataan tamat di sini. Apa-apa di bawah ini bukan sebahagian daripadanya.",
    ),
    "not_final": ("This statement is not final.", "Pernyataan ini belum muktamad."),
    "q": ("Q", "S"),
    "a": ("A", "J"),
    "readback": ("Read-back", "Pembacaan semula"),
    "readback_officer_read": (
        "The statement was read to the witness by the officer in {language} on {when}.",
        "Pernyataan ini telah dibacakan kepada saksi oleh pegawai dalam {language} pada {when}.",
    ),
    "readback_interpreter": (
        "The statement was read to the witness through the interpreter {who} in {language} on {when}.",
        "Pernyataan ini telah dibacakan kepada saksi melalui jurubahasa {who} dalam {language} pada {when}.",
    ),
    "readback_self_read": (
        "The witness read the statement in {language} on {when}.",
        "Saksi telah membaca sendiri pernyataan ini dalam {language} pada {when}.",
    ),
    "readback_unknown": (
        "The record says that the statement was read back in {language} on {when}, in a way that this export does not know: "
        "{code}.",
        "Rekod menyatakan bahawa pernyataan dibacakan semula dalam {language} pada {when}, dengan cara yang tidak dikenali "
        "eksport ini: {code}.",
    ),
    "readback_no_method": (
        "The record says that the statement was read back in {language} on {when}. It does not say how.",
        "Rekod menyatakan bahawa pernyataan dibacakan semula dalam {language} pada {when}. Caranya tidak dinyatakan.",
    ),
    "readback_unsaid": (
        "This record does not say that the witness confirmed it.",
        "Rekod ini tidak menyatakan bahawa saksi mengesahkannya.",
    ),
    "readback_void": (
        "The statement was opened again after that, so this read-back no longer counts.",
        "Pernyataan ini dibuka semula selepas itu, jadi pembacaan semula ini tidak lagi terpakai.",
    ),
    "closing_left_out": (
        "The form ends with words that say that the text was read back and agreed. They are left out here, because no confirmed "
        "read-back of this version is recorded.",
        "Borang ini berakhir dengan kata-kata bahawa teks telah dibacakan semula dan dipersetujui. Kata-kata itu tidak dicetak "
        "di sini, kerana tiada pembacaan semula yang disahkan direkodkan bagi versi ini.",
    ),
    "closing_unproved": (
        "The last words above belong to the form. They do not prove a read-back: no confirmed read-back of this version is "
        "recorded.",
        "Kata-kata akhir di atas ialah sebahagian daripada borang. Ia tidak membuktikan pembacaan semula: tiada pembacaan semula "
        "yang disahkan direkodkan bagi versi ini.",
    ),
    "signature_unreadable": (
        "Signature picture cannot be shown. SHA-256: {sha}",
        "Gambar tandatangan tidak dapat ditunjukkan. SHA-256: {sha}",
    ),
    "signature_empty": (
        "The signature picture shows nothing. SHA-256: {sha}",
        "Gambar tandatangan ini kosong. SHA-256: {sha}",
    ),
    "records": ("Records", "Rekod"),
    "contradiction": (
        "NOT CONFIRMED: the records of this item contradict the audit log.",
        "TIDAK DISAHKAN: rekod item ini bercanggah dengan log audit.",
    ),
    "log_failed": (
        "NOT CONFIRMED: the audit log failed its check when this file was made.",
        "TIDAK DISAHKAN: log audit gagal dalam semakan semasa fail ini dibuat.",
    ),
    "log_department": ("Log of the department", "Log jabatan"),
    "log_platform": ("Log of the platform", "Log seluruh sistem"),
    "log_passed": ("passed its check", "lulus semakan"),
    "log_fault": ("FAILED its check: {why}", "GAGAL dalam semakan: {why}"),
    "log_entry_changed": ("an entry was changed", "ada catatan yang diubah"),
    "log_shortened": ("entries at the end are missing", "catatan di hujung tiada"),
    "log_no_checkpoint": ("there is no signed checkpoint", "tiada titik semak yang ditandatangani"),
    "log_checkpoint_missing": ("a signed checkpoint is missing", "satu titik semak yang ditandatangani tiada"),
    "log_not_checked": ("it could not be checked", "ia tidak dapat disemak"),
    "subtitle_warnings": (
        "Warnings about the source: {count}. The PDF, Word, text and JSON exports of this item say what they are.",
        "Amaran tentang sumber: {count}. Eksport PDF, Word, teks dan JSON bagi item ini menyatakan butirannya.",
    ),
    "subtitle_marks": (
        "Passages with a mark that these subtitles do not show: {count}. The PDF, Word and text exports show it.",
        "Petikan bertanda yang tidak ditunjukkan dalam sari kata ini: {count}. Eksport PDF, Word dan teks menunjukkannya.",
    ),
    "file_warnings": ("Warnings about the source: {list}", "Amaran tentang sumber: {list}"),
    "file_warnings_count": (
        "Warnings about the source: {count}. Echoes lists them with item {id}.",
        "Amaran tentang sumber: {count}. Echoes menyenaraikannya bersama item {id}.",
    ),
    "numbers": ("numbers differ", "nombor berbeza"),
    "legend_numbers": (
        "The numbers in this line of the translation are not those of the source. Compare them.",
        "Nombor dalam baris terjemahan ini tidak sama dengan nombor dalam sumber. Bandingkan kedua-duanya.",
    ),
    "numbers_lines": (
        'Lines marked "numbers differ" have other numbers than the source.',
        'Baris bertanda "nombor berbeza" mempunyai nombor yang berlainan daripada sumber.',
    ),
    "numbers_places": (
        "The numbers in these places are not those of the source, so compare them: {places}.",
        "Nombor di tempat berikut tidak sama dengan nombor dalam sumber, jadi bandingkan: {places}.",
    ),
    "ticks_places": (
        "Several answers stand beside boxes in these places. Compare the ticks with the original: {places}.",
        "Beberapa jawapan terdapat di sebelah kotak di tempat berikut. Bandingkan tandanya dengan dokumen asal: {places}.",
    ),
    "contradiction_more": ("And {n} more that are not listed here.", "Dan {n} lagi yang tidak disenaraikan di sini."),
    "readback_ok": ("The witness confirmed that it is correct.", "Saksi mengesahkan bahawa ia betul."),
    "corrections": ("Corrections made at read-back", "Pembetulan semasa pembacaan semula"),
    "block": ("Item", "Perkara"),
    "before": ("Before", "Sebelum"),
    "after": ("After", "Selepas"),
    "signatures": ("Signatures", "Tandatangan"),
    "drawn": ("Signature drawn on screen", "Tandatangan pada skrin"),
    "thumbprint": ("Thumbprint", "Cap ibu jari"),
    "no_signatures": ("Not signed yet.", "Belum ditandatangani."),
    "source_lead_signed": (
        "These concern the recording or document that the statement was drawn up from, not the words that the witness {did}. "
        "They are not part of the signed statement. They come from its last reading, which can be later than the statement.",
        "Amaran ini berkaitan dengan rakaman atau dokumen yang menjadi asas pernyataan, bukan kata-kata yang {did} oleh saksi. "
        "Ia bukan sebahagian daripada pernyataan yang ditandatangani. Ia daripada bacaan terakhir, yang mungkin lebih baharu "
        "daripada pernyataan.",
    ),
    "did_confirm_and_sign": ("confirmed and signed", "disahkan dan ditandatangani"),
    "did_sign": ("signed", "ditandatangani"),
    "source_lead": (
        "These concern the recording or document that the statement was drawn up from, not the words of the statement. They are "
        "not part of the statement. They come from its last reading, which can be later than the statement.",
        "Amaran ini berkaitan dengan rakaman atau dokumen yang menjadi asas pernyataan, bukan kata-kata dalam pernyataan. Ia "
        "bukan sebahagian daripada pernyataan. Ia daripada bacaan terakhir, yang mungkin lebih baharu daripada pernyataan.",
    ),
    "traces": ("Changes about speakers and the read-back", "Perubahan tentang penutur dan pembacaan semula"),
    "traces_and_others": ("Speakers, read-back and other statements", "Penutur, pembacaan semula dan pernyataan lain"),
    "others_unlocked": (
        "When this statement was locked, other statements of the same item were not locked",
        "Semasa pernyataan ini dikunci, pernyataan lain bagi item yang sama belum dikunci",
    ),
    "other_statement": (
        "Version {version}, {status}, {language}. Statement ID {id}",
        "Versi {version}, {status}, {language}. ID pernyataan {id}",
    ),
    "hand_true": (
        "Signed on a device handed over for this signature.",
        "Ditandatangani pada peranti yang diserahkan untuk tandatangan ini.",
    ),
    "hand_false": (
        "Signed in the officer's own session, not on a device handed over to this person.",
        "Ditandatangani dalam sesi pegawai sendiri, bukan pada peranti yang diserahkan kepada orang ini.",
    ),
    "hand_unknown": (
        "Not known whether the device was handed over to this person.",
        "Tidak diketahui sama ada peranti diserahkan kepada orang ini.",
    ),
    "traces_lead": (
        "Echoes recorded this while people worked on the statement. It is not part of the words of the statement.",
        "Echoes merekodkan perkara ini semasa pernyataan disediakan. Ia bukan sebahagian daripada kata-kata dalam pernyataan.",
    ),
    "interpreter_dropped": (
        "Read back without an interpreter, although version {versions} was read back through one.",
        "Dibacakan semula tanpa jurubahasa, walaupun versi {versions} dibacakan melalui jurubahasa.",
    ),
    "interpreters_dropped": (
        "Read back without an interpreter, although versions {versions} were read back through one.",
        "Dibacakan semula tanpa jurubahasa, walaupun versi {versions} dibacakan melalui jurubahasa.",
    ),
    "mark_removed": (
        "A mark for words of an unknown speaker was removed",
        "Tanda bagi perkataan penutur yang tidak diketahui telah dibuang",
    ),
    "mark_what": ("What happened", "Apa yang berlaku"),
    "mark_block_removed": (
        "The part of the statement that rested on these words was deleted.",
        "Bahagian pernyataan yang berdasarkan perkataan ini telah dipadam.",
    ),
    "mark_link_removed": (
        "The link from a part of the statement to these words was removed: {block}.",
        "Pautan daripada bahagian pernyataan kepada perkataan ini telah dibuang: {block}.",
    ),
    "mark_other": (
        "This export cannot explain how. Look at it in Echoes.",
        "Eksport ini tidak dapat menerangkan caranya. Lihat dalam Echoes.",
    ),
    "mark_by": ("Removed", "Dibuang"),
    "mark_moved": ("Where the words went", "Ke mana perkataan itu pergi"),
    "mark_moved_to": ("To {blocks}. The mark went with them.", "Ke {blocks}. Tanda itu turut berpindah."),
    "mark_moved_nowhere": (
        "Echoes did not find them in another part of the statement.",
        "Echoes tidak menemuinya dalam bahagian lain pernyataan.",
    ),
    "mark_confirmed": ("Before that", "Sebelum itu"),
    "mark_was_confirmed": (
        "Somebody had confirmed the part with these words.",
        "Seseorang telah mengesahkan bahagian dengan perkataan ini.",
    ),
    "words_at": ("Place of the words", "Tempat perkataan"),
    "words_gone": ("No longer in the transcript under this number.", "Tiada lagi dalam transkrip di bawah nombor ini."),
    "speaker_named": ("A speaker was named afterwards", "Penutur dinamakan kemudian"),
    "named_as": ("Named as", "Dinamakan sebagai"),
    "named_by": ("Named", "Dinamakan"),
    "named_used": ("Used in", "Digunakan dalam"),
    "in_version": ("{when} by {who}, version {version}", "{when} oleh {who}, versi {version}"),
    "item_number": ("item {number}", "perkara {number}"),
    "item_gone": ("a part that is no longer in the statement", "bahagian yang tiada lagi dalam pernyataan"),
    "sent_back": ("Versions that were sent back", "Versi yang dikembalikan"),
    "sent_back_lead": (
        "These versions of the statement do not count, and neither do their signatures. Only what stands under Signatures above "
        "belongs to the present version. The pictures of the old signatures are not printed.",
        "Versi pernyataan ini tidak lagi terpakai, begitu juga tandatangannya. Hanya apa yang ada di bawah Tandatangan di atas "
        "milik versi semasa. Gambar tandatangan lama tidak dicetak.",
    ),
    "sent_back_version": ("Version {version}: sent back, no longer counts", "Versi {version}: dikembalikan, tidak lagi terpakai"),
    "sent_back_why": ("Why", "Sebab"),
    "sent_back_by": ("Sent back", "Dikembalikan"),
    "sent_back_words": ("Remark, typed by that person", "Catatan yang ditaip oleh orang itu"),
    "sent_back_signed": ("Had signed", "Telah menandatangani"),
    "sent_back_signature": (
        "{name}, {role}, {when} ({method}). This signature no longer counts.",
        "{name}, {role}, {when} ({method}). Tandatangan ini tidak lagi terpakai.",
    ),
    "sent_back_nobody": ("Nobody had signed this version.", "Tiada sesiapa menandatangani versi ini."),
    "sent_back_signer_refused": (
        "{signer}: refused to sign, or took the signature back.",
        "{signer}: enggan menandatangani, atau menarik balik tandatangan.",
    ),
    "sent_back_signer_unavailable": (
        "{signer}: could not sign, because the person was not available.",
        "{signer}: tidak dapat menandatangani kerana orang itu tidak dapat hadir.",
    ),
    "sent_back_signature_invalid": (
        "{signer}: the signature is not valid, for example given by the wrong person or not usable as a picture.",
        "{signer}: tandatangan tidak sah, contohnya diberi oleh orang yang salah atau gambarnya tidak boleh digunakan.",
    ),
    "sent_back_text_wrong": ("The text of the statement was wrong.", "Teks pernyataan itu salah."),
    "sent_back_speaker_unclear": (
        "It was not clear who said some of the words.",
        "Tidak jelas siapa yang mengucapkan sebahagian perkataan.",
    ),
    "sent_back_other": ("Another reason.", "Sebab lain."),
    "sent_back_none": ("No reason was recorded in a fixed form.", "Tiada sebab direkodkan dalam bentuk tetap."),
    "sent_back_unknown": (
        "A reason that this export cannot explain. Look at it in Echoes.",
        "Sebab yang tidak dapat diterangkan dalam eksport ini. Lihat dalam Echoes.",
    ),
    "integrity": ("Record", "Rekod"),
    "content_sha": ("SHA-256 of statement content", "SHA-256 kandungan pernyataan"),
    "ai_blocks": (
        "First drafted by a machine from the {source}, then reviewed: {list}.",
        "Didraf oleh mesin daripada {source}, kemudian disemak: {list}.",
    ),
    "ai_blocks_unknown": (
        "First drafted by a machine from the {source}: {list}.",
        "Didraf oleh mesin daripada {source}: {list}.",
    ),
    "ai_blocks_open": (
        "First drafted by a machine from the {source}. The review is not finished: {list}.",
        "Didraf oleh mesin daripada {source}. Semakan belum selesai: {list}.",
    ),
    "from_recording": ("recording", "rakaman"),
    "from_document": ("document", "dokumen"),
    "from_image": ("picture", "gambar"),
    "from_web": ("web page", "laman web"),
    "bilingual": ("Bilingual document", "Dokumen dwibahasa"),
    "original_text": ("Original", "Asal"),
    "period": ("Period", "Tempoh"),
    "scope": ("Scope", "Skop"),
    "run_by": ("Run by", "Dijalankan oleh"),
    "run_at": ("Run at", "Dijalankan pada"),
    "definitions": ("What the figures mean", "Maksud angka"),
    "no_rows": ("Nothing to report for this period.", "Tiada apa-apa untuk dilaporkan bagi tempoh ini."),
    "video": ("Video", "Video"),
    "audio": ("Audio", "Audio"),
    "document": ("Document", "Dokumen"),
    "image": ("Image", "Imej"),
    "web": ("Web page", "Laman web"),
    "public": ("Public", "Umum"),
    "internal": ("Internal", "Dalaman"),
    "confidential": ("Confidential", "Sulit"),
    "restricted": ("Highly confidential", "Sangat sulit"),
    "yes": ("Yes", "Ya"),
    "no": ("No", "Tidak"),
}

_LANGUAGES: dict[str, tuple[str, str]] = {
    "en": ("English", "Bahasa Inggeris"),
    "ms": ("Malay", "Bahasa Melayu"),
    "zh": ("Mandarin Chinese", "Bahasa Mandarin"),
    "yue": ("Cantonese", "Bahasa Kantonis"),
    "ta": ("Tamil", "Bahasa Tamil"),
    "hi": ("Hindi", "Bahasa Hindi"),
    "id": ("Indonesian", "Bahasa Indonesia"),
    "bn": ("Bengali", "Bahasa Benggali"),
    "ne": ("Nepali", "Bahasa Nepal"),
    "my": ("Burmese", "Bahasa Burma"),
    "vi": ("Vietnamese", "Bahasa Vietnam"),
    "th": ("Thai", "Bahasa Thai"),
    "ar": ("Arabic", "Bahasa Arab"),
    "zh-Hant": ("Traditional Chinese", "Bahasa Cina Tradisional"),
    "fr": ("French", "Bahasa Perancis"),
    "de": ("German", "Bahasa Jerman"),
    "es": ("Spanish", "Bahasa Sepanyol"),
    "pt": ("Portuguese", "Bahasa Portugis"),
    "it": ("Italian", "Bahasa Itali"),
    "nl": ("Dutch", "Bahasa Belanda"),
    "ru": ("Russian", "Bahasa Rusia"),
    "uk": ("Ukrainian", "Bahasa Ukraine"),
    "pl": ("Polish", "Bahasa Poland"),
    "cs": ("Czech", "Bahasa Czech"),
    "ro": ("Romanian", "Bahasa Romania"),
    "hu": ("Hungarian", "Bahasa Hungary"),
    "el": ("Greek", "Bahasa Yunani"),
    "tr": ("Turkish", "Bahasa Turki"),
    "sv": ("Swedish", "Bahasa Sweden"),
    "da": ("Danish", "Bahasa Denmark"),
    "no": ("Norwegian", "Bahasa Norway"),
    "fi": ("Finnish", "Bahasa Finland"),
    "ur": ("Urdu", "Bahasa Urdu"),
    "tl": ("Filipino", "Bahasa Filipino"),
    "fil": ("Filipino", "Bahasa Filipino"),
    "ja": ("Japanese", "Bahasa Jepun"),
    "ko": ("Korean", "Bahasa Korea"),
}


class Labels:
    def __init__(self, locale: str | None):
        self.locale = "ms" if locale == "ms" else "en"
        self._at = 1 if self.locale == "ms" else 0

    def __call__(self, key: str, **values: object) -> str:
        text = _WORDS[key][self._at]
        return text.format(**values) if values else text

    def any(self, key: str) -> str:
        """The label if there is one, else the key itself."""
        return _WORDS[key][self._at] if key in _WORDS else key

    def translation_notice(self, corrected: list[bool], places: str = "") -> str:
        """`corrected`: for each line, whether a person corrected it. `places`: which ones, where the lines have no marks."""
        if not any(corrected):
            return self("machine_translation")
        if all(corrected):
            return self("translation_corrected")
        return self("machine_translation_corrected_places", places=places) if places else self("machine_translation_corrected")

    def language(self, code: str | None) -> str:
        if not code:
            return ""
        known = _LANGUAGES.get(code) or _LANGUAGES.get(code.split("-")[0].lower())
        return known[self._at] if known else code
