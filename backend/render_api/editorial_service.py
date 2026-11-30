"""Durable analysis/edit queues and immutable job snapshots for a single API instance."""

import hashlib
import json
import logging
import mimetypes
import threading
from uuid import UUID
from zipfile import ZIP_DEFLATED, ZipFile

from fastapi import HTTPException

from .editorial_engine import NativeEngine, digest, write_json
from .editorial_models import PolicyInput
from .editorial_store import Store

LOGGER = logging.getLogger(__name__)
ACTIVE = {"queued", "running", "cancelling"}


def payload(value):
    if hasattr(value, "model_dump"):
        value = value.model_dump()
    if isinstance(value, UUID):
        return value.hex
    if isinstance(value, dict):
        return {k: payload(v) for k, v in value.items()}
    if isinstance(value, list):
        return [payload(v) for v in value]
    return value


class EditorialService:
    def __init__(self, settings, engine=None, planner=None):
        self.settings = settings
        self.store = Store(settings.data_dir / "editorial", settings.max_resources)
        self.engine = engine or NativeEngine(settings)
        self.planner = planner
        self.condition = threading.Condition()
        self.stopping = False
        self.active = {}
        self.threads = []

    def start(self):
        self.store.start()
        with self.store.transaction() as db:
            rows = db.execute(
                "SELECT * FROM resources WHERE kind IN ('analysis','edit-job')"
            ).fetchall()
            for row in rows:
                resource = self.store.decode(row)
                data = resource["data"]
                if data["status"] not in {"running", "cancelling"}:
                    continue
                data["status"] = "failed"
                data["error"] = "API restarted during execution; submit a new attempt explicitly"
                if resource["kind"] == "edit-job" and data["attempts"]:
                    data["attempts"][-1].update(status="failed", error=data["error"])
                self.store.update(db, resource, data, event="interrupted")
        for i in range(self.settings.workers):
            thread = threading.Thread(target=self.worker, name=f"editorial-{i}", daemon=True)
            thread.start()
            self.threads.append(thread)

    def stop(self):
        with self.condition:
            self.stopping = True
            for event in self.active.values():
                event.set()
            self.condition.notify_all()
        for thread in self.threads:
            thread.join(timeout=10)
        if any(thread.is_alive() for thread in self.threads):
            raise RuntimeError("Editorial worker did not stop")

    def notify(self):
        with self.condition:
            self.condition.notify_all()

    def capacity(self, db):
        count = 0
        for row in db.execute("SELECT data FROM resources WHERE kind IN ('analysis','edit-job')"):
            if json.loads(row[0])["status"] in ACTIVE:
                count += 1
        if self.stopping or count >= self.settings.max_jobs:
            raise HTTPException(429, "Editorial queue capacity reached")

    def asset(self, db, asset_id, project, kinds=None):
        asset = self.store.get(db, asset_id, "asset", project)
        if kinds and asset["data"]["type"] not in kinds:
            raise HTTPException(422, "Asset has the wrong type for this operation")
        return asset

    def asset_path(self, asset):
        path = self.store.path("assets", asset["id"], asset["data"]["entry"])
        if not path.is_file() or digest(path) != asset["data"]["sha256"]:
            raise RuntimeError("Source asset is missing or changed since its snapshot")
        return path

    def project_fonts(self, db, project):
        rows = db.execute(
            "SELECT * FROM resources WHERE project=? AND kind='asset' ORDER BY created,id",
            (str(project).replace("-", ""),),
        ).fetchall()
        fonts = [
            self.store.decode(row) for row in rows if json.loads(row["data"])["type"] == "font"
        ]
        count = sum(len(a["data"].get("font_files", [])) or 1 for a in fonts)
        if count > 128:
            raise HTTPException(422, "Project-wide fonts exceed 128 files; remove unused fonts")
        return fonts

    def policy(self, db, project):
        items = self.store.list(db, project, "policy", 1, 0)["items"]
        if items:
            return items[0]
        text = ""
        path = self.settings.policy_path
        if path and path.is_file():
            with path.open("rb") as stream:
                data = stream.read(262_145)
            if len(data) > 262_144:
                raise HTTPException(422, "User policy exceeds 256 KiB")
            try:
                text = data.decode("utf-8-sig")
                PolicyInput(expected_version=0, text=text)
            except (UnicodeError, ValueError) as error:
                raise HTTPException(422, "Invalid user-authored policy file") from error
        return {
            "id": "",
            "version": 0,
            "data": {
                "text": text,
                "rules": [
                    s.strip()
                    for s in text.splitlines()
                    if s.strip() and not s.lstrip().startswith("#")
                ],
                "page_exceptions": {},
                "origin": "user_authored_file" if text else "no_user_policy",
                "sha256": hashlib.sha256(text.encode()).hexdigest(),
            },
        }

    def validate_plan(self, data, plan):
        snapshot = data["snapshot"]
        articles = {a["id"]: a["data"] for a in snapshot["articles"]}
        expected = {
            (key, field, None)
            for key, a in articles.items()
            for field in ("title", "subtitle", "body", "reporter")
            if a.get(field)
        }
        decisions = {p["article_id"]: set(p["asset_ids"]) for p in snapshot["request"]["photos"]}
        expected_photos = {(key, photo) for key, photos in decisions.items() for photo in photos}
        for key, a in articles.items():
            expected |= {
                (key, "caption", photo["asset_id"])
                for photo in a["photos"]
                if photo["asset_id"] in decisions[key] and photo["caption"]
            }
        actual = [
            (p.article_id.hex, p.field, p.photo_asset_id.hex if p.photo_asset_id else None)
            for p in plan.text
        ]
        if len(set(actual)) != len(actual) or set(actual) != expected:
            raise HTTPException(
                422, "Plan must place each complete source field/caption exactly once"
            )
        photos = [(p.article_id.hex, p.asset_id.hex) for p in plan.photos]
        if len(set(photos)) != len(photos) or set(photos) != expected_photos:
            raise HTTPException(422, "Photo placements must exactly match the photo checklist")
        if len({p.field for p in plan.identity}) != len(plan.identity):
            raise HTTPException(422, "Duplicate publication identity placement")

    def submit_plan(self, db, resource, plan):
        data = resource["data"]
        if data["status"] != "awaiting_plan" or len(data["attempts"]) >= 5:
            raise HTTPException(
                409, "Job is not awaiting a plan or its five attempts are exhausted"
            )
        self.validate_plan(data, plan)
        self.capacity(db)
        data["attempts"].append(
            {
                "number": len(data["attempts"]) + 1,
                "status": "queued",
                "base_attempt": data.get("base_attempt"),
                "plan": payload(plan),
                "files": [],
                "error": None,
                "review": None,
            }
        )
        data["status"] = "queued"
        result = self.store.update(db, resource, data, plan.expected_version, "plan_submitted")
        return result

    def claim(self):
        with self.store.transaction() as db:
            for row in db.execute(
                "SELECT * FROM resources WHERE kind IN ('analysis','edit-job') ORDER BY created"
            ):
                resource = self.store.decode(row)
                data = resource["data"]
                if data["status"] != "queued":
                    continue
                data["status"] = "running"
                if resource["kind"] == "edit-job":
                    data["attempts"][-1]["status"] = "running"
                resource = self.store.update(db, resource, data, event="started")
                event = threading.Event()
                self.active[resource["id"]] = event
                return resource, event
        return None

    def work_path(self, resource, attempt=None):
        parts = ["work", resource["id"]]
        if attempt:
            parts.append(f"attempt-{attempt:03}")
        return self.store.path(*parts)

    def manifest(self, resource, work):
        files = []
        total = 0
        for path in sorted(work.iterdir()):
            if path.is_symlink() or not path.is_file():
                continue
            total += path.stat().st_size
            if (
                total > self.settings.max_output_bytes
                or len(files) >= self.settings.max_output_files
            ):
                raise RuntimeError("Output file quota exceeded")
            url = f"/api/resources/{resource['id']}/files/{path.name}"
            if resource["kind"] == "edit-job":
                url += f"?attempt={len(resource['data']['attempts'])}"
            files.append(
                {
                    "name": path.name,
                    "size": path.stat().st_size,
                    "sha256": digest(path),
                    "download_url": url,
                }
            )
        return files

    def worker(self):
        while True:
            with self.condition:
                while not self.stopping:
                    claimed = self.claim()
                    if claimed:
                        break
                    self.condition.wait()
                else:
                    return
            resource, event = claimed
            try:
                self.execute(resource, event)
            except Exception:
                LOGGER.exception("Unexpected editorial worker failure")
                with self.store.transaction() as db:
                    current = self.store.get(db, resource["id"])
                    data = current["data"]
                    data.update(status="failed", error="Internal worker failure")
                    self.store.update(db, current, data, event="failed")
            finally:
                with self.condition:
                    self.active.pop(resource["id"], None)

    def execute(self, resource, cancel):
        data = resource["data"]
        attempt = data["attempts"][-1] if resource["kind"] == "edit-job" else None
        work = self.work_path(resource, attempt["number"] if attempt else None)
        work.mkdir(parents=True, exist_ok=True)
        records, error, result = [], None, None
        try:
            if attempt:
                if attempt["base_attempt"]:
                    base = data["attempts"][attempt["base_attempt"] - 1]
                    input_path = self.work_path(resource, base["number"]) / "layout.idml"
                else:
                    input_path = self.asset_path(data["snapshot"]["template_asset"])
                result = self.engine.edit(
                    {**data, "job_id": resource["id"]},
                    {**attempt, "input_path": str(input_path)},
                    self.asset_path,
                    work,
                    cancel,
                    records,
                )
            else:
                result = self.engine.analyze(
                    data["snapshot"], self.asset_path, work, cancel, records
                )
                write_json(work / "result.json", result)
        except Exception as exception:
            error = str(exception)[:4096]
        finally:
            write_json(work / "execution.json", records)
            (work / "log.md").write_text(
                "# Execution record\n\n"
                + json.dumps(records, ensure_ascii=False, indent=2)
                + f"\n\nResult: {error or 'succeeded'}\n"
                + "PDF visual review: not performed by worker.\n",
                encoding="utf-8",
            )
        status = "cancelled" if cancel.is_set() else "failed" if error else "succeeded"
        files = self.manifest(resource, work)
        with self.store.transaction() as db:
            current = self.store.get(db, resource["id"])
            data = current["data"]
            if data["status"] == "cancelling":
                status = "cancelled"
            data.update(status=status, error=error)
            if attempt:
                data["attempts"][-1].update(status=status, error=error, qa=result, files=files)
            else:
                data.update(result=result, files=files)
            self.store.update(db, current, data, event=status)

    def cancel(self, resource_id):
        # Same lock order as claiming: condition then SQLite transaction.
        with self.condition, self.store.transaction() as db:
            resource = self.store.get(db, resource_id)
            if resource["kind"] not in {"analysis", "edit-job"}:
                raise HTTPException(409, "Only jobs can be cancelled")
            data = resource["data"]
            if data["status"] in {
                "queued",
                "awaiting_plan",
                "awaiting_input",
                "running",
                "cancelling",
            }:
                data["status"] = "cancelling" if resource["id"] in self.active else "cancelled"
                if resource["id"] in self.active:
                    self.active[resource["id"]].set()
                elif (
                    resource["kind"] == "edit-job"
                    and data["attempts"]
                    and data["attempts"][-1]["status"] == "queued"
                ):
                    data["attempts"][-1]["status"] = "cancelled"
                resource = self.store.update(db, resource, data, event="cancel_requested")
            return resource

    def file(self, resource_id, filename, attempt=None):
        with self.store.transaction() as db:
            resource = self.store.get(db, resource_id)
        data = resource["data"]
        if resource["kind"] == "edit-job":
            number = attempt or data.get("accepted_attempt") or len(data["attempts"])
            if not 1 <= number <= len(data["attempts"]):
                raise HTTPException(404, "Attempt not found")
            files = data["attempts"][number - 1]["files"]
            work = self.work_path(resource, number)
        elif resource["kind"] == "analysis":
            files, work = data["files"], self.work_path(resource)
        else:
            raise HTTPException(404, "No job files")
        entry = next((f for f in files if f["name"] == filename), None)
        if not entry:
            raise HTTPException(404, "Output file not found")
        path = work / filename
        if not path.is_file() or path.is_symlink() or digest(path) != entry["sha256"]:
            raise HTTPException(409, "Output file is missing or changed")
        return path, mimetypes.guess_type(filename)[0] or "application/octet-stream"

    def publish(self, resource, attempt, acceptance):
        work = self.work_path(resource, attempt["number"])
        directory = self.final_path(resource["id"]).parent
        directory.mkdir(parents=True, exist_ok=True)
        output = directory / "final.zip"
        temporary = directory / "final.zip.tmp"
        with ZipFile(temporary, "w", ZIP_DEFLATED) as archive:
            for entry in attempt["files"]:
                name = entry["name"]
                if name in {
                    "layout.idml",
                    "layout.pdf",
                    "layout.png",
                    "qa.json",
                    "preflight.json",
                    "log.md",
                } or name.startswith("pdf-page-"):
                    path = work / name
                    if not path.is_file() or path.is_symlink() or digest(path) != entry["sha256"]:
                        raise HTTPException(409, "Output changed before publication")
                    archive.write(path, name)
            archive.writestr("review.json", json.dumps(attempt["review"], ensure_ascii=False))
            archive.writestr(
                "snapshot.json", json.dumps(resource["data"]["snapshot"], ensure_ascii=False)
            )
            archive.writestr(
                "manifest.json",
                json.dumps(
                    {
                        "job_id": resource["id"],
                        "accepted_attempt": attempt["number"],
                        "total_attempts": len(resource["data"]["attempts"]),
                        "attempts": [
                            {"number": a["number"], "status": a["status"], "error": a.get("error")}
                            for a in resource["data"]["attempts"]
                        ],
                        "acceptance": acceptance,
                    },
                    ensure_ascii=False,
                ),
            )
            review = attempt["review"]
            remaining = [item for item in review["items"] if item["verdict"] != "pass"]
            summary = [
                "# 편집 검수 기록",
                "",
                f"- 전체 시도: {len(resource['data']['attempts'])}회",
                f"- 채택한 시도: {attempt['number']}",
                f"- PDF 직접 확인 기록: {review['pdf_visually_reviewed']}",
                f"- 채택 이유: {acceptance.get('reason') or '사용자가 검토한 결과를 선택함'}",
                "",
                "## 기술 검사",
                "",
                "기술 검사 수치와 편집 품질 판정은 별도입니다. "
                "자세한 결과는 qa.json과 preflight.json을 확인하세요.",
                "",
                "## 남은 문제·미측정",
                "",
            ]
            summary += [
                f"- {item['key']}: {item['verdict']} — {item['evidence']}" for item in remaining
            ]
            if not remaining:
                summary.append(
                    "수동 검수에서 미해결로 기록한 항목이 없습니다. "
                    "기술 경고는 qa.json을 확인하세요."
                )
            summary += ["", "## 검수 메모", "", review.get("notes") or "별도 메모 없음", ""]
            archive.writestr("검수결과.md", "\n".join(summary))
        temporary.replace(output)
        return {
            "sha256": digest(output),
            "size": output.stat().st_size,
            "download_url": f"/api/edit-jobs/{resource['id']}/final",
        }

    def final_path(self, resource_id):
        key = UUID(str(resource_id)).hex
        root = self.settings.final_dir or self.store.path("finals")
        path = (root / key / "final.zip").resolve()
        if not path.is_relative_to(root.resolve()):
            raise ValueError("Final path escapes configured storage")
        return path
