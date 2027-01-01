"""Whether a PDF still is as it was written. Readers repair a damaged file in silence, and what they cannot find is gone."""

from __future__ import annotations

import itertools
import re
import zlib

_MOST = 2_000_000_000  # bytes that are unpacked at most; behind that nothing more is checked
_PIECE = 1 << 20
_OBJECT = re.compile(rb"(?:^|[\r\n])[ \t]*(\d{1,10})[ \t]+\d{1,5}[ \t]+obj\b")
_HERE = re.compile(rb"\s*(\d{1,10})\s+\d{1,5}\s+obj\b")
_FLATE = {"FlateDecode", "Fl"}
_FILTERS = _FLATE | {
    "ASCIIHexDecode", "AHx", "ASCII85Decode", "A85", "LZWDecode", "LZW", "RunLengthDecode", "RL", "CCITTFaxDecode", "CCF",
    "JBIG2Decode", "DCTDecode", "DCT", "JPXDecode", "Crypt",
}  # fmt: skip
_PARMS = {
    "Predictor", "Colors", "BitsPerComponent", "Columns", "EarlyChange", "K", "EndOfLine", "EncodedByteAlign", "Rows",
    "EndOfBlock", "BlackIs1", "DamagedRowsBeforeError", "JBIG2Globals", "ColorTransform", "Name", "Type",
}  # fmt: skip
_FIELDS = {"Btn", "Tx", "Ch", "Sig"}
# Where something fastened to a page, or a field, has texts. One under another name was written by nobody.
_TEXTS = {
    "T", "TU", "TM", "V", "DV", "DA", "DS", "RV", "RC", "Contents", "NM", "M", "CreationDate", "Subj", "Lang", "State",
    "StateModel", "Dest",
}  # fmt: skip


def _unpacks(data: bytes, left: int) -> tuple[bool, int]:
    """Whether packed data is complete and has the right check sum, and how much may still be unpacked."""
    unpacker = zlib.decompressobj()
    try:
        while not unpacker.eof and left > 0:
            got = unpacker.decompress(data, _PIECE)
            if not got and not data:
                return False, left
            left, data = left - len(got), unpacker.unconsumed_tail
    except zlib.error:
        return False, left
    return True, left


def _name(value: object) -> str:
    return str(getattr(value, "name", ""))


def _odd_note(one: object, resolve) -> bool:
    """Whether something fastened to a page does not say what it is, or a field of a form not which kind."""
    if not isinstance(one, dict) or any(isinstance(v, bytes) and v and k not in _TEXTS for k, v in one.items()):
        return True
    kind = _name(resolve(one.get("Subtype")))
    if kind != "Widget":
        return not kind
    for _ in range(32):
        if "FT" in one:
            return _name(resolve(one["FT"])) not in _FIELDS
        one = resolve(one.get("Parent"))
        if not isinstance(one, dict):
            break
    return True


def _odd(one: dict, resolve) -> bool:
    """Whether a part of the tree of pages is not as it has to be."""
    kind = _name(one.get("Type"))
    if kind == "Page":
        notes = resolve(one.get("Annots")) or []
        if not isinstance(notes, list) or any(_odd_note(resolve(n), resolve) for n in notes):
            return True
        others = [resolve(v[0]) for k, v in one.items() if k != "Annots" and isinstance(v, list) and v]
        return any(isinstance(first, dict) and "Subtype" in first and "Rect" in first for first in others)
    if kind == "Pages":
        kids = resolve(one.get("Kids"))
        return not isinstance(kids, list) or any(_name((resolve(k) or {}).get("Type")) not in ("Page", "Pages") for k in kids)
    return "Annots" in one or ("Kids" in one and "Count" in one)


def damaged(path: str) -> bool:
    """Whether an object is not where the file says, a packed part does not unpack, or the pages do not hang together."""
    from pdfminer.pdfdocument import PDFDocument, PDFXRefFallback
    from pdfminer.pdfparser import PDFParser
    from pdfminer.psexceptions import PSException

    with open(path, "rb") as fh:
        data = fh.read()
        try:
            document, unread = PDFDocument(PDFParser(fh)), PDFDocument(PDFParser(fh), caching=False)
            if any(isinstance(xref, PDFXRefFallback) for xref in document.xrefs):
                return True
            return _broken(document, unread, data)
        except (PSException, AttributeError, KeyError, TypeError, ValueError):
            return True


def _broken(document, unread, data: bytes) -> bool:
    from pdfminer.pdftypes import PDFObjRef, PDFStream, resolve1

    places: dict[int, int | None] = {}  # None: inside a packed part
    for xref in reversed(document.xrefs):
        for number in xref.get_objids():
            holder, at, _ = xref.get_pos(number)
            places[number] = at if holder is None else None
    # Only an object that something points to is missed.
    wanted = {one.objid for xref in document.xrefs for one in xref.get_trailer().values() if isinstance(one, PDFObjRef)}
    missing = {int(m[1]) for m in _OBJECT.finditer(data)} - set(places)
    starts = [*sorted({at for at in places.values() if at}), len(data)]
    if any(data.find(b"endobj", at, end) < 0 for at, end in itertools.pairwise(starts)):
        return True
    left = _MOST
    for number, at in sorted(places.items()):
        try:
            if at is not None and not ((here := _HERE.match(data, at)) and int(here[1]) == number):
                raise ValueError
            found = (document if at is None else unread).getobj(number)
        except Exception:
            missing.add(number)
            continue
        begins = data[at : at + 60].partition(b"obj")[2].lstrip()[:2] if at is not None else b""
        if begins == b"<<" and not isinstance(found, (dict, PDFStream)):
            return True  # its data were read for something else
        if isinstance(found, PDFStream) and found.rawdata:
            filters = [_name(f) for f, _ in found.get_filters()]
            packed = found.rawdata
            if _name(found.get("Type")) == "XObject" and _name(found.get("Subtype")) not in ("Image", "Form", "PS"):
                return True  # nobody draws it
            if any(isinstance(parms, dict) and set(parms) - _PARMS for _, parms in found.get_filters()):
                return True
            if any(f not in _FILTERS for f in filters) or "Length" not in found.attrs:
                return True
            picture = _name(found.get("Subtype")) == "Image" and set(filters) <= _FLATE and not found.get_any(("ImageMask", "IM"))
            if picture and not all(found.get(key) for key in ("Width", "Height", "ColorSpace", "BitsPerComponent")):
                return True  # it would stay white
            if filters and filters[0] in _FLATE:
                if found.decipher and _name(found.get("Type")) != "XRef":
                    packed = found.decipher(found.objid, found.genno, packed, found.attrs)
                whole, left = _unpacks(packed, left)
                if not whole:
                    return True
            elif not filters and packed[:1] == b"x" and _unpacks(packed, left)[0]:
                return True  # it is packed, but no longer says so
        waiting: list[object] = [found.attrs if isinstance(found, PDFStream) else found]
        while waiting:
            one = waiting.pop()
            if isinstance(one, PDFObjRef):
                wanted.add(one.objid)
            elif isinstance(one, dict):
                waiting += one.values()
                if "Length" in one and _name(one.get("Filter")) in _FILTERS and not isinstance(found, PDFStream):
                    return True  # its data are cut off
                if _odd(one, resolve1):
                    return True
            elif isinstance(one, list):
                waiting += one
    return bool(wanted & missing)
