"""Bounded package extraction; never use an uploaded name as a host path."""

import stat
import struct
import unicodedata
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZIP_STORED, BadZipFile, ZipFile

from .config import Settings

CHUNK = 1024 * 1024
RESERVED = {"CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"} | {
    f"{prefix}{number}" for prefix in ("COM", "LPT") for number in "123456789¹²³"
}


class InvalidPackage(ValueError):
    pass


def safe_parts(name: str) -> list[str]:
    parts = name.rstrip("/").split("/")
    if (
        len(name) > 240
        or len(parts) > 16
        or any(
            not part
            or part in (".", "..")
            or part.endswith((" ", "."))
            or any(ord(c) < 32 or c in '<>:"\\|?*' for c in part)
            or part.split(".", 1)[0].upper() in RESERVED
            for part in parts
        )
    ):
        raise InvalidPackage("Unsafe or excessively long archive path")
    return parts


def check_directory(path: Path, limit: int):
    """Bound the central directory before ZipFile allocates an entry object per file.

    ZIP64/multi-disk packages are intentionally unsupported by this upload boundary.
    The nested IDML itself is left to the renderer's IDML parser.
    """
    size = path.stat().st_size
    with path.open("rb") as stream:
        stream.seek(max(0, size - 65557))
        tail = stream.read(65557)
        index = tail.rfind(b"PK\x05\x06")
        if index < 0 or len(tail) - index < 22:
            raise InvalidPackage("Not a ZIP package")
        _, disk, start_disk, local_count, count, length, offset, comment = struct.unpack_from(
            "<4s4H2IH", tail, index
        )
        end = size - len(tail) + index
        if (
            disk
            or start_disk
            or local_count != count
            or not 0 < count <= limit
            or length > 2 * MIB
            or offset + length != end
            or index + 22 + comment != len(tail)
        ):
            raise InvalidPackage("ZIP directory exceeds limits or uses an unsupported ZIP layout")
        stream.seek(offset)
        directory = stream.read(length)
    cursor = 0
    actual_count = 0
    while cursor < length:
        if cursor + 46 > length or directory[cursor : cursor + 4] != b"PK\x01\x02":
            raise InvalidPackage("Invalid ZIP directory")
        names, extra, comments = struct.unpack_from("<3H", directory, cursor + 28)
        cursor += 46 + names + extra + comments
        actual_count += 1
        if actual_count > limit:
            raise InvalidPackage("Too many archive entries")
    if cursor != length or actual_count != count:
        raise InvalidPackage("Inconsistent ZIP directory")


MIB = 1024 * 1024


def archive_entries(archive: ZipFile, settings: Settings):
    """Validate the entire archive before creating any member paths."""
    seen: set[str] = set()
    files = []
    total = 0
    for info in archive.infolist():
        parts = safe_parts(info.orig_filename)
        key = unicodedata.normalize("NFC", "/".join(parts)).casefold()
        mode = stat.S_IFMT(info.external_attr >> 16)
        if info.compress_type not in (ZIP_STORED, ZIP_DEFLATED):
            raise InvalidPackage("Only stored or deflated ZIP entries are accepted")
        if key in seen or mode not in (0, stat.S_IFREG, stat.S_IFDIR) or info.flag_bits & 1:
            raise InvalidPackage("Duplicate paths, special files and encrypted files are refused")
        seen.add(key)
        if info.file_size > settings.max_unpacked_file_bytes:
            raise InvalidPackage("An unpacked file exceeds the size limit")
        total += info.file_size
        if total > settings.max_unpacked_bytes:
            raise InvalidPackage("Unpacked package exceeds the size limit")
        if not info.is_dir():
            files.append((info, parts))
    # A file cannot also be the parent directory of another member (including case aliases).
    file_keys = {unicodedata.normalize("NFC", "/".join(p)).casefold() for _, p in files}
    for _, parts in files:
        if any(
            unicodedata.normalize("NFC", "/".join(parts[:i])).casefold() in file_keys
            for i in range(1, len(parts))
        ):
            raise InvalidPackage("Conflicting archive files and directories")
    return files


def ignored_member(parts):
    return (
        "__MACOSX" in parts or parts[-1] in {".DS_Store", "Thumbs.db"} or parts[-1].startswith("._")
    )


def extract_entries(archive, files, destination, settings):
    actual = 0
    for info, parts in files:
        target = destination.joinpath(*parts)
        target.parent.mkdir(parents=True, exist_ok=True)
        written = 0
        with archive.open(info) as source, target.open("xb") as output:
            while chunk := source.read(CHUNK):
                written += len(chunk)
                actual += len(chunk)
                if written > info.file_size or actual > settings.max_unpacked_bytes:
                    raise InvalidPackage("Expanded package exceeds the size limit")
                output.write(chunk)
        if written != info.file_size:
            raise InvalidPackage("Truncated archive member")


def unpack(path: Path, destination: Path, settings: Settings) -> Path:
    check_directory(path, settings.max_archive_entries)
    try:
        with ZipFile(path) as archive:
            files = [(i, p) for i, p in archive_entries(archive, settings) if not ignored_member(p)]
            documents = [p for _, p in files if p[-1].lower().endswith(".idml")]
            if len(documents) != 1:
                raise InvalidPackage("Include exactly one IDML document; INDD alone cannot be read")
            document = documents[0]
            root = document[:-1]
            for _, parts in files:
                relative = parts[len(root) :]
                if parts[: len(root)] != root or not relative:
                    raise InvalidPackage("Package files must share the IDML's package folder")
                companion = len(relative) == 1 and Path(relative[0]).suffix.lower() in {
                    ".idml",
                    ".indd",
                    ".pdf",
                    ".txt",
                    ".idlk",
                }
                if not companion and (
                    len(relative) < 2 or relative[0] not in ("Links", "Document Fonts")
                ):
                    raise InvalidPackage(
                        "Package files must be IDML companions, Links/* or Document Fonts/*"
                    )
            extract_entries(archive, files, destination, settings)
    except (BadZipFile, NotImplementedError, RuntimeError) as error:
        raise InvalidPackage("Corrupt, encrypted or unsupported ZIP package") from error
    return destination.joinpath(*document)


def unpack_fonts(path: Path, destination: Path, settings: Settings):
    check_directory(path, settings.max_archive_entries)
    try:
        with ZipFile(path) as archive:
            files = [(i, p) for i, p in archive_entries(archive, settings) if not ignored_member(p)]
            fonts = [(i, p) for i, p in files if Path(p[-1]).suffix.lower() in {".ttf", ".otf"}]
            if not fonts or len(fonts) > 128:
                raise InvalidPackage("Include 1..128 TTF/OTF fonts in a font ZIP")
            if any(
                Path(p[-1]).suffix.lower() not in {".ttf", ".otf", ".txt", ".md", ".pdf"}
                for _, p in files
            ):
                raise InvalidPackage("Font ZIPs accept TTF/OTF fonts and licence documents")
            extract_entries(archive, files, destination, settings)
        paths = [destination.joinpath(*p) for _, p in fonts]
        for font in paths:
            with font.open("rb") as stream:
                if stream.read(4) not in {b"OTTO", b"\x00\x01\x00\x00"}:
                    raise InvalidPackage("File content does not match a TTF/OTF font")
        return paths
    except (BadZipFile, NotImplementedError, RuntimeError) as error:
        raise InvalidPackage("Corrupt, encrypted or unsupported font ZIP") from error
