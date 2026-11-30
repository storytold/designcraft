"""Synthetic article folders, OOXML/HWPX and a minimal real HWP 5 compound file."""

import struct
import zlib
from io import BytesIO
from zipfile import ZIP_DEFLATED, ZipFile

import pytest
from test_editorial import png, result, setup_job

from render_api.article_import import manuscript_text


def zip_bytes(entries):
    output = BytesIO()
    with ZipFile(output, "w", ZIP_DEFLATED) as archive:
        for name, data in entries:
            archive.writestr(name, data)
    return output.getvalue()


def docx(body="첫 문단", second="두 번째 문단"):
    return zip_bytes(
        [
            (
                "word/document.xml",
                (
                    '<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">'
                    f"<w:body><w:p><w:r><w:t>{body}</w:t></w:r></w:p>"
                    f"<w:p><w:r><w:t>{second}</w:t></w:r></w:p></w:body></w:document>"
                ).encode(),
            )
        ]
    )


def hwpx():
    return zip_bytes(
        [
            (
                f"Contents/section{i}.xml",
                (
                    '<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" '
                    'xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph">'
                    f"<hp:p><hp:run><hp:t>본문 {i}<hp:lineBreak/>다음 줄</hp:t>"
                    "</hp:run></hp:p></hs:sec>"
                ).encode(),
            )
            for i in [10, 2, 0]
        ]
    )


def hwp(*, compressed=True, flags=0):
    """Four CFB sectors; FileHeader and BodyText/Section0 use the mini stream."""
    free, end = 0xFFFFFFFF, 0xFFFFFFFE
    header = bytearray(512)
    header[:8] = bytes.fromhex("d0cf11e0a1b11ae1")
    struct.pack_into("<HHHHH", header, 24, 0x3E, 3, 0xFFFE, 9, 6)
    struct.pack_into("<IIIIIIIII", header, 40, 0, 1, 1, 0, 4096, 3, 1, end, 0)
    struct.pack_into("<109I", header, 76, 0, *([free] * 108))
    fat = struct.pack("<128I", 0xFFFFFFFD, end, end, end, *([free] * 124))
    file_header = bytearray(256)
    file_header[:18] = b"HWP Document File\0"
    struct.pack_into("<II", file_header, 32, 0x05000100, flags | int(compressed))
    text = "한글 원고 본문\r다음 문단\r".encode("utf-16-le")
    record = struct.pack("<I", 67 | (len(text) << 20)) + text
    if compressed:
        compressor = zlib.compressobj(wbits=-15)
        record = compressor.compress(record) + compressor.flush()

    def entry(name, kind, right=free, child=free, start=end, size=0):
        data = bytearray(128)
        encoded = (name + "\0").encode("utf-16-le")
        data[: len(encoded)] = encoded
        struct.pack_into("<HBBIII", data, 64, len(encoded), kind, 1, free, right, child)
        struct.pack_into("<IQ", data, 116, start, size)
        return data

    directory = b"".join(
        [
            entry("Root Entry", 5, child=1, start=2, size=512),
            entry("FileHeader", 2, right=2, start=0, size=256),
            entry("BodyText", 1, child=3),
            entry("Section0", 2, start=4, size=len(record)),
        ]
    )
    mini = bytes(file_header) + record + bytes(256 - len(record))
    mini_fat = struct.pack("<128I", 1, 2, 3, end, end, *([free] * 123))
    return bytes(header) + fat + directory + mini + mini_fat


@pytest.mark.parametrize("compressed", [False, True])
def test_real_hwp5_body_not_preview(tmp_path, compressed):
    path = tmp_path / "article.hwp"
    path.write_bytes(hwp(compressed=compressed))
    assert manuscript_text(path) == "한글 원고 본문\n다음 문단"


def test_import_all_formats_and_photo_ownership(api):
    entries = [
        ("이번호/기사A/기사A.txt", "TXT 본문 전체\n".encode("cp949")),
        ("이번호/기사A/사진/현장.png", png()),
        ("이번호/기사B.docx", docx()),
        ("이번호/기사B_01.png", png()),
        ("이번호/기사C.hwp", hwp()),
        ("이번호/기사D.hwpx", hwpx()),
        ("이번호/공용.png", png()),
        ("이번호/notes.pdf", b"%PDF companion"),
        ("__MACOSX/._article.txt", b"ignored"),
    ]
    package_data = zip_bytes(entries)
    with api() as (client, _):
        project = result(client.post("/api/projects", json={"name": "신문"}), 201)["id"]
        imported = result(
            client.post(
                f"/api/projects/{project}/article-packages",
                files={"file": ("원고.zip", package_data)},
            ),
            201,
        )
        assert len(imported["articles"]) == 4
        assert imported["photo_count"] == 3
        assert [a["photo_count"] for a in imported["articles"]] == [1, 1, 0, 0]
        assert any("공용.png" in warning for warning in imported["warnings"])
        assert any("notes.pdf" in warning for warning in imported["warnings"])
        bodies = [
            client.get(f"/api/articles/{a['id']}").json()["data"]["body"]
            for a in imported["articles"]
        ]
        assert bodies == [
            "TXT 본문 전체\n",
            "첫 문단\n두 번째 문단",
            "한글 원고 본문\n다음 문단",
            "본문 0\n다음 줄\n본문 2\n다음 줄\n본문 10\n다음 줄",
        ]
        asset = imported["package"]
        assert client.get(f"/api/assets/{asset['id']}/download").content == package_data


@pytest.mark.parametrize(
    "entries",
    [
        [("../article.txt", b"unsafe")],
        [("a.txt", b"body"), ("A.txt", b"duplicate")],
        [("a.txt", b"body"), ("photo.png", b"not a photo")],
        [("a.txt", b"body"), ("broken.docx", b"corrupt")],
        [("secure.hwp", hwp(flags=2))],
        [("a.docx", docx('<!DOCTYPE nope [<!ENTITY x "bad">]>'))],
        [("only.png", png())],
        [("empty.txt", b"  ")],
    ],
)
def test_import_failure_is_atomic_and_cleans_files(api, entries):
    with api() as (client, manager):
        project = result(client.post("/api/projects", json={"name": "신문"}), 201)["id"]
        response = client.post(
            f"/api/projects/{project}/article-packages",
            files={"file": ("bad.zip", zip_bytes(entries))},
        )
        assert response.status_code == 400, response.text
        for kind in ["article", "asset"]:
            assert client.get(f"/api/projects/{project}/resources?kind={kind}").json()["total"] == 0
        assert list((manager.settings.data_dir / "editorial/assets").iterdir()) == []


def test_fonts_default_to_project_snapshot_and_zip_members_are_staged(api, tmp_path):
    from render_api.editorial_engine import NativeEngine

    with api() as (client, manager):
        ctx = setup_job(client)
        base = f"/api/projects/{ctx['project']}"
        uploaded = result(
            client.post(
                base + "/assets",
                data={"type": "font"},
                files={
                    "file": (
                        "fonts.zip",
                        zip_bytes(
                            [
                                ("폰트/one.ttf", b"\0\1\0\0synthetic"),
                                ("폰트/two.otf", b"OTTOsynthetic"),
                                ("폰트/LICENSE.txt", b"Synthetic font licence notice"),
                            ]
                        ),
                    )
                },
            ),
            201,
        )
        job = result(client.post(base + "/edit-jobs", json=ctx["request"]), 201)
        fonts = job["data"]["snapshot"]["fonts"]
        assert len(fonts) == 1 and fonts[0]["id"] == uploaded["id"]
        work = tmp_path / "work"
        work.mkdir()

        def asset_path(asset):
            return (
                manager.settings.data_dir
                / "editorial/assets"
                / asset["id"]
                / asset["data"]["entry"]
            )

        engine = NativeEngine(manager.settings).with_fonts(fonts, asset_path, work)
        assert len(list(engine.settings.font_dir.iterdir())) == 2
        # A saved job still uses its original font list after later uploads.
        result(
            client.post(
                base + "/assets", data={"type": "font"}, files={"file": ("new.ttf", b"\0\1\0\0new")}
            ),
            201,
        )
        old = client.get(f"/api/edit-jobs/{job['id']}").json()
        assert len(old["data"]["snapshot"]["fonts"]) == 1
        override = result(
            client.post(base + "/edit-jobs", json={**ctx["request"], "font_asset_ids": []}), 201
        )
        assert override["data"]["snapshot"]["fonts"] == []


def test_storage_failure_rolls_back_whole_import(api):
    with api(max_resources=3) as (client, manager):
        project = result(client.post("/api/projects", json={"name": "신문"}), 201)["id"]
        response = client.post(
            f"/api/projects/{project}/article-packages",
            files={"file": ("articles.zip", zip_bytes([("a.txt", b"one"), ("b.txt", b"two")]))},
        )
        assert response.status_code == 429
        for kind in ["article", "asset"]:
            assert client.get(f"/api/projects/{project}/resources?kind={kind}").json()["total"] == 0
        assert list((manager.settings.data_dir / "editorial/assets").iterdir()) == []


def test_xml_entities_and_depth_are_refused(tmp_path):
    from render_api.uploads import InvalidPackage

    for xml in [
        '<!DOCTYPE document [<!ENTITY x SYSTEM "file:///outside">]><document>&x;</document>',
        "<document>" + "<p>" * 130 + "text" + "</p>" * 130 + "</document>",
    ]:
        path = tmp_path / "article.docx"
        path.write_bytes(zip_bytes([("word/document.xml", xml.encode())]))
        with pytest.raises(InvalidPackage):
            manuscript_text(path)
