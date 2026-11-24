"""Create the local Compose secret without printing or overwriting credentials."""

import os
import secrets
from pathlib import Path


def main():
    path = Path(__file__).resolve().parent / "secrets" / "api-token"
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    if os.name != "nt" and path.parent.stat().st_mode & 0o077:
        raise SystemExit(
            "Restrict deploy/secrets to mode 0700 before creating a token."
        )
    try:
        # A private parent directory protects the host file; the mounted file must be
        # readable by container UID 10001 (Compose file secrets retain host ownership).
        descriptor = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o644)
    except FileExistsError:
        print("Existing deploy/secrets/api-token preserved.")
        return
    with os.fdopen(descriptor, "w", encoding="utf-8") as stream:
        if os.name != "nt":
            os.fchmod(stream.fileno(), 0o644)
        stream.write(secrets.token_urlsafe(32) + "\n")
    print(
        "Created deploy/secrets/api-token. Enter its contents in the web connection settings."
    )


if __name__ == "__main__":
    main()
