"""Pictures inside Office files. They can hold text, for example a pasted scan, so a model reads them or a warning names them."""

from __future__ import annotations

import hashlib
import io
import re
import struct
from collections.abc import Iterator
from dataclasses import dataclass
from pathlib import Path

from lxml import etree

from .guard import Package
from .ooxml import local, natural
from .pdf import MAX_PIXELS, plain, store

MOST = 100  # further ones are reported as not read
LEAST_SIDE = 6  # pixels; neither a word nor a tick fits in fewer
_FORMATS = ("PNG", "JPEG", "GIF", "BMP", "TIFF", "WEBP")


@dataclass
class Picture:
    part: str | None  # None: the file only points to it
    place: str  # start of the locator of what is read from it
    at: int  # how many paragraphs come before it
    group: int | None = None  # number of its slide or sheet
    framed: bool = False  # in the header or footer that every page repeats
    other_places: list[str] | None = None


def used(package: Package, part: str, root: etree._Element) -> Iterator[tuple[etree._Element, str | None]]:
    """Each picture shown by a part, in order, with the name of its file. The copy for old programs is left out."""
    links = package.rels(part)
    for node in root.iter(etree.Element):
        if local(node) not in ("blip", "imagedata") or any(local(a) == "Fallback" for a in node.iterancestors()):
            continue
        ids = [
            v for k, v in node.attrib.items() if etree.QName(k).localname in ("embed", "id", "pict", "relid", "link") and "}" in k
        ]
        if ids:
            yield node, next((links[i][1] for i in ids if i in links), None)


_MEDIA = re.compile(r"/(?:media|embeddings)/[^/]+\.(?:png|jpe?g|gif|bmp|tiff?|webp|emf|wmf|svg|wdp|jxr|ico)$", re.I)
_BULLETS = re.compile(r"/(?:numbering|theme\d*)\.xml$")


def unclaimed(package: Package, at: int) -> None:
    """Pictures of the file that no reader has come across, such as handwriting that is kept as ink. The second form of a picture
    that was found, for other programs, is known by standing beside it; pictures that are bullets of a list are left out."""
    known = {p.part for p in package.pictures}
    beside: set[str] = set()
    for name in package.parts:
        if not name.endswith(".xml") or _MEDIA.search(name):
            continue
        links = {i: target for i, (_, target) in package.rels(name).items() if _MEDIA.search(target)}
        if not links:
            continue
        if _BULLETS.search(name):
            beside.update(links.values())
            continue
        for node in package.xml(name).iter(etree.Element):
            used_here = {links[v] for v in node.attrib.values() if v in links}
            if not used_here:
                continue
            above = next((a for a in node.iterancestors() if local(a) in ("blip", "AlternateContent", "object", "pict")), None)
            inside = above.iter(etree.Element) if above is not None else ()
            if any(links.get(v) in known for n in inside for v in n.attrib.values()):
                beside |= used_here
    for name in sorted(package.parts, key=natural):
        if _MEDIA.search(name) and name not in known and name not in beside:
            framed = any(re.search(r"/slide(?:Layout|Master)s/", n) and _points_to(package, n, name) for n in package.parts)
            package.pictures.append(Picture(name, f"picture{len(package.pictures) + 1}", at, framed=framed))


def _points_to(package: Package, part: str, target: str) -> bool:
    return part.endswith(".xml") and any(t == target for _, t in package.rels(part).values())


def _vector_size(data: bytes) -> tuple[int, int] | None:
    """Size in pixels of the two old Windows drawing formats, which cannot be drawn here."""
    if data[:4] == b"\x01\x00\x00\x00" and data[40:44] == b" EMF":
        left, top, right, bottom = struct.unpack("<4i", data[8:24])
        return right - left, bottom - top
    if data[:4] == b"\xd7\xcd\xc6\x9a" and len(data) > 16:
        left, top, right, bottom, inch = struct.unpack("<4hH", data[6:16])
        return (right - left) * 96 // max(inch, 1), (bottom - top) * 96 // max(inch, 1)
    return None


def _small(width: int, height: int) -> bool:
    return min(width, height) < LEAST_SIDE


def _damaged(data: bytes) -> bool:
    """Whether a checksum of a PNG picture does not fit, so that some of what it showed may be gone."""
    from PIL import Image

    try:
        with Image.open(io.BytesIO(data), formats=("PNG",)) as image:
            image.verify()
    except (OSError, ValueError, SyntaxError):
        return True
    return False


def _look(data: bytes, target: Path | None, inventory: bool = False) -> dict | None:
    """None when there can be no text in it; {} when there can but it cannot be opened."""
    from PIL import Image, ImageOps, UnidentifiedImageError

    Image.MAX_IMAGE_PIXELS = MAX_PIXELS
    try:
        with Image.open(io.BytesIO(data), formats=_FORMATS) as image:
            if _small(*image.size):
                return None
            if image.width * image.height > MAX_PIXELS:
                return {}
            more = getattr(image, "n_frames", 1) - 1  # further pages, or a moving picture
            more += image.format == "PNG" and _damaged(data)  # what can be seen of it is read, and it is named
            if inventory:
                if target is None:
                    return {"reason": "over_limit", "more": more}

                image = ImageOps.exif_transpose(image)
            shown = plain(image)
            if shown is None and inventory and target:
                return store(plain(image, keep_blank=True), target) | {"blank": True}
            if shown is None:
                return {"more": more} if more else None
            return (store(shown, target) if target else {"nonblank": True}) | ({"more": more} if more else {})
    except (UnidentifiedImageError, OSError, ValueError, SyntaxError, Image.DecompressionBombError):
        size = _vector_size(data)
        return None if size and _small(*size) else {}


@dataclass
class Shown:
    """The pictures of a file that is not a package of parts."""

    pictures: list[Picture]
    parts: dict[str, bytes]
    slides: int = 0
    tiny: int = 0


def gather(
    package: Package | Shown, folder: str | None = None, inventory: bool = False, index: int | None = None
) -> list[dict]:
    """Every picture that may hold text, each once however often it is shown. With a folder, a clean copy is put there.
    `everywhere` marks logos: pictures that are only in headers and footers, or on every slide."""
    out: list[dict] = []
    seen: dict[bytes, tuple[dict | None, list[Picture]]] = {}
    tiny = 0
    for picture in package.pictures:
        data = package.parts.get(picture.part) if picture.part else None
        found: dict | None = {}
        if data is not None:
            digest = hashlib.sha256(data).digest()
            if digest in seen:
                seen[digest][1].append(picture)
                continue
            i = len(out) - tiny
            draw = i == index if index is not None else i < MOST
            found = _look(data, Path(folder) / f"picture{i + 1}" if folder and draw else None, inventory)
            if inventory and found is not None:
                found["original_sha256"] = digest.hex()
            if inventory and found is None:
                tiny += 1
                out.append({"tiny": True})
            seen[digest] = (found, [picture])
        if found is not None:
            if inventory:
                found.update(places=[picture.place, *(picture.other_places or [])], linked=picture.part is None)
            found |= {"place": picture.place, "at": picture.at, "group": picture.group, "everywhere": picture.framed}
            further = found.pop("more", 0)
            out.append(found)
            if further:  # pages behind the first one, which nobody reads
                out.append({"place": picture.place, "at": picture.at, "group": picture.group, "everywhere": picture.framed})
    slides = package.slides
    for found, shown in seen.values():
        if found is not None:
            if inventory:
                found["places"] = [p.place for p in shown]
            groups = {p.group for p in shown}
            found["everywhere"] = all(p.framed for p in shown) or 1 < slides == len(groups)
    return out
