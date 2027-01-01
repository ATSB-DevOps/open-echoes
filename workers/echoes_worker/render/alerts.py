"""The warnings about a source in plain words, for the first page of an export (contract section 15)."""

from __future__ import annotations

from unicodedata import category

from .capture import length
from .show import clock, duration

_MOST = 12
_LONGEST = 40  # characters of a name

_SAYS: dict[str, tuple[str, str]] = {
    "media_incomplete": (
        "The recording is not complete: {decoded} of {expected} could be read.",
        "Rakaman tidak lengkap: {decoded} daripada {expected} dapat dibaca.",
    ),
    "media_cut": (
        "The recording appears to be cut off after {decoded}.",
        "Rakaman nampaknya terputus selepas {decoded}.",
    ),
    "media_damaged": (
        "The recording is damaged. Words may be missing at: {places}.",
        "Rakaman rosak. Perkataan mungkin hilang pada: {places}.",
    ),
    "media_damaged_somewhere": (
        "Parts of the recording are damaged. Words may be missing.",
        "Sebahagian rakaman rosak. Perkataan mungkin hilang.",
    ),
    "media_moved": (
        "Times after that point may be too early.",
        "Masa selepas titik itu mungkin terlalu awal.",
    ),
    "recording_interrupted": (
        "The recording device reported this. It is not something that Echoes measured:",
        "Peranti rakaman melaporkan perkara ini. Echoes tidak mengukurnya:",
    ),
    "interrupted_missing": (
        "sound is missing (places where this was noticed: {count}, together {length}). It can be missing in short pieces, "
        "spread over the time before each place.",
        "ada bunyi yang hilang (tempat ia dikesan: {count}, jumlah {length}). Ia mungkin hilang sedikit demi sedikit dalam "
        "tempoh sebelum setiap tempat.",
    ),
    "interrupted_silent": (
        "parts of the recording are silent because the microphone was muted (number: {count}, together {length}).",
        "ada bahagian rakaman yang senyap kerana mikrofon dibisukan (bilangan: {count}, jumlah {length}).",
    ),
    "interrupted_unsorted": (
        "sound is missing or silent (places where this was noticed: {count}, together about {length}). What is missing can be "
        "spread in short pieces over the time before each place.",
        "ada bunyi yang hilang atau senyap (tempat ia dikesan: {count}, jumlah kira-kira {length}). Apa yang hilang mungkin "
        "berlaku sedikit demi sedikit dalam tempoh sebelum setiap tempat.",
    ),
    "interrupted_total": ("total in the report: {differs}", "jumlah dalam laporan: {differs}"),
    "interrupted_end": (
        "the recording ended by itself, nobody stopped it. What was said afterwards is not in it.",
        "rakaman terhenti sendiri, bukan dihentikan oleh sesiapa. Apa yang dikatakan selepas itu tiada di dalamnya.",
    ),
    "earlier_interruption_reported": (
        "The same recording, or one that begins in the same way, was uploaded before (times: {count}). At that time the "
        "recording device reported an interruption, which Echoes did not measure:",
        "Rakaman yang sama, atau yang bermula dengan cara yang sama, pernah dimuat naik sebelum ini (bilangan kali: {count}). "
        "Pada masa itu peranti rakaman melaporkan gangguan, yang tidak diukur oleh Echoes:",
    ),
    "earlier_end": (
        "the recording ended by itself, nobody stopped it.",
        "rakaman terhenti sendiri, bukan dihentikan oleh sesiapa.",
    ),
    "earlier_other_report": (
        "This time the file came with a different report.",
        "Kali ini fail datang dengan laporan yang berbeza.",
    ),
    "earlier_no_report": (
        "This time the file came without any report of the device.",
        "Kali ini fail datang tanpa sebarang laporan peranti.",
    ),
    "recording_length_differs": (
        "The recording device reported a length of {reported}, but Echoes measured {measured}.",
        "Peranti rakaman melaporkan tempoh {reported}, tetapi Echoes mengukur {measured}.",
    ),
    "length_longer": (
        "The file is longer than the device says by {length}.",
        "Fail ini lebih panjang daripada laporan peranti sebanyak {length}.",
    ),
    "length_shorter": (
        "The file is shorter than the device says by {length}. Sound may be missing.",
        "Fail ini lebih pendek daripada laporan peranti sebanyak {length}. Mungkin ada bunyi yang hilang.",
    ),
    "length_pauses": (
        "The device did not say whether the recording was paused.",
        "Peranti tidak menyatakan sama ada rakaman pernah dijeda.",
    ),
    "text_layer_unreliable": (
        "The text stored in the file may be wrong on page {pages}. Compare it with the original.",
        "Teks yang disimpan dalam fail mungkin salah pada halaman {pages}. Bandingkan dengan fail asal.",
    ),
    "no_words_found": (
        "No words were found in this file. It holds pictures.",
        "Tiada perkataan ditemui dalam fail ini. Fail ini mengandungi gambar.",
    ),
    "page_images_not_read": (
        "Pictures of text were not read on page {pages}. Their content is missing here.",
        "Gambar teks tidak dibaca pada halaman {pages}. Kandungannya tiada di sini.",
    ),
    "formula_results_missing": (
        "Cells with a formula but no saved result: {cells}. Their values are missing here or shown as 0.",
        "Sel dengan formula tetapi tiada hasil yang disimpan: {cells}. Nilainya tiada di sini atau ditunjukkan sebagai 0.",
    ),
    "embedded_content_skipped": (
        "Parts placed inside the document that were not read: {count}.",
        "Bahagian yang dimasukkan dalam dokumen tetapi tidak dibaca: {count}.",
    ),
    "encoding_guessed": (
        "The file does not say how its letters are stored. {charset} was assumed, so some letters may be wrong.",
        "Fail tidak menyatakan cara hurufnya disimpan. {charset} diandaikan, jadi sesetengah huruf mungkin salah.",
    ),
    "other_audio_tracks": (
        "The recording has other sound tracks that were not transcribed: {tracks}.",
        "Rakaman mempunyai trek bunyi lain yang tidak ditranskripsi: {tracks}.",
    ),
    "second_model_heard_more": (
        "The second speech model heard speech that is missing here at: {places}.",
        "Model pertuturan kedua mendengar pertuturan yang tiada di sini pada: {places}.",
    ),
    "join_uncertain": (
        "Two parts of the recording overlap but do not agree at: {places}. Words may be repeated or missing there.",
        "Dua bahagian rakaman bertindih tetapi tidak sepadan pada: {places}. Perkataan mungkin berulang atau hilang di situ.",
    ),
    "form_not_read": (
        "The file holds a form that could not be read. What was filled in is missing here.",
        "Fail mengandungi borang yang tidak dapat dibaca. Apa yang diisi tiada di sini.",
    ),
    "pictures_not_read": (
        "Pictures inside the document that were not read: {count}{where}. Any text in them is missing here.",
        "Gambar dalam dokumen yang tidak dibaca: {count}{where}. Sebarang teks di dalamnya tiada di sini.",
    ),
    "text_layer_from_scan": (
        "Scanned pages: {pages}. Their text was read by the scanner and was not checked. Stamps and handwriting on them were "
        "not read.",
        "Halaman yang diimbas: {pages}. Teksnya dibaca oleh pengimbas dan tidak disemak. Cop dan tulisan tangan padanya tidak "
        "dibaca.",
    ),
    "speech_without_words": (
        "Somebody seems to speak, but the speech model returned no words at: {places}. Listen to the recording there.",
        "Seseorang kedengaran bercakap, tetapi model pertuturan tidak memberi perkataan pada: {places}. Dengar rakaman di situ.",
    ),
    "faint_words_unsure": (
        "Faint sound at: {places}. The words there came only when this part was sent once more by itself. A speech model can "
        "make up words from faint sound. Listen to the recording there before you rely on them.",
        "Bunyi perlahan pada: {places}. Perkataan di situ diterima hanya apabila bahagian ini dihantar sekali lagi secara "
        "berasingan. Model pertuturan boleh mereka-reka perkataan daripada bunyi perlahan. Dengar rakaman di situ "
        "sebelum bergantung padanya.",
    ),
    "words_stretched": (
        "The speech model spread a single word over more than 30 seconds at: {places}. The passage shows only the first 30 "
        "seconds. Listen to the whole stretch, because other words may be missing.",
        "Model pertuturan meregangkan satu perkataan melebihi 30 saat pada: {places}. Petikan menunjukkan 30 saat pertama "
        "sahaja. Dengar keseluruhan bahagian itu kerana mungkin ada perkataan lain yang hilang.",
    ),
    "fields_not_shown": (
        "Hidden fields of a form on this page, whose content is not shown here: {count}.",
        "Medan borang tersembunyi pada halaman ini yang kandungannya tidak ditunjukkan di sini: {count}.",
    ),
    "sound_without_words": (
        "Sound without words at: {places}. It has steady tones, like music or ringing, not speech. Two requests gave no words.",
        "Bunyi tanpa perkataan pada: {places}. Nadanya tetap seperti muzik atau deringan, bukan pertuturan. Dua permintaan tidak "
        "memberi perkataan.",
    ),
    "tracked_changes": (
        "The document has tracked changes that nobody has settled: {count}. The text here is the version with the changes. What "
        "stood there before is shown beside it.",
        "Dokumen ini mempunyai perubahan yang dijejak dan belum diputuskan: {count}. Teks di sini ialah versi selepas perubahan. "
        "Apa yang ada sebelumnya ditunjukkan di sebelahnya.",
    ),
    "hidden_content": (
        "The file hides content that is included here: {places}. Whoever opens the file does not see it.",
        "Fail ini menyembunyikan kandungan yang disertakan di sini: {places}. Sesiapa yang membuka fail tidak melihatnya.",
    ),
    "hidden_passages": (
        "Hidden passages that are included here and marked: {count}. Whoever opens the file does not see them.",
        "Petikan tersembunyi yang disertakan dan ditandakan di sini: {count}. Sesiapa yang membuka fail tidak melihatnya.",
    ),
    "struck_out": (
        "Text in the file is struck out: {count}. It is not part of the text here, but is shown beside it as what stood there "
        "before.",
        "Ada teks yang dipotong dengan garis dalam fail: {count}. Ia bukan sebahagian daripada teks di sini, tetapi ditunjukkan "
        "di sebelahnya sebagai apa yang ada sebelumnya.",
    ),
    "page_styles_not_read": (
        "The style rules of this page are too many to check them all. Text that the page hides or strikes out may not be marked.",
        "Peraturan gaya halaman ini terlalu banyak untuk disemak semuanya. Teks yang disembunyikan atau dipotong mungkin tidak "
        "ditandakan.",
    ),
    "numbers_differ": (
        "Passages whose translation has other numbers than the original: {count}. Compare them with the original.",
        "Petikan yang terjemahannya mempunyai angka yang berlainan daripada teks asal: {count}. Bandingkan dengan teks asal.",
    ),
    "ticks_to_compare": (
        "Passages of the translated file with several answers beside boxes: {count}. Compare the ticks with the original.",
        "Petikan dalam fail terjemahan yang mempunyai beberapa jawapan di sebelah kotak: {count}. Bandingkan tandanya dengan "
        "dokumen asal.",
    ),
    "corrections_not_written": (
        "Corrections by a person that could not be written into the translated file: {count}. The file itself lists them.",
        "Pembetulan terjemahan oleh manusia yang tidak dapat ditulis ke dalam fail: {count}. Fail itu menyenaraikannya.",
    ),
    "corrections_outdated": (
        "Corrections by a person that were made before the source text was changed: {count}. They were kept. Compare them with "
        "the source text.",
        "Pembetulan terjemahan oleh manusia yang dibuat sebelum teks sumber diubah: {count}. Pembetulan itu dikekalkan. "
        "Bandingkan dengan teks sumber.",
    ),
    "table_headers_kept": ("Column names of tables were left as they are.", "Nama lajur jadual dikekalkan."),
    "values_used_by_formulas_kept": (
        "Words that formulas use were left as they are.",
        "Perkataan yang digunakan formula dikekalkan.",
    ),
    "formatting_simplified": ("Some formatting inside sentences was simplified.", "Sebahagian format di dalam ayat dipermudah."),
    "chart_text_skipped": ("Text inside charts was not translated.", "Teks di dalam carta tidak diterjemah."),
    "drawing_text_skipped": ("Text inside drawings was not translated.", "Teks di dalam lukisan tidak diterjemah."),
    "comments_skipped": ("Comments in the document were not translated.", "Ulasan dalam dokumen tidak diterjemah."),
    "text_not_read": (
        "Passages of the file that stand where Echoes cannot read them: {count}. They are missing here.",
        "Petikan dalam fail yang berada di tempat yang tidak dapat dibaca oleh Echoes: {count}. Petikan itu tiada di sini.",
    ),
    "cues_damaged": (
        "Damaged places in the subtitle file: {count}. All words were kept, but the times may be wrong. Compare lines {lines} of "
        "the file with the original.",
        "Bahagian fail sari kata yang rosak: {count}. Semua perkataan dikekalkan, tetapi masanya mungkin salah. Bandingkan baris "
        "{lines} dalam fail dengan teks asal.",
    ),
    "drawings_not_read": (
        "Drawn marks, such as circles, signatures or tick boxes, that could not be read on page {pages}. Look at the original.",
        "Tanda yang dilukis, seperti bulatan, tandatangan atau kotak tanda, yang tidak dapat dibaca pada halaman {pages}. "
        "Lihat fail asal.",
    ),
    "file_repaired": (
        "This PDF is damaged. What could still be read is here, but parts may be missing. Compare it with the original.",
        "PDF ini rosak. Apa yang masih boleh dibaca ada di sini, tetapi sebahagiannya mungkin tiada. Bandingkan "
        "dengan fail asal.",
    ),
    "marks_not_decided": (
        "Boxes or marks on page {pages}: compare with the original. Echoes does not decide whether something is ticked, crossed "
        "out or circled. Places: {count}.",
        "Kotak atau tanda pada halaman {pages}: bandingkan dengan fail asal. Echoes tidak menentukan sama ada sesuatu "
        "ditanda, dipotong atau dibulatkan. Bilangan tempat: {count}.",
    ),
    "tables_unsure": (
        "A table on page {pages} could not be read with certainty. A figure there may stand in the wrong column. Compare the "
        "rows with the original.",
        "Jadual pada muka surat {pages} tidak dapat dibaca dengan pasti. Angka di situ mungkin berada dalam lajur yang salah. "
        "Bandingkan baris itu dengan fail asal.",
    ),
    "table_continues": (
        "A table goes on over page {pages}, where its column names are not printed again. The columns are in the same order.",
        "Jadual bersambung pada muka surat {pages}, dan nama lajurnya tidak dicetak semula di situ. Susunan lajurnya sama.",
    ),
    "looks_not_decided": (
        "Form fields, scripts or styles that can change how the words look: compare with the original. A browser may show these "
        "places differently, also hidden or struck out. Places: {count}{paragraphs}.",
        "Medan borang, skrip atau gaya yang boleh mengubah rupa perkataan: bandingkan dengan fail asal. Pelayar mungkin "
        "memaparkan tempat ini secara berlainan, juga tersembunyi atau dipotong. Bilangan tempat: {count}{paragraphs}.",
    ),
    "cells_not_decided": (
        "Cells whose colours, rules or number formats in the workbook can hide them, strike them out or show other words: "
        "compare with the original. Cells: {count}, on {places}.",
        "Sel yang boleh disembunyikan, dipotong atau dipaparkan dengan perkataan lain oleh warna, peraturan atau format nombor "
        "buku kerja: bandingkan dengan fail asal. Sel: {count}, pada {places}.",
    ),
    "formulas_not_judged": (
        "Formulas that compare cells in a way that Echoes cannot follow: {count}, on {places}. Their results can change through "
        "the translation. Compare them with the original after the file has been worked out again.",
        "Formula yang membandingkan sel dengan cara yang tidak dapat diikuti oleh Echoes: {count}, pada {places}. Hasilnya boleh "
        "berubah kerana terjemahan. Bandingkan dengan fail asal selepas fail dikira semula.",
    ),
    "cell_colours_not_read": (
        "Cells with bars, signs or a scale of colours, which are not shown here: {count}, on {places}.",
        "Sel dengan bar, tanda atau skala warna yang tidak ditunjukkan di sini: {count}, pada {places}.",
    ),
    "lines_not_translated": (
        "Passages left in the source language because their translation did not keep what is filled in or ticked there: {count}.",
        "Petikan yang dibiarkan dalam bahasa asal kerana terjemahannya tidak mengekalkan apa yang diisi atau ditanda: {count}.",
    ),
    "descriptions_not_read": (
        "Texts that belong to the file but not to what it says, such as descriptions of pictures, hints in empty fields and the "
        "title in the browser: {count}.",
        "Teks dalam fail yang bukan sebahagian daripada kandungannya, seperti keterangan gambar, petunjuk dalam medan kosong dan "
        "tajuk dalam pelayar: {count}.",
    ),
    "list_numbers_not_read": (
        "Numbers that the program itself puts before the paragraphs of a list are not shown here. Paragraphs: {count}.",
        "Nombor yang diletakkan oleh program di hadapan perenggan senarai tidak ditunjukkan di sini. Perenggan: {count}.",
    ),
    "external_template_removed": (
        "A link to a template outside the file was removed.",
        "Pautan kepada templat di luar fail dibuang.",
    ),
    "pivot_tables_not_updated": ("Pivot tables show their old values.", "Jadual pangsi menunjukkan nilai lama."),
    "repeated_pictures_not_read": (
        "Pictures that every page repeats, such as logos, were not read.",
        "Gambar yang berulang pada setiap halaman, seperti logo, tidak dibaca.",
    ),
    "layout_text_not_read": (
        "Text on the slide layouts of the presentation, which every slide repeats, was not translated.",
        "Teks pada reka letak slaid persembahan, yang berulang pada setiap slaid, tidak diterjemah.",
    ),
    "main_text_only": ("Only the main text of the web page was taken.", "Hanya teks utama laman web diambil."),
    "length_not_stated": (
        "The recording does not say how long it should be, so a missing end cannot be ruled out.",
        "Rakaman tidak menyatakan panjangnya, jadi ada kemungkinan bahagian akhirnya hilang.",
    ),
    "quiet_part_skipped": (
        "Too quiet to be transcribed: {places}.",
        "Terlalu perlahan untuk ditranskripsi: {places}.",
    ),
    "part_without_words": (
        "Sound without words, which does not sound like speech: {places}.",
        "Bunyi tanpa perkataan yang tidak kedengaran seperti pertuturan: {places}.",
    ),
    "playback_missing": (
        "No copy for playing could be made. The text was made from the original.",
        "Salinan untuk dimainkan tidak dapat dibuat. Teks dibuat daripada fail asal.",
    ),
    "other": ("The source has a warning with the code {code}.", "Sumber ini mempunyai amaran dengan kod {code}."),
}


def _list(value: object) -> str:
    """A number, or a list of them, written out. Lists of times become ranges."""
    if not isinstance(value, list):
        return str(value)
    out = [_span(v) if isinstance(v, list) else str(v) for v in value[:_MOST]]
    return ", ".join(out) + (f" (+{len(value) - _MOST})" if len(value) > _MOST else "")


def _span(times: list) -> str:
    first, last = clock(times[0]), clock(times[-1])
    return first if first == last else f"{first}–{last}"


def _place(place: str, at: int, names_of: dict[str, str]) -> str:
    """The way people say "sheet3/rows4-9"."""
    names = {
        "sheet": ("sheet", "helaian"),
        "slide": ("slide", "slaid"),
        "rows": ("rows", "baris"),
        "columns": ("columns", "lajur"),
    }
    out = []
    for part in place.split("/"):
        name = part.rstrip("0123456789-")
        out.append(f"{names[name][at]} {part[len(name) :].replace('-', '–')}" + names_of.get(part, ""))
    return ", ".join(out)


def _hidden_sheets(view, places: list) -> dict[str, str]:
    """The names of the sheets in a warning, which holds only their numbers because it is kept outside the case. The passages of
    those sheets have the names, in the same order. They come from the file: cleaned and shortened."""
    sheets = list(dict.fromkeys(p for p in (str(place).split("/")[0] for place in places) if p.startswith("sheet")))
    here = [str(s.get("locator") or "") for s in view.segments if "hidden_in_file" in (s.get("flags") or [])]
    names = list(dict.fromkeys(place.rpartition("!")[0] for place in here if "!" in place))
    if len(sheets) != len(names):
        return {}
    return {sheet: f" (“{_name(name)}”)" for sheet, name in zip(sheets, names, strict=True)}


def _name(text: str) -> str:
    """A name from a file, without signs that turn or hide what stands beside it."""
    kept = "".join(" " if category(c)[0] in "ZC" else c for c in text)
    kept = " ".join(kept.split())
    return kept if len(kept) <= _LONGEST else kept[: _LONGEST - 1] + "…"


def _interrupted(params: dict, says, view) -> str:
    """The counts of the warning do not tell what is silent from what is missing. The report in the item does."""
    count, total = int(params["missing"]), int(params["missing_ms"])
    known = view.capture.missing
    out = []
    if len(known) == count:
        for key, some in zip(("interrupted_missing", "interrupted_silent"), view.capture.sorted_out(), strict=True):
            if some:
                out.append(says(key, count=f"{len(some):,}", length=view.capture.together(some)))
        if differs := view.capture.differs(total):
            out.append(says("interrupted_total", differs=differs))
    elif count:
        out.append(says("interrupted_unsorted", count=f"{count:,}", length=length(total)))
    if params["ended_by_itself"] is True:
        out.append(says("interrupted_end"))
    if not out:
        raise ValueError
    return _after(says("recording_interrupted"), out)


def _after(lead: str, said: list[str]) -> str:
    """The first of these goes on after the colon, the others are sentences."""
    return " ".join([lead, *(text[0].upper() + text[1:] if n else text for n, text in enumerate(said))])


def _interrupted_before(params: dict, says) -> str:
    out = []
    if count := int(params["missing"]):
        out.append(says("interrupted_unsorted", count=f"{count:,}", length=length(int(params["missing_ms"]))))
    if params["ended_by_itself"] is True:
        out.append(says("earlier_end"))
    if not out:
        raise ValueError
    lead = says("earlier_interruption_reported", count=f"{int(params['earlier']):,}")
    return _after(lead, [*out, says("earlier_other_report" if params["report_given"] is True else "earlier_no_report")])


def _length_differs(params: dict, says) -> str:
    reported, measured = int(params["reported_ms"]), int(params["measured_ms"])
    out = [
        says("recording_length_differs", reported=length(reported), measured=length(measured)),
        says("length_longer" if measured > reported else "length_shorter", length=length(abs(measured - reported))),
    ]
    return " ".join(out if params["pauses_known"] is True else [*out, says("length_pauses")])


def _sentence(code: str, params: dict, at: int, view) -> str:
    says = lambda key, **values: _SAYS[key][at].format(**values)  # noqa: E731
    if code == "media_incomplete":
        decoded = duration(params["decoded_ms"])
        if params.get("expected_ms"):
            return says(code, decoded=decoded, expected=duration(params["expected_ms"]))
        return says("media_cut", decoded=decoded)
    if code == "recording_interrupted":
        return _interrupted(params, says, view)
    if code == "earlier_interruption_reported":
        return _interrupted_before(params, says)
    if code == "recording_length_differs":
        return _length_differs(params, says)
    if code == "media_damaged":
        gaps = params.get("gaps")
        if not isinstance(gaps, list) or not gaps:
            return says("media_damaged_somewhere")
        moved = any(g[0] == g[-1] for g in gaps)
        return says(code, places=_list(gaps)) + (" " + says("media_moved") if moved else "")
    if code in (
        "second_model_heard_more",
        "speech_without_words",
        "faint_words_unsure",
        "sound_without_words",
        "quiet_part_skipped",
        "part_without_words",
        "words_stretched",
    ):
        return says(code, places=_list(params["ranges"]))
    if code == "join_uncertain":
        return says(code, places=_list([[v] for v in params["at_ms"]]))
    if code == "hidden_content":
        if not params.get("places"):
            return says("hidden_passages", count=int(params["count"]))
        names = _hidden_sheets(view, params["places"])
        places = [_place(str(p), at, names) for p in params["places"]]
        text = says(code, places="; ".join(places[:_MOST]) + (f" (+{len(places) - _MOST})" if len(places) > _MOST else ""))
        return text + (" " + says("hidden_passages", count=int(params["count"])) if params.get("count") else "")
    if code == "looks_not_decided":
        some = params.get("paragraphs")
        word = ("; paragraph {}", "; perenggan {}")[at]
        return says(code, count=params["count"], paragraphs=word.format(_list(some)) if some else "")
    if code in ("cells_not_decided", "cell_colours_not_read", "formulas_not_judged"):
        places = [_place(str(p), at, {}) for p in params["places"]]
        more = f" (+{len(places) - _MOST})" if len(places) > _MOST else ""
        return says(code, count=params["count"], places="; ".join(places[:_MOST]) + more)
    if code == "pictures_not_read":
        words = {"slides": ("slide", "slaid"), "sheets": ("sheet", "helaian")}
        where = [f" ({word[at]} {_list(params[key])})" for key, word in words.items() if params.get(key)]
        return says(code, count=params["count"], where="".join(where))
    return says(code, **{name: _list(value) for name, value in params.items()})


def alerts(view, every: bool = False) -> list[dict]:
    """Serious warnings of the source with what a reviewer said about each. `every`: also those that are only for information."""
    t, out = view.t, []
    for warning in view.c.get("warnings") or []:
        if not (warning.get("serious") or every):
            continue
        code = str(warning.get("code"))
        try:
            text = _sentence(code, warning.get("params") or {}, 1 if t.locale == "ms" else 0, view)
        except (KeyError, TypeError, ValueError, IndexError):
            text = _SAYS["other"][1 if t.locale == "ms" else 0].format(code=view.short(code, _LONGEST))
        by = warning.get("acknowledged_by")
        if warning.get("acknowledged_at"):
            answer = t("acknowledged", who=view.person(by), when=view.dates.moment(warning["acknowledged_at"]))
            answer += f" {view.quoted(warning['note'])}" if warning.get("note") else ""
        else:
            answer = t("not_acknowledged" if warning.get("serious") else "for_information")
        out.append({"text": text, "answer": answer})
    return out
