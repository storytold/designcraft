"""Keep working files in repository tmp; publish completed, distinct bundles only."""

from pathlib import Path
import filecmp
import json
import re
import uuid
import time

ROOT = Path(__file__).resolve().parents[1]
TMP_ROOT = ROOT / "tmp"


def new_workspace(kind):
    if not isinstance(kind, str) or not re.fullmatch(r"[a-z][a-z0-9-]{0,63}", kind):
        raise ValueError("invalid scratch workspace kind")
    base = TMP_ROOT.resolve()
    if not base.is_relative_to(ROOT.resolve()):
        raise ValueError("repository tmp resolves outside the workspace")
    scratch = (base / kind / ("run-" + uuid.uuid4().hex[:16])).resolve()
    if not scratch.is_relative_to(base):
        raise ValueError("scratch workspace escapes repository tmp")
    scratch.mkdir(parents=True)
    (scratch / "work").mkdir()
    print(f"Working files: {scratch}", flush=True)
    # The result folder is created by the builder, after validating its inputs.
    return scratch / "result", scratch / "work"


def _files(root):
    """Bound duplicate comparisons; oversized trees are published without deduplication."""
    files, pending, total, entries = {}, [root], 0, 0
    while pending:
        directory = pending.pop()
        for path in directory.iterdir():
            entries += 1
            if entries > 20_000 or path.is_symlink() or not path.resolve().is_relative_to(root):
                return None
            if path.is_dir():
                pending.append(path)
            elif path.is_file():
                size = path.stat().st_size
                total += size
                if size > 256 * 1024 * 1024 or total > 2 * 1024 * 1024 * 1024:
                    return None
                files[path.relative_to(root)] = size
            else:
                return None
    return files


def _same_bundle(first, second):
    files = _files(first)
    if files is None or files != _files(second):
        return False
    return all(filecmp.cmp(first / name, second / name, shallow=False) for name in files)


def publish_run(result, output):
    """Leave failures/identical retries in tmp; never move a source or older final run."""
    result, output = result.resolve(strict=True), output.resolve()
    if not result.is_relative_to(TMP_ROOT.resolve()) or result.name != "result":
        raise ValueError("only a staged tmp result can be published")
    if not re.fullmatch(r"run-[a-f0-9]{16}", result.parent.name):
        raise ValueError("invalid staged run name")
    if output == result or output in result.parents or result in output.parents:
        raise ValueError("publication and staging trees must be separate")
    pointer = output / "latest.json"
    if pointer.is_file() and pointer.stat().st_size <= 2 * 1024 * 1024:
        try:
            latest = json.loads(pointer.read_text(encoding="utf-8"))
            name = latest.get("run")
            if isinstance(name, str) and re.fullmatch(r"run-[a-z0-9-]{1,80}", name):
                previous = (output / name).resolve()
                if previous.is_relative_to(output) and previous.is_dir() and _same_bundle(result, previous):
                    print(f"Identical result reused: {previous}; duplicate retained in {result}", flush=True)
                    return previous
        except (OSError, ValueError, TypeError, AttributeError, RecursionError):
            # A malformed/unreadable old pointer cannot authorize moving any old files.
            pass
    output.mkdir(parents=True, exist_ok=True)
    destination = output / result.parent.name
    if destination.exists():
        raise ValueError("final run already exists")
    # Same-filesystem rename publishes the whole bundle; a failure leaves it in tmp.
    for attempt in range(8):
        try:
            result.rename(destination)
            break
        except PermissionError as error:
            # Windows indexers/virus scanners can briefly hold a completed directory.
            # Never fall back to copying/deleting, overwrite a destination, or hide ACL errors.
            if getattr(error, "winerror", None) not in (5, 32, 33) or attempt == 7 or destination.exists():
                raise
            time.sleep(min(.05 * (attempt + 1), .25))
    return destination
