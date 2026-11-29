import os
import shutil
from dataclasses import dataclass
from pathlib import Path

MIB = 1024 * 1024
ROOT = Path(__file__).resolve().parents[2]


def repository_path(value: str) -> Path:
    path = Path(value).expanduser()
    return (path if path.is_absolute() else ROOT / path).resolve()


def api_token() -> str:
    token = os.getenv("IDML_API_TOKEN", "")
    filename = os.getenv("IDML_API_TOKEN_FILE", "")
    if not filename:
        return token
    if token:
        raise ValueError("Set only one of IDML_API_TOKEN and IDML_API_TOKEN_FILE")
    try:
        with repository_path(filename).open("rb") as stream:
            raw = stream.read(4097)
        if len(raw) > 4096:
            raise ValueError("API token file exceeds 4096 bytes")
        value = raw.decode("utf-8").strip()
    except (OSError, UnicodeError) as error:
        raise ValueError("Cannot read API token file as UTF-8") from error
    if not value or any(not 33 <= ord(character) <= 126 for character in value):
        raise ValueError("API token file must contain one nonempty ASCII token")
    return value


@dataclass(frozen=True)
class Settings:
    renderer: Path
    data_dir: Path
    token: str = ""
    workers: int = 1
    max_jobs: int = 16
    max_upload_bytes: int = 2048 * MIB
    max_unpacked_bytes: int = 8192 * MIB
    max_unpacked_file_bytes: int = 2048 * MIB
    max_archive_entries: int = 512
    max_output_bytes: int = 256 * MIB
    max_output_files: int = 128
    timeout_seconds: float = 300
    upload_timeout_seconds: float = 900
    max_log_bytes: int = 64 * 1024
    cli: Path | None = None
    font_dir: Path | None = None
    pdftoppm: str = "pdftoppm"
    cors_origins: tuple[str, ...] = ()
    max_resources: int = 2048
    policy_path: Path | None = None
    final_dir: Path | None = None

    def __post_init__(self):
        if not 1 <= self.workers <= 8 or not 1 <= self.max_jobs <= 1024:
            raise ValueError("workers must be 1..8 and max_jobs must be 1..1024")
        limits = (
            self.max_upload_bytes,
            self.max_unpacked_bytes,
            self.max_unpacked_file_bytes,
            self.max_archive_entries,
            self.max_output_bytes,
            self.max_output_files,
            self.max_log_bytes,
        )
        if min(limits) <= 0 or not 0 < self.timeout_seconds <= 3600:
            raise ValueError("limits must be positive; render timeout must be <= 3600 seconds")
        if not 0 < self.upload_timeout_seconds <= 3600:
            raise ValueError("upload timeout must be 0..3600 seconds")

    @classmethod
    def from_env(cls):
        executable = "idml-render.exe" if os.name == "nt" else "idml-render"
        default = shutil.which(executable) or str(ROOT / "target/release" / executable)
        return cls(
            renderer=repository_path(os.getenv("IDML_RENDER_BIN", default)),
            data_dir=repository_path(os.getenv("IDML_API_DATA_DIR", "tmp/editorial-api")),
            token=api_token(),
            workers=int(os.getenv("IDML_API_RENDER_WORKERS", "1")),
            max_jobs=int(os.getenv("IDML_API_MAX_JOBS", "16")),
            max_upload_bytes=int(os.getenv("IDML_API_MAX_UPLOAD_BYTES", str(2048 * MIB))),
            max_unpacked_bytes=int(os.getenv("IDML_API_MAX_UNPACKED_BYTES", str(8192 * MIB))),
            max_unpacked_file_bytes=int(
                os.getenv("IDML_API_MAX_UNPACKED_FILE_BYTES", str(2048 * MIB))
            ),
            upload_timeout_seconds=float(os.getenv("IDML_API_UPLOAD_TIMEOUT", "900")),
            timeout_seconds=float(os.getenv("IDML_API_RENDER_TIMEOUT", "300")),
            cli=repository_path(
                os.getenv(
                    "DESIGNCRAFT_CLI_BIN",
                    "target/release/designcraft-cli" + (".exe" if os.name == "nt" else ""),
                )
            ),
            font_dir=repository_path(os.environ["IDML_FONT_DIR"])
            if os.getenv("IDML_FONT_DIR")
            else None,
            pdftoppm=os.getenv("PDFTOPPM_BIN", "pdftoppm"),
            cors_origins=tuple(filter(None, os.getenv("IDML_API_CORS_ORIGINS", "").split(","))),
            policy_path=repository_path(
                os.getenv("IDML_EDITORIAL_POLICY", "corpus/editorial-rules.txt")
            ),
            final_dir=repository_path(os.getenv("IDML_API_FINAL_DIR", "test/output/web-editorial")),
        )
