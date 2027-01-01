"""What a file really is, and refusal of files that are built to do harm. Runs inside the sandbox."""

from __future__ import annotations

import posixpath
import re
import zipfile
from pathlib import Path

from lxml import etree

from ..errors import JobError
from ..notices import Notices

MB = 1024 * 1024
MAX_PARTS = 6000
MAX_PART = 96 * MB
MAX_TOTAL = 400 * MB
MAX_RATIO = 200

UNSUPPORTED = JobError(
    "unsupported_file",
    "This type of file is not supported. Use Word, Excel or PowerPoint (docx, xlsx, pptx), PDF, images, text, "
    "Markdown, HTML, SRT or VTT.",
)
MACROS = JobError("macros_refused", "This file contains macros or active controls. Save it without them and try again.")
BOMB = JobError("archive_refused", "This file unpacks to an unreasonable size and was refused.")
ENTITIES = JobError("xml_refused", "This file contains XML definitions that are not allowed in Office files.")
DAMAGED = JobError("file_damaged", "This file is damaged and could not be opened.")

_MAIN = {
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml": "docx",
    "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml": "pptx",
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml": "xlsx",
    "application/vnd.openxmlformats-officedocument.presentationml.slideshow.main+xml": "pptx",
}
_ACTIVE = re.compile(r"(^|/)(vbaProject\w*\.bin|vbaData\.xml|activeX/|macrosheets/|dialogsheets/|customUI/)", re.I)
_DTD = tuple(word.encode(enc) for word in ("<!DOCTYPE", "<!ENTITY", "<!doctype") for enc in ("utf-8", "utf-16-le", "utf-16-be"))
_LIKE_ASCII = re.compile(
    r"utf-?8|utf-16(le|be)?|(us-)?ascii|(iso-?8859|latin)-?\d+|(windows|cp)-?125\d|gb2312|gbk|gb18030|big5|shift-jis|euc-(jp|kr|cn)"
)
_IMAGES = (b"\x89PNG", b"\xff\xd8\xff", b"GIF8", b"BM", b"II*\x00", b"MM\x00*")
_BOM = chr(0xFEFF)
_DRAWING = re.compile(r"/(?:charts/chart(?:Ex)?\d*|diagrams/data\d*)\.xml$", re.I)


def _plain_xml(data: bytes) -> bool:
    """Office files are UTF-8 or UTF-16. In an encoding that writes ASCII in another way a definition could pass unseen."""
    if data.startswith((b"\xff\xfe\x00\x00", b"\x00\x00", b"<\x00\x00\x00", b"\x4c\x6f\xa7\x94")):
        return False
    head = data[:200].replace(b"\x00", b"")
    named = re.search(rb"<\?xml[^>]*?encoding\s*=\s*[\"']([^\"']*)", head)
    return named is None or _LIKE_ASCII.fullmatch(named[1].decode("latin-1").lower().replace("_", "-")) is not None


def parse_xml(data: bytes) -> etree._Element:
    if any(word in data for word in _DTD) or not _plain_xml(data):
        raise ENTITIES
    parser = etree.XMLParser(
        resolve_entities=False, no_network=True, load_dtd=False, dtd_validation=False, huge_tree=False, recover=False
    )
    try:
        root = etree.fromstring(data, parser)
    except etree.XMLSyntaxError:
        raise DAMAGED from None
    if root.getroottree().docinfo.internalDTD is not None:
        raise ENTITIES
    return root


_PACKAGE = "http://schemas.openxmlformats.org/package/2006"
_CORE, _CORE_LINK = "docProps/core.xml", f"{_PACKAGE}/relationships/metadata/core-properties"
_CORE_TYPE = "application/vnd.openxmlformats-package.core-properties+xml"


class Package:
    """An Office file read into memory, with every limit checked before anything is parsed."""

    def __init__(self, path: str | Path):
        self.path = Path(path)
        self.notices = Notices()
        self.pictures: list = []  # filled by the readers, see pictures.py
        self.read_drawings: set[str] = set()  # charts and diagrams whose text was found, see drawings.py
        self.formats: dict[str, tuple[str, str]] = {}  # cells whose number format is not a harmless one, see xlsx.py
        self.slides = 0
        self.unread = 0  # other things inside the file that no reader opens
        self.parts: dict[str, bytes] = {}
        self.changed: dict[str, bytes] = {}
        try:
            with zipfile.ZipFile(self.path) as archive:
                self._load(archive)
        except (zipfile.BadZipFile, NotImplementedError, EOFError, OSError):
            raise DAMAGED from None
        except RuntimeError:  # zipfile's word for "needs a password"
            raise JobError("password_protected", "This file is protected by a password. Remove it and try again.") from None
        self.kind = self._kind()

    def _load(self, archive: zipfile.ZipFile) -> None:
        infos = archive.infolist()
        if len(infos) > MAX_PARTS:
            raise BOMB
        names = {i.filename.lower() for i in infos}
        if len(names) != len(infos):
            raise DAMAGED
        if any(_ACTIVE.search(n) for n in names):
            raise MACROS
        total = 0
        for info in infos:
            if info.orig_filename != info.filename:
                raise DAMAGED  # a name that ends in the middle, so the part would be missed
            if info.is_dir():
                continue
            if info.file_size > MAX_PART or (info.file_size > MB and info.file_size > MAX_RATIO * max(1, info.compress_size)):
                raise BOMB
            # The size in the directory can lie, so the real size is counted while reading.
            with archive.open(info) as fh:
                data = fh.read(MAX_PART + 1)
            total += len(data)
            if len(data) > MAX_PART or total > MAX_TOTAL:
                raise BOMB
            name = info.filename
            if name.lower().endswith((".xml", ".rels", ".vml")) and (any(word in data for word in _DTD) or not _plain_xml(data)):
                raise ENTITIES
            self.parts[name] = data

    def _kind(self) -> str:
        types = self.parts.get("[Content_Types].xml")
        if types is None:
            raise UNSUPPORTED
        kind = None
        for node in parse_xml(types):
            value = (node.get("ContentType") or "").lower()
            if "macroenabled" in value or "vbaproject" in value or "ms-office.activex" in value:
                raise MACROS
            kind = kind or _MAIN.get(value)
        if kind is None:
            raise UNSUPPORTED
        return kind

    def drawings(self) -> list[str]:
        """Parts with the text of charts and diagrams."""
        return [n for n in self.parts if _DRAWING.search(n)]

    def drawings_left(self) -> int:
        return self.unread + len(set(self.drawings()) - self.read_drawings)

    def xml(self, name: str) -> etree._Element:
        try:
            return parse_xml(self.changed.get(name) or self.parts[name])
        except KeyError:
            raise DAMAGED from None

    def put(self, name: str, root: etree._Element) -> None:
        self.changed[name] = etree.tostring(root, xml_declaration=True, encoding="UTF-8", standalone=True)

    def rels(self, part: str) -> dict[str, tuple[str, str]]:
        """Relationship id to (short type, target part). Outside targets are left out."""
        folder, name = posixpath.split(part)
        path = posixpath.join(folder, "_rels", name + ".rels")
        if path not in self.parts:
            return {}
        out = {}
        for rel in self.xml(path):
            if rel.get("TargetMode") == "External":
                continue
            target = rel.get("Target") or ""
            full = target.lstrip("/") if target.startswith("/") else posixpath.normpath(posixpath.join(folder, target))
            out[rel.get("Id")] = ((rel.get("Type") or "").rsplit("/", 1)[-1], full)
        return out

    def drop_outside_templates(self) -> None:
        """A template on another server is fetched when Word opens the file. Our copy must not carry that on."""
        for name in [n for n in self.parts if n.endswith("settings.xml.rels")]:
            root = self.xml(name)
            gone = {
                rel.get("Id")
                for rel in list(root)
                if (rel.get("Type") or "").endswith("/attachedTemplate") and rel.get("TargetMode") == "External"
            }
            if not gone:
                continue
            for rel in list(root):
                if rel.get("Id") in gone:
                    root.remove(rel)
            self.put(name, root)
            part = name.replace("_rels/", "").removesuffix(".rels")
            settings = self.xml(part)
            for node in list(settings):
                if isinstance(node.tag, str) and node.tag.endswith("}attachedTemplate"):
                    settings.remove(node)
            self.put(part, settings)
            self.notices.add("external_template_removed")

    def remark(self, text: str) -> None:
        """Put a remark into the properties of the file, before one that is there. The document itself stays as its author laid
        it out, so this is the only place for it."""
        name = next((t for kind, t in self.rels("").values() if kind == "core-properties" and t in self.parts), None)
        root = self.xml(name) if name else self._new_properties()
        name = name or _CORE
        node = next((n for n in root if isinstance(n.tag, str) and n.tag.endswith("}description")), None)
        if node is None:
            node = etree.SubElement(root, "{http://purl.org/dc/elements/1.1/}description")
        node.text = f"{text}\n{node.text}" if (node.text or "").strip() else text
        self.put(name, root)

    def _new_properties(self) -> etree._Element:
        """The same for a file that a program made without any."""
        links = self.xml("_rels/.rels")
        for node in [n for n in links if (n.get("Type") or "").endswith("/core-properties")]:
            links.remove(node)  # it points to nothing
        etree.SubElement(links, f"{{{_PACKAGE}/relationships}}Relationship", Id="rIdEchoes", Type=_CORE_LINK, Target=_CORE)
        types = self.xml("[Content_Types].xml")
        for node in [n for n in types if (n.get("PartName") or "").lower() == f"/{_CORE.lower()}"]:
            types.remove(node)
        etree.SubElement(types, f"{{{_PACKAGE}/content-types}}Override", PartName=f"/{_CORE}", ContentType=_CORE_TYPE)
        self.put("_rels/.rels", links)
        self.put("[Content_Types].xml", types)
        return etree.Element(f"{{{_PACKAGE}/metadata/core-properties}}coreProperties")

    def save(self, target: str | Path) -> None:
        """Write a copy. Parts that were not touched keep their exact content, in the same order."""
        self.drop_outside_templates()
        with zipfile.ZipFile(self.path) as source, zipfile.ZipFile(target, "w", zipfile.ZIP_DEFLATED) as out:
            for info in source.infolist():
                if info.is_dir():
                    continue
                fresh = zipfile.ZipInfo(info.filename, date_time=(1980, 1, 1, 0, 0, 0))
                fresh.compress_type = zipfile.ZIP_DEFLATED
                out.writestr(fresh, self.changed.get(info.filename, self.parts[info.filename]))
            for name in self.changed.keys() - self.parts.keys():
                out.writestr(zipfile.ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0)), self.changed[name], zipfile.ZIP_DEFLATED)


def sniff(path: str, filename: str = "", mime: str = "") -> str:
    """The kind of a file, decided by its content. The name only settles which kind of plain text it is."""
    size = Path(path).stat().st_size
    if size == 0:
        raise JobError("file_empty", "This file is empty.")
    with open(path, "rb") as fh:
        head = fh.read(4096)
    if b"%PDF-" in head[:1024]:
        return "pdf"
    if head.startswith(b"PK\x03\x04"):
        return Package(path).kind
    if head.startswith(b"\xd0\xcf\x11\xe0"):
        raise JobError(
            "legacy_office",
            "This is an old Office file or one protected by a password. Save it as docx, xlsx or pptx without a "
            "password and try again.",
        )
    if head.startswith(_IMAGES) or (head[:4] == b"RIFF" and head[8:12] == b"WEBP"):
        return "image"
    utf16 = head.startswith((b"\xff\xfe", b"\xfe\xff"))
    if (b"\x00" in head and not utf16) or head.startswith(b"{\\rtf"):
        raise UNSUPPORTED
    if size > 32 * MB:
        raise JobError("file_too_large", "Text files larger than 32 MB are not supported.")
    ending = filename.lower().rsplit(".", 1)[-1] if "." in filename else ""
    start = head.decode("utf-16" if utf16 else "utf-8", "replace").lstrip(_BOM + " \r\n\t")
    if start.startswith("WEBVTT"):
        return "vtt"
    if ending == "srt" or re.match(r"\d+\s*\r?\n\d\d?:\d\d:\d\d[,.]\d{3} --> ", start):
        return "srt"
    lowered = start.lower()
    if ending in ("html", "htm", "xhtml") or "html" in mime or lowered.startswith(("<!doctype html", "<html")):
        return "html"
    if ending in ("csv", "tsv") or "csv" in mime:
        return "csv"
    return "md" if ending in ("md", "markdown") or "markdown" in mime else "txt"


def _sniff_op(path: str, filename: str = "", mime: str = "") -> dict:
    return {"kind": sniff(path, filename, mime)}


OPS = {"sniff": _sniff_op}
