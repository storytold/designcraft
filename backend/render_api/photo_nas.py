"""Read-only access to the configured newspaper's Synology File Station."""

import json
import re
import time
from contextlib import contextmanager, suppress
from pathlib import PurePosixPath
from urllib.parse import urlencode
from urllib.request import HTTPRedirectHandler, Request, build_opener

from .uploads import CHUNK

ORIGIN = "https://okinews.synology.me:5001"
PHOTO_ROOT = "/편집국공유문서/기사집배신/사진"
PHOTO_SUFFIXES = {".jpg", ".jpeg", ".png"}
MAX_SUBFOLDER_LENGTH = 2048
API_NAMES = ("SYNO.API.Auth", "SYNO.FileStation.List", "SYNO.FileStation.Download")


class NasError(ValueError):
    pass


class NasLimitError(NasError):
    pass


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


def valid_name(value: str) -> bool:
    return (
        0 < len(value) <= 255
        and value.strip() not in {"", ".", ".."}
        and not any(ord(char) < 32 or char in "/\\\x7f" for char in value)
    )


def photo_name(value: str) -> bool:
    return valid_name(value) and PurePosixPath(value).suffix.lower() in PHOTO_SUFFIXES


def issue_path(folder: str, subfolder: str = "") -> str:
    if not valid_name(folder):
        raise NasError("호수 폴더 이름 한 개를 입력해주세요.")
    if subfolder and (
        len(subfolder) > MAX_SUBFOLDER_LENGTH
        or not all(valid_name(name) for name in subfolder.split("/"))
    ):
        raise NasError("호수 폴더 안의 상대 경로만 선택할 수 있습니다.")
    root = f"{PHOTO_ROOT}/{folder}"
    return f"{root}/{subfolder}" if subfolder else root


class PhotoNas:
    def __init__(self, account: str, password: str):
        self.account = account
        self.password = password
        self.opener = build_opener(NoRedirect)
        self.deadline = time.monotonic() + 45

    def remaining(self):
        remaining = self.deadline - time.monotonic()
        if remaining <= 0:
            raise NasError("NAS 요청 시간이 초과되었습니다.")
        return remaining

    def request(self, endpoint, fields, *, post=False):
        encoded = urlencode(fields)
        url = f"{ORIGIN}/webapi/{endpoint}"
        return self.opener.open(
            Request(url, data=encoded.encode("ascii")) if post else Request(f"{url}?{encoded}"),
            timeout=min(10, self.remaining()),
        )

    def data(self, endpoint, fields, *, post=False):
        with self.request(endpoint, fields, post=post) as response:
            raw = bytearray()
            while chunk := response.read1(CHUNK):
                self.remaining()
                raw.extend(chunk)
                if len(raw) > CHUNK:
                    raise NasError("NAS 목록 응답이 너무 큽니다.")
        self.remaining()
        result = json.loads(raw)
        if not isinstance(result, dict) or result.get("success") is not True:
            raise NasError("NAS가 요청을 거부했습니다. 계정 권한과 폴더 이름을 확인해주세요.")
        return result.get("data", {})

    def endpoints(self):
        info = self.data(
            "query.cgi",
            {"api": "SYNO.API.Info", "version": 1, "method": "query", "query": ",".join(API_NAMES)},
        )
        endpoints = {}
        for api, version in zip(API_NAMES, (3, 2, 2), strict=True):
            item = info[api]
            path = item["path"]
            if not re.fullmatch(r"[A-Za-z0-9_.-]+\.cgi", path):
                raise NasError("NAS가 지원되는 API 경로를 반환하지 않았습니다.")
            version = max(version, item["minVersion"])
            if version > item["maxVersion"]:
                raise NasError("NAS File Station API 버전이 호환되지 않습니다.")
            endpoints[api] = (path, version)
        return endpoints

    @contextmanager
    def session(self, api):
        try:
            endpoints = self.endpoints()
            auth, auth_version = endpoints["SYNO.API.Auth"]
            fields = {"api": "SYNO.API.Auth", "version": auth_version, "session": "FileStation"}
            login = self.data(
                auth,
                {
                    **fields,
                    "method": "login",
                    "account": self.account,
                    "passwd": self.password,
                    "format": "sid",
                },
                post=True,
            )
            sid = login["sid"]
            if not isinstance(sid, str) or not sid:
                raise NasError("NAS 로그인 응답에 세션 정보가 없습니다.")
            endpoint, version = endpoints[api]
            try:
                yield endpoint, {"api": api, "version": version, "_sid": sid}
            finally:
                with suppress(OSError, ValueError):
                    self.data(auth, {**fields, "method": "logout", "_sid": sid}, post=True)
        except (OSError, KeyError, TypeError, UnicodeError, json.JSONDecodeError):
            raise NasError("NAS에 연결하지 못했거나 올바른 응답을 받지 못했습니다.") from None

    def list_photos(self, folder, offset, limit, *, subfolder=""):
        parent = issue_path(folder, subfolder)
        with self.session("SYNO.FileStation.List") as (endpoint, fields):
            data = self.data(
                endpoint,
                {
                    **fields,
                    "method": "list",
                    "folder_path": parent,
                    "offset": offset,
                    "limit": limit,
                },
            )
            files = data["files"]
            total = data["total"]
            if not isinstance(files, list) or len(files) > limit or type(total) is not int:
                raise NasError("NAS가 올바른 사진 목록을 반환하지 않았습니다.")
            names = [
                file["name"]
                for file in files
                if isinstance(file, dict)
                and file.get("isdir") is False
                and isinstance(file.get("name"), str)
                and photo_name(file["name"])
            ]
            folders = [
                file["name"]
                for file in files
                if isinstance(file, dict)
                and file.get("isdir") is True
                and isinstance(file.get("name"), str)
                and valid_name(file["name"])
            ]
            next_offset = offset + len(files)
            return {
                "names": names,
                "folders": folders,
                "next_offset": next_offset if files and next_offset < total else None,
            }

    def download(self, folder, name, stream, max_bytes, *, subfolder=""):
        parent = issue_path(folder, subfolder)
        if not photo_name(name):
            raise NasError("JPG 또는 PNG 사진 파일 이름을 입력해주세요.")
        with self.session("SYNO.FileStation.Download") as (endpoint, fields):
            with self.request(
                endpoint,
                {
                    **fields,
                    "method": "download",
                    "path": json.dumps([f"{parent}/{name}"], ensure_ascii=False),
                    "mode": "download",
                },
                post=True,
            ) as response:
                size = 0
                while chunk := response.read1(CHUNK):
                    self.remaining()
                    size += len(chunk)
                    if size > max_bytes:
                        raise NasLimitError("사진 크기가 업로드 제한을 초과했습니다.")
                    stream.write(chunk)
                self.remaining()
        stream.seek(0)
