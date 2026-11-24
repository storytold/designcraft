"""SQLite transactions protect revisions and queue transitions, including simultaneous requests."""

import json
import sqlite3
from contextlib import contextmanager
from datetime import UTC, datetime
from pathlib import Path
from uuid import UUID, uuid4

from fastapi import HTTPException


def now():
    return datetime.now(UTC).isoformat()


def identifier(value):
    return UUID(str(value)).hex


class Store:
    def __init__(self, root: Path, limit=2048):
        self.root = root.resolve()
        self.limit = limit

    @contextmanager
    def transaction(self):
        connection = sqlite3.connect(self.root / "editorial.sqlite3", timeout=15)
        connection.row_factory = sqlite3.Row
        try:
            with connection:
                connection.execute("BEGIN IMMEDIATE")
                yield connection
        finally:
            connection.close()

    def start(self):
        self.root.mkdir(parents=True, exist_ok=True)
        with self.transaction() as db:
            db.execute(
                "CREATE TABLE IF NOT EXISTS resources (id TEXT PRIMARY KEY, project TEXT, "
                "kind TEXT, version INTEGER, created TEXT, updated TEXT, data TEXT)"
            )
            db.execute("CREATE INDEX IF NOT EXISTS resource_project ON resources(project,kind)")
            db.execute(
                "CREATE TABLE IF NOT EXISTS events (sequence INTEGER PRIMARY KEY "
                "AUTOINCREMENT, resource TEXT, type TEXT, at TEXT, data TEXT)"
            )

    def decode(self, row):
        return dict(
            id=row["id"],
            project_id=row["project"],
            kind=row["kind"],
            version=row["version"],
            created_at=row["created"],
            updated_at=row["updated"],
            data=json.loads(row["data"]),
        )

    def get(self, db, resource_id, kind=None, project=None):
        row = db.execute(
            "SELECT * FROM resources WHERE id=?", (identifier(resource_id),)
        ).fetchone()
        if (
            row is None
            or (kind and row["kind"] != kind)
            or (project and row["project"] != identifier(project))
        ):
            raise HTTPException(404, "Resource not found")
        return self.decode(row)

    def create(self, db, project, kind, data, resource_id=None):
        if db.execute("SELECT count(*) FROM resources").fetchone()[0] >= self.limit:
            raise HTTPException(429, "Resource storage limit reached")
        key = resource_id or uuid4().hex
        timestamp = now()
        db.execute(
            "INSERT INTO resources VALUES (?,?,?,?,?,?,?)",
            (
                key,
                identifier(project or key),
                kind,
                1,
                timestamp,
                timestamp,
                json.dumps(data, ensure_ascii=False),
            ),
        )
        self.event(db, key, "created", {"kind": kind})
        return self.get(db, key)

    def update(self, db, resource, data, expected=None, event="updated"):
        if expected is not None and resource["version"] != expected:
            raise HTTPException(
                409, {"code": "version_conflict", "current_version": resource["version"]}
            )
        db.execute(
            "UPDATE resources SET data=?,version=version+1,updated=? WHERE id=?",
            (json.dumps(data, ensure_ascii=False), now(), resource["id"]),
        )
        self.event(db, resource["id"], event, {"status": data.get("status")})
        return self.get(db, resource["id"])

    def event(self, db, resource_id, kind, data):
        db.execute(
            "INSERT INTO events(resource,type,at,data) VALUES(?,?,?,?)",
            (resource_id, kind, now(), json.dumps(data)),
        )

    def list(self, db, project, kind, limit, offset):
        args = (identifier(project), kind)
        total = db.execute(
            "SELECT count(*) FROM resources WHERE project=? AND kind=?", args
        ).fetchone()[0]
        rows = db.execute(
            "SELECT * FROM resources WHERE project=? AND kind=? ORDER BY created DESC "
            "LIMIT ? OFFSET ?",
            (*args, limit, offset),
        ).fetchall()
        return dict(
            items=[self.decode(row) for row in rows], total=total, limit=limit, offset=offset
        )

    def path(self, *parts):
        candidate = self.root.joinpath(*parts).resolve()
        if not candidate.is_relative_to(self.root) or candidate == self.root:
            raise ValueError("Storage path escapes configured root")
        return candidate
