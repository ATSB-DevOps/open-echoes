"""HTML to PDF/A with WeasyPrint. Nothing outside the given HTML and the installed fonts is ever read."""

from __future__ import annotations

import contextlib
import functools
import io
import re
import unicodedata

import pydyf
import weasyprint
from fontTools.ttLib import TTFont
from weasyprint import pdf as _pdf
from weasyprint.draw import text as _draw

VARIANT = "pdf/a-2a"  # tagged, so screen readers and copy-and-paste follow the reading order

# Scripts whose letters are drawn in another order or joined: South Asian, Arabic, Thai to Khmer, Hebrew.
_COMPLEX = ((0x0590, 0x08FF), (0x0900, 0x0DFF), (0x0E00, 0x109F), (0x1780, 0x17FF))

_LIGATURES = {chr(code) for code in range(0xFB00, 0xFB07)}
_LAST_MOVE = re.compile(r">(-?[\d.]+)$")


def _complex(text: str) -> bool:
    return any(low <= ord(char) <= high for char in text for low, high in _COMPLEX)


@contextlib.contextmanager
def _moves_first(stream):
    """Write a move that ends one piece of text at the start of the next piece instead.

    Both are allowed, but the PDF reader in Chrome and Edge ignores the first form. A full stop after a Tamil word was then
    drawn on top of the word.
    """
    show, choose = stream.show_text, stream.set_font_size
    size, held = 1.0, 0.0

    def set_font_size(font, new):
        nonlocal size, held
        held, size = held * size / (new or 1), new or 1
        choose(font, new)

    def show_text(text):
        nonlocal held
        if held:
            text = f"{held:.3f}{text}"
            held = 0.0
        end = _LAST_MOVE.search(text)
        if end:
            held = float(end[1])
            text = text[: end.start(1)]
        if text:
            show(text)

    stream.show_text, stream.set_font_size = show_text, set_font_size
    try:
        yield
    finally:
        del stream.show_text, stream.set_font_size


def _install() -> None:
    """Give Tamil and similar scripts a correct text layer.

    WeasyPrint draws them well but records only which glyph stands for which letters, so copying or searching Tamil gives
    wrong text. Each such line therefore also carries its real text (ActualText), and glyphs get their own letter.
    """
    if getattr(_draw, "_echoes", False):
        return
    draw_line = _draw.draw_first_line
    build_fonts = _pdf.build_fonts_dictionary

    @functools.wraps(draw_line)
    def with_text(stream, textbox, *args):
        real = textbox.text if _complex(textbox.text) else None
        if real is None:
            with _moves_first(stream):
                return draw_line(stream, textbox, *args)
        stream.begin_marked_content("Span", pydyf.Dictionary({"ActualText": pydyf.String(real)}))
        try:
            with _moves_first(stream):
                return draw_line(stream, textbox, *args)
        finally:
            stream.end_marked_content()

    @functools.wraps(build_fonts)
    def with_letters(pdf, fonts, *args):
        for font in fonts.values():
            odd = [glyph for glyph, text in font.to_unicode.items() if len(text) != 1 or text in _LIGATURES]
            if not odd:
                continue
            face = TTFont(io.BytesIO(font.file_content), fontNumber=font.index, lazy=True)
            letters = {face.getGlyphID(name): chr(code) for code, name in (face.getBestCmap() or {}).items()}
            for glyph in odd:
                letter = letters.get(glyph) or font.to_unicode[glyph] or chr(0x200B)
                # "fi" drawn as one sign is still two letters to whoever searches or copies the text.
                font.to_unicode[glyph] = unicodedata.normalize("NFKC", letter) if letter in _LIGATURES else letter
        return build_fonts(pdf, fonts, *args)

    _draw.draw_first_line = with_text
    _pdf.build_fonts_dictionary = with_letters
    _draw._echoes = True


class _OnlyInline(weasyprint.urls.URLFetcher):
    """Pictures that are part of the HTML itself. Everything else, network and files alike, stops the job."""

    def fetch(self, url: str, headers: dict | None = None):
        if not url.startswith("data:image/png;base64,"):
            raise weasyprint.urls.FatalURLFetchingError("outside resources are not allowed")
        return super().fetch(url, headers)


def write_pdf(html: str, target: str) -> None:
    _install()
    fetcher = _OnlyInline(allowed_protocols=["data"], allow_redirects=False)
    weasyprint.HTML(string=html, url_fetcher=fetcher, base_url=None).write_pdf(
        target, pdf_variant=VARIANT, presentational_hints=False, optimize_images=False
    )
