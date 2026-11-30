"""File Station wire-contract tests using synthetic data only."""

import json
import unittest
from io import BytesIO
from unittest.mock import patch
from urllib.parse import parse_qs, urlsplit

from render_api.photo_nas import (
    API_NAMES,
    ORIGIN,
    PHOTO_ROOT,
    NasError,
    NasLimitError,
    PhotoNas,
    valid_name,
)


class TestPhotoNas(unittest.TestCase):
    def test_list_download_and_logout(self):
        calls = []

        def open_request(request, *, timeout):
            url = urlsplit(request.full_url)
            self.assertEqual(f"{url.scheme}://{url.netloc}", ORIGIN)
            self.assertGreater(timeout, 0)
            fields = parse_qs(request.data.decode() if request.data else url.query)
            method = fields["method"][0]
            calls.append(method)
            if method == "download":
                self.assertEqual(
                    json.loads(fields["path"][0]), [f"{PHOTO_ROOT}/1867호/마을/행사/마을.png"]
                )
                return BytesIO(b"synthetic original")
            if method == "query":
                data = {
                    api: {"path": "entry.cgi", "minVersion": 1, "maxVersion": 5}
                    for api in API_NAMES
                }
            elif method == "login":
                self.assertEqual(request.get_method(), "POST")
                self.assertFalse(url.query)
                self.assertEqual(fields["session"], ["FileStation"])
                self.assertEqual(fields["passwd"], ["synthetic-password"])
                data = {"sid": "fixture-sid"}
            elif method == "list":
                self.assertEqual(fields["folder_path"], [f"{PHOTO_ROOT}/1867호/마을/행사"])
                self.assertNotIn("filetype", fields)
                self.assertNotIn("pattern", fields)
                self.assertEqual(fields["offset"], ["1"])
                self.assertEqual(fields["_sid"], ["fixture-sid"])
                data = {
                    "files": [
                        {"name": "마을.png", "isdir": False},
                        {"name": "다음 폴더", "isdir": True},
                        {"name": "other.pdf", "isdir": False},
                        {"name": "..", "isdir": True},
                    ],
                    "total": 6,
                }
            else:
                self.assertEqual(method, "logout")
                self.assertEqual(fields["_sid"], ["fixture-sid"])
                data = {}
            return BytesIO(json.dumps({"success": True, "data": data}).encode())

        client = PhotoNas("test-account", "synthetic-password")
        with patch.object(client.opener, "open", side_effect=open_request):
            self.assertEqual(
                client.list_photos("1867호", 1, 4, subfolder="마을/행사"),
                {"names": ["마을.png"], "folders": ["다음 폴더"], "next_offset": 5},
            )
            target = BytesIO()
            client.download("1867호", "마을.png", target, 100, subfolder="마을/행사")
            self.assertEqual(target.read(), b"synthetic original")
            with self.assertRaises(NasLimitError):
                client.download("1867호", "마을.png", BytesIO(), 4, subfolder="마을/행사")
        self.assertEqual(
            calls,
            [
                "query",
                "login",
                "list",
                "logout",
                "query",
                "login",
                "download",
                "logout",
                "query",
                "login",
                "download",
                "logout",
            ],
        )

    def test_nested_paths_cannot_escape_issue_folder(self):
        client = PhotoNas("test-account", "synthetic-password")
        with patch.object(client.opener, "open") as open_request:
            for subfolder in ("/사진", "../1868호", "행사/.. /사진", r"행사\사진", "행사//사진"):
                with self.subTest(subfolder=subfolder):
                    with self.assertRaises(NasError):
                        client.list_photos("1867호", 0, 10, subfolder=subfolder)
                    with self.assertRaises(NasError):
                        client.download("1867호", "마을.png", BytesIO(), 10, subfolder=subfolder)
            open_request.assert_not_called()

    def test_only_accepts_single_path_components(self):
        self.assertTrue(valid_name("1867호"))
        for unsafe in ("", ".", "..", "../1867", "dir\\file.png", "a\x00.png"):
            self.assertFalse(valid_name(unsafe))
