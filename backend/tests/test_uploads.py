import stat
import struct
from dataclasses import replace
from io import BytesIO
from pathlib import Path
from zipfile import ZipFile, ZipInfo

import pytest

from render_api.config import MIB, Settings
from render_api.uploads import InvalidPackage, unpack


def package(tmp_path, entries, **overrides):
    path = tmp_path / "upload.zip"
    with ZipFile(path, "w") as archive:
        archive.writestr("input.idml", b"document")
        for name, data in entries:
            archive.writestr(name, data)
    destination = tmp_path / "input"
    destination.mkdir()
    settings = replace(Settings(renderer=Path("unused"), data_dir=tmp_path), **overrides)
    return path, destination, settings


@pytest.mark.parametrize(
    "name",
    [
        "../escape",
        "/tmp/escape",
        "Links/../../escape",
        "Links\\escape",
        "Links/C:escape",
        "Links/NUL.png",
        "Links/COM¹",
        "Links/dir./image",
        "Links//image",
        "Links/./image",
        "outside.exe",
        "Links/" + "a" * 241,
    ],
)
def test_reject_unsafe_paths(tmp_path, name):
    args = package(tmp_path, [(name, b"data")])
    if "\\" in name:
        # Windows ZipInfo normalizes backslashes; patch both ZIP headers to keep the attack.
        args[0].write_bytes(
            args[0].read_bytes().replace(name.replace("\\", "/").encode(), name.encode())
        )
    with pytest.raises(InvalidPackage):
        unpack(*args)
    assert list(args[1].iterdir()) == []


def test_reject_symlinks(tmp_path):
    info = ZipInfo("Links/image.jpg")
    info.create_system = 3
    info.external_attr = (stat.S_IFLNK | 0o777) << 16
    with pytest.raises(InvalidPackage, match="special"):
        unpack(*package(tmp_path, [(info, b"../../outside")]))


@pytest.mark.parametrize("wrapped", [False, True])
def test_existing_indesign_package_preserves_links_fonts_and_companions(tmp_path, wrapped):
    prefix = "기존 신문/" if wrapped else ""
    path = tmp_path / "package.zip"
    entries = {
        prefix + "신문.idml": b"PK synthetic",
        prefix + "신문.indd": b"original",
        prefix + "신문.pdf": b"%PDF reference",
        prefix + "인쇄 지침.txt": b"instructions",
        prefix + "Links/사진.jpg": b"image",
        prefix + "Document Fonts/font.ttf": b"font",
        "__MACOSX/._신문.idml": b"ignored",
    }
    with ZipFile(path, "w") as archive:
        archive.writestr(prefix + "Links/", b"")
        for name, data in entries.items():
            archive.writestr(name, data)
    destination = tmp_path / "input"
    settings = Settings(renderer=Path("unused"), data_dir=tmp_path)
    document = unpack(path, destination, settings)
    assert document == destination / (prefix + "신문.idml")
    assert document.read_bytes() == b"PK synthetic"
    assert (document.parent / "Links/사진.jpg").read_bytes() == b"image"
    assert (document.parent / "Document Fonts/font.ttf").read_bytes() == b"font"
    assert (document.parent / "신문.indd").read_bytes() == b"original"


@pytest.mark.parametrize(
    "entries",
    [
        [("Links/Image", b"a"), ("Links/image", b"b")],
        [("Links/é", b"a"), ("Links/e\u0301", b"b")],
        [("second.idml", b"other")],
    ],
)
def test_reject_ambiguous_packages(tmp_path, entries):
    with pytest.raises(InvalidPackage):
        unpack(*package(tmp_path, entries))


def test_limits_and_lying_directory_count(tmp_path):
    args = package(tmp_path, [("Links/a", b"x" * 100)], max_unpacked_bytes=16)
    with pytest.raises(InvalidPackage, match="size limit"):
        unpack(*args)
    assert list(args[1].iterdir()) == []
    data = bytearray(args[0].read_bytes())
    end = data.rfind(b"PK\x05\x06")
    struct.pack_into("<HH", data, end + 8, 1, 1)
    args[0].write_bytes(data)
    with pytest.raises(InvalidPackage, match="directory"):
        unpack(args[0], args[1], replace(args[2], max_unpacked_bytes=1024))


def test_rejected_zip_request_is_removed(api):
    content = BytesIO()
    with ZipFile(content, "w") as archive:
        archive.writestr("../escape", b"bad")
    with api() as (client, manager):
        response = client.post("/renders", files={"file": ("bad.zip", content.getvalue())})
        assert response.status_code == 400
        assert list(manager.jobs_dir.iterdir()) == []


def test_unpacked_file_limit_is_configurable_and_checked_before_extraction(tmp_path):
    args = package(tmp_path, [("Links/photo.jpg", b"x" * 32)], max_unpacked_file_bytes=31)
    with pytest.raises(InvalidPackage, match="unpacked file exceeds"):
        unpack(*args)
    assert list(args[1].iterdir()) == []
    document = unpack(args[0], args[1], replace(args[2], max_unpacked_file_bytes=32))
    assert document.read_bytes() == b"document"
    assert (args[1] / "Links/photo.jpg").read_bytes() == b"x" * 32


@pytest.mark.parametrize("endpoint", ["assets", "renders"])
def test_package_above_old_upload_and_entry_limits(api, tmp_path, endpoint):
    # Stream a stored ZIP so both HTTP bytes and one linked file exceed the old limits.
    path = tmp_path / "large-package.zip"
    with ZipFile(path, "w") as archive:
        archive.writestr("input.idml", b"PK\x03\x04synthetic")
        with archive.open("Links/large.jpg", "w") as linked:
            chunk = b"x" * MIB
            for _ in range(257):
                linked.write(chunk)
    with api() as (client, manager):
        if endpoint == "assets":
            project = client.post("/api/projects", json={"name": "Large package"}).json()["id"]
            url = f"/api/projects/{project}/assets"
            data = {"type": "source"}
            expected = 201
        else:
            url, data, expected = "/renders", {}, 202
        assert client.get("/api/capabilities").json()["max_upload_bytes"] == 2 * 1024**3
        with path.open("rb") as upload:
            response = client.post(url, files={"file": (path.name, upload)}, data=data)
        assert response.status_code == expected, response.text
        if endpoint == "renders":
            extracted = manager.directory(response.json()["id"]) / "input/Links/large.jpg"
        else:
            extracted = manager.settings.data_dir / "editorial/assets"
            extracted = extracted / response.json()["id"] / "package/Links/large.jpg"
        assert extracted.stat().st_size == 257 * MIB
