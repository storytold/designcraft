"""Bounded plain-text manuscript import. Never execute macros, scripts or external links.

HWP 5 records follow Hancom's published format, revision 1.3:
https://cdn.hancom.com/link/docs/한글문서파일형식_5.0_revision1.3.pdf
"""

import argparse
import json
import re
import struct
import zlib
from dataclasses import replace
from pathlib import Path
from zipfile import BadZipFile, ZipFile

import olefile
from defusedxml import ElementTree
from defusedxml.common import DefusedXmlException

from .config import MIB, Settings
from .uploads import (
    InvalidPackage,
    archive_entries,
    check_directory,
    extract_entries,
    ignored_member,
)

MANUSCRIPTS = {".txt", ".docx", ".hwp", ".hwpx"}
PHOTOS = {".jpg", ".jpeg", ".png"}
MAX_DOCUMENT = 16 * MIB
MAX_XML = 8 * MIB
MAX_TEXT = 200_000


def xml_text(raw):
    root = ElementTree.fromstring(raw, forbid_dtd=True)
    # Validate depth and node count before traversing; no recursive tree walks.
    stack = [(root, 0)]
    count = 0
    while stack:
        node, depth = stack.pop()
        count += 1
        if depth > 128 or count > 200_000:
            raise InvalidPackage("Document XML exceeds depth or element limits")
        stack.extend((child, depth + 1) for child in node)
    output = []
    length = 0
    stack = [(root, False, False)]
    while stack:
        node, closing, parent_text = stack.pop()
        name = node.tag.rsplit("}", 1)[-1]
        if closing:
            value = "\n" if name == "p" else ""
        else:
            if name == "del":
                continue
            in_text = parent_text or name == "t"
            value = node.text or "" if in_text else ""
            if name in {"tab"}:
                value = "\t"
            elif name in {"br", "cr", "lineBreak"}:
                value = "\n"
            stack.append((node, True, parent_text))
            for child in reversed(node):
                stack.append((child, False, in_text))
        if closing and parent_text:
            value += node.tail or ""
        length += len(value)
        if length > MAX_TEXT:
            raise InvalidPackage("Manuscript exceeds 200,000 characters")
        output.append(value)
    return "".join(output).rstrip("\n")


def zipped_text(path, kind):
    limits = Settings(
        renderer=Path("unused"),
        data_dir=path.parent,
        max_unpacked_file_bytes=MAX_DOCUMENT,
        max_unpacked_bytes=32 * MIB,
    )
    check_directory(path, limits.max_archive_entries)
    with ZipFile(path) as archive:
        entries = archive_entries(archive, limits)
        names = {"/".join(parts): info for info, parts in entries}
        if kind == ".docx":
            sections = ["word/document.xml"]
        else:
            sections = sorted(
                (name for name in names if re.fullmatch(r"Contents/section\d+\.xml", name)),
                key=lambda name: int(re.search(r"\d+", name).group()),
            )
        if not sections or len(sections) > 128 or any(s not in names for s in sections):
            raise InvalidPackage("No supported document body was found")
        texts = []
        for name in sections:
            if names[name].file_size > MAX_XML:
                raise InvalidPackage("Document XML exceeds 8 MiB")
            texts.append(xml_text(archive.read(names[name])))
            if sum(map(len, texts)) > MAX_TEXT:
                raise InvalidPackage("Manuscript exceeds 200,000 characters")
        return "\n".join(texts)


def hwp_paragraph(raw):
    if len(raw) % 2:
        raise InvalidPackage("Invalid HWP paragraph length")
    # Inline/extended controls occupy eight UTF-16 code units, including the markers.
    extended = set(range(1, 10)) | {11, 12, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23}
    output = bytearray()
    offset = 0
    while offset < len(raw):
        code = struct.unpack_from("<H", raw, offset)[0]
        if code in extended:
            if offset + 16 > len(raw):
                raise InvalidPackage("Truncated HWP inline control")
            if code == 9:
                output.extend(b"\t\x00")
            offset += 16
            continue
        if code >= 32:
            output.extend(raw[offset : offset + 2])
        elif code in {10, 13}:
            output.extend(b"\n\x00")
        elif code == 24:
            output.extend(b"-\x00")
        elif code in {30, 31}:
            output.extend(b" \x00")
        offset += 2
    return output.decode("utf-16-le")


def hwp_text(path):
    with olefile.OleFileIO(path, raise_defects=olefile.DEFECT_INCORRECT) as document:
        if not document.exists("FileHeader") or document.get_size("FileHeader") != 256:
            raise InvalidPackage("Only HWP 5.x manuscripts are supported")
        header = document.openstream("FileHeader").read()
        if not header.startswith(b"HWP Document File\0") or header[35] != 5:
            raise InvalidPackage("Only HWP 5.x manuscripts are supported")
        flags = struct.unpack_from("<I", header, 36)[0]
        if flags & (2 | 4 | 16 | 256 | 1024):
            raise InvalidPackage(
                "Password-protected, distribution and DRM HWP files are unsupported"
            )
        sections = sorted(
            (
                p
                for p in document.listdir()
                if len(p) == 2 and p[0] == "BodyText" and re.fullmatch(r"Section\d+", p[1])
            ),
            key=lambda parts: int(parts[1][7:]),
        )
        if not sections or len(sections) > 128:
            raise InvalidPackage("HWP has no supported body or too many sections")
        output = []
        total = length = records = 0
        for section in sections:
            if document.get_size(section) > MAX_DOCUMENT:
                raise InvalidPackage("HWP section exceeds its size limit")
            raw = document.openstream(section).read()
            if flags & 1:
                inflater = zlib.decompressobj(-15)
                raw = inflater.decompress(raw, MAX_XML + 1)
                if len(raw) > MAX_XML or not inflater.eof or inflater.unused_data:
                    raise InvalidPackage("Invalid or oversized compressed HWP section")
            total += len(raw)
            if len(raw) > MAX_XML or total > 32 * MIB:
                raise InvalidPackage("HWP expanded text exceeds its size limit")
            offset = 0
            while offset < len(raw):
                records += 1
                if records > 100_000 or offset + 4 > len(raw):
                    raise InvalidPackage("Invalid HWP record count or header")
                record = struct.unpack_from("<I", raw, offset)[0]
                offset += 4
                size = record >> 20
                if size == 0xFFF:
                    if offset + 4 > len(raw):
                        raise InvalidPackage("Truncated HWP extended record")
                    size = struct.unpack_from("<I", raw, offset)[0]
                    offset += 4
                if offset + size > len(raw):
                    raise InvalidPackage("Truncated HWP record")
                if record & 0x3FF == 67:  # HWPTAG_PARA_TEXT
                    text = hwp_paragraph(raw[offset : offset + size])
                    length += len(text)
                    if length > MAX_TEXT:
                        raise InvalidPackage("Manuscript exceeds 200,000 characters")
                    output.append(text)
                offset += size
        return "".join(output).rstrip("\n")


def manuscript_text(path):
    if path.stat().st_size > MAX_DOCUMENT:
        raise InvalidPackage("Manuscript file exceeds 16 MiB")
    kind = path.suffix.lower()
    try:
        if kind == ".txt":
            raw = path.read_bytes()
            encoding = "utf-16" if raw.startswith((b"\xff\xfe", b"\xfe\xff")) else "utf-8-sig"
            try:
                text = raw.decode(encoding)
            except UnicodeDecodeError:
                text = raw.decode("cp949")
            if "\0" in text:
                raise InvalidPackage("TXT contains binary data")
        elif kind in {".docx", ".hwpx"}:
            text = zipped_text(path, kind)
        else:
            text = hwp_text(path)
    except (
        OSError,
        ValueError,
        BadZipFile,
        zlib.error,
        ElementTree.ParseError,
        DefusedXmlException,
    ) as error:
        raise InvalidPackage(f"원고를 읽지 못했습니다: {error}") from error
    text = text.replace("\r\n", "\n").replace("\r", "\n")
    if not text.strip() or len(text) > MAX_TEXT:
        raise InvalidPackage("원고 본문은 비어 있지 않은 200,000자 이하여야 합니다")
    return text


def package_plan(path, destination, settings):
    check_directory(path, settings.max_archive_entries)
    warnings = []
    with ZipFile(path) as archive:
        entries = [(i, p) for i, p in archive_entries(archive, settings) if not ignored_member(p)]
        selected = [
            (i, p) for i, p in entries if Path(p[-1]).suffix.lower() in MANUSCRIPTS | PHOTOS
        ]
        for _, parts in entries:
            if Path(parts[-1]).suffix.lower() not in MANUSCRIPTS | PHOTOS:
                warnings.append(f"가져오지 않은 파일: {'/'.join(parts)}")
        manuscripts = [p for _, p in selected if Path(p[-1]).suffix.lower() in MANUSCRIPTS]
        if not 1 <= len(manuscripts) <= 64:
            raise InvalidPackage("ZIP에 TXT, DOCX, HWP, HWPX 원고를 1~64개 포함해주세요")
        if any(i.file_size > MAX_DOCUMENT for i, p in selected if p in manuscripts):
            raise InvalidPackage("Manuscript file exceeds 16 MiB")
        extract_entries(archive, selected, destination, settings)
    articles = []
    for parts in manuscripts:
        source = destination.joinpath(*parts)
        try:
            body = manuscript_text(source)
        except Exception as error:
            raise InvalidPackage(f"{'/'.join(parts)}: {error}") from error
        articles.append({"path": "/".join(parts), "title": source.stem, "body": body, "photos": []})
        if sum(len(a["body"]) for a in articles) > 2_000_000:
            raise InvalidPackage("ZIP manuscript text exceeds 2,000,000 characters")
    photos = []
    for _, parts in selected:
        if Path(parts[-1]).suffix.lower() not in PHOTOS:
            continue
        photo = destination.joinpath(*parts)
        with photo.open("rb") as stream:
            header = stream.read(8)
        if not (
            header.startswith(b"\x89PNG\r\n\x1a\n")
            if photo.suffix.lower() == ".png"
            else header.startswith(b"\xff\xd8\xff")
        ):
            raise InvalidPackage(f"사진 파일 내용이 확장자와 다릅니다: {'/'.join(parts)}")
        entry = "/".join(parts)
        photos.append(entry)
        candidates = []
        for depth in range(len(parts) - 1, -1, -1):
            candidates = [
                a
                for a in articles
                if Path(a["path"]).parent.as_posix() == ("/".join(parts[:depth]) or ".")
            ]
            if candidates:
                break
        if len(candidates) > 1:
            stem = photo.stem.casefold()
            candidates = [
                a
                for a in candidates
                if stem == Path(a["path"]).stem.casefold()
                or re.fullmatch(re.escape(Path(a["path"]).stem.casefold()) + r"[ _-]\d+", stem)
            ]
        if len(candidates) == 1 and len(candidates[0]["photos"]) < 32:
            candidates[0]["photos"].append(entry)
        else:
            warnings.append(f"기사 연결을 확인할 사진: {entry}")
    warnings.insert(
        0, "제목은 원고 파일명으로 등록합니다. 본문·사진 연결·캡션은 원고 보관함에서 확인해주세요."
    )
    if any(Path(p[-1]).suffix.lower() != ".txt" for p in manuscripts):
        warnings.insert(
            1,
            "문서 본문을 일반 텍스트로 가져왔습니다. "
            "서식·표 구조·수식·내장 그림은 재현하지 않습니다.",
        )
    return {"articles": articles, "photos": photos, "warnings": warnings}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("path", type=Path)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--bytes", type=int, required=True)
    parser.add_argument("--file-bytes", type=int, required=True)
    parser.add_argument("--entries", type=int, required=True)
    args = parser.parse_args()
    # POSIX bounds complement the portable input/decompression/tree budgets above.
    try:
        import resource

        resource.setrlimit(resource.RLIMIT_AS, (512 * MIB, 512 * MIB))
        resource.setrlimit(resource.RLIMIT_CPU, (30, 30))
    except ImportError:
        pass
    settings = replace(
        Settings(renderer=Path("unused"), data_dir=args.destination),
        max_unpacked_bytes=args.bytes,
        max_unpacked_file_bytes=args.file_bytes,
        max_archive_entries=args.entries,
    )
    try:
        plan = package_plan(args.path, args.destination, settings)
        (args.destination.parent / "import-plan.json").write_text(
            json.dumps(plan, ensure_ascii=False), encoding="utf-8"
        )
    except Exception as error:
        print(json.dumps({"error": str(error)[:2000]}, ensure_ascii=False))
        raise SystemExit(1) from None


if __name__ == "__main__":
    main()
