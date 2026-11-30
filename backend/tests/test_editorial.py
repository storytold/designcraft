"""Synthetic inputs only: no newspaper PDFs, external fonts or licensed photos."""

import json
import os
import shutil
import struct
import subprocess
import time
import zlib
from contextlib import contextmanager
from dataclasses import replace
from io import BytesIO
from pathlib import Path
from zipfile import ZipFile

import pytest
from fastapi.testclient import TestClient

from render_api.app import create_app
from render_api.config import Settings
from render_api.editorial_models import PolicyInput
from render_api.editorial_service import EditorialService
from render_api.editorial_store import Store

ROOT = Path(__file__).resolve().parents[2]


def result(response, status=200):
    assert response.status_code == status, response.text
    return response.json()


def resource(client, key):
    return result(client.get(f"/api/resources/{key}"))


def wait(client, key):
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline:
        current = resource(client, key)
        if current["data"]["status"] not in {"queued", "running", "cancelling"}:
            return current
        time.sleep(0.02)
    pytest.fail("Editorial job timed out")


def png():
    def chunk(kind, data):
        return (
            struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
        )

    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", 96, 48, 8, 2, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress((b"\0" + b"\x32\x99\xcc" * 96) * 48))
        + chunk(b"IEND", b"")
    )


def test_nas_import_registers_original_photo_once(api, monkeypatch):
    monkeypatch.setenv("OKINEWS_NAS_ACCOUNT", "sample-account")
    monkeypatch.setenv("OKINEWS_NAS_PASSWORD", "sample-password")

    def list_photos(self, folder, offset, limit, *, subfolder=""):
        assert (folder, offset, limit) == ("1867호", 0, 100)
        if subfolder == "":
            return {"names": [], "folders": ["마을"], "next_offset": None}
        assert subfolder == "마을/행사"
        return {"names": ["마을 사진.png"], "folders": [], "next_offset": None}

    def download(self, folder, name, stream, max_bytes, *, subfolder=""):
        assert (folder, name, subfolder) == ("1867호", "마을 사진.png", "마을/행사")
        original = png()
        assert max_bytes > len(original)
        stream.write(original)
        stream.seek(0)

    monkeypatch.setattr("render_api.photo_nas.PhotoNas.list_photos", list_photos)
    monkeypatch.setattr("render_api.photo_nas.PhotoNas.download", download)

    with api(token="synthetic-token") as (client, _):
        headers = {"Authorization": "Bearer synthetic-token"}
        project = result(
            client.post("/api/projects", headers=headers, json={"name": "가상 신문"}), 201
        )
        base = f"/api/projects/{project['id']}"
        endpoint = base + "/imports/nas/photos"
        folder = {"folder": "1867호"}
        assert client.get(endpoint, params=folder).status_code == 401
        invalid_path = client.get(endpoint, headers=headers, params={"folder": "../1867호"})
        assert invalid_path.status_code == 422
        root = result(client.get(endpoint, headers=headers, params=folder))
        assert root == {"names": [], "folders": ["마을"], "next_offset": None}
        nested = {**folder, "subfolder": "마을/행사"}
        listing = result(client.get(endpoint, headers=headers, params=nested))
        assert listing == {"names": ["마을 사진.png"], "folders": [], "next_offset": None}
        invalid_nested = {**folder, "subfolder": "마을/../..", "name": "마을 사진.png"}
        assert client.post(endpoint, headers=headers, params=invalid_nested).status_code == 422
        params = {**nested, "name": listing["names"][0]}
        first = result(client.post(endpoint, headers=headers, params=params), 201)
        second = result(client.post(endpoint, headers=headers, params=params), 201)
        assert first["id"] == second["id"]
        assert first["data"]["original_name"] == "마을 사진.png"
        original = client.get(f"/api/assets/{first['id']}/download", headers=headers)
        assert original.status_code == 200
        assert original.content == png()
        article = {"title": "원고", "body": "본문", "photos": [{"asset_id": first["id"]}]}
        saved = result(client.post(base + "/articles", headers=headers, json=article), 201)
        assert saved["data"]["photos"][0]["asset_id"].replace("-", "") == first["id"]


def setup_job(client, template_bytes=b"PK synthetic", with_photo=True, ad_slots=None):
    project = result(client.post("/api/projects", json={"name": "Synthetic newspaper"}), 201)["id"]
    base = f"/api/projects/{project}"
    asset = result(
        client.post(
            base + "/assets",
            data={"type": "template"},
            files={"file": ("blank.idml", template_bytes)},
        ),
        201,
    )["id"]
    photo = result(
        client.post(base + "/assets", data={"type": "photo"}, files={"file": ("photo.png", png())}),
        201,
    )["id"]
    article_data = {
        "title": "Synthetic headline",
        "subtitle": "Subtitle here",
        "body": "A complete body paragraph. " * 12,
        "reporter": "Reporter Name",
        "photos": [{"asset_id": photo, "caption": "Synthetic caption"}] if with_photo else [],
    }
    article = result(client.post(base + "/articles", json=article_data), 201)["id"]
    policy = result(
        client.put(
            base + "/policy",
            json={
                "expected_version": 0,
                "text": "# user-authored\nPreserve image aspect ratio.\nNo vertical separators.",
            },
        )
    )
    template = result(
        client.post(
            base + "/templates",
            json={
                "name": "Blank",
                "asset_id": asset,
                "ad_slots": ad_slots or {},
                "replaceable_names": ["old-header"],
            },
        ),
        201,
    )["id"]
    request = {
        "template_id": template,
        "article_ids": [article],
        "issue": 1900,
        "printed_page": 23,
        "section": "Education",
        "publication_date": "2026-11-23",
        "ads_reviewed": True,
        "ads": {key: False for key in ad_slots or {}},
        "photos": [
            {
                "article_id": article,
                "decision": "use" if with_photo else "omit",
                "asset_ids": [photo] if with_photo else [],
                "reason": "Text-only",
            }
        ],
    }
    job = result(client.post(base + "/edit-jobs", json=request), 201)
    fields = [("title", 100, 40), ("subtitle", 145, 25), ("body", 180, 160), ("reporter", 350, 25)]
    plan = {
        "expected_version": job["version"],
        "text": [
            {
                "article_id": article,
                "field": field,
                "frames": [{"x": 36, "y": y, "width": 540, "height": height}],
            }
            for field, y, height in fields
        ],
    }
    if with_photo:
        plan["photos"] = [
            {
                "article_id": article,
                "asset_id": photo,
                "rect": {"x": 36, "y": 400, "width": 540, "height": 200},
            }
        ]
        plan["text"].append(
            {
                "article_id": article,
                "field": "caption",
                "photo_asset_id": photo,
                "frames": [{"x": 36, "y": 610, "width": 540, "height": 25}],
            }
        )
    plan["identity"] = [
        {"field": field, "rect": {"x": 36 + 135 * i, "y": 30, "width": 130, "height": 35}}
        for i, field in enumerate(("issue", "printed_page", "section", "publication_date"))
    ]
    return dict(
        project=project,
        article=article,
        article_data=article_data,
        photo=photo,
        job=job,
        plan=plan,
        request=request,
        policy=policy,
    )


def review_body(job, verdict="pass"):
    qa = job["data"]["attempts"][0]["qa"]
    keys = qa["required_review_keys"] + [p["key"] for p in qa["policy"]]
    return {
        "expected_version": job["version"],
        "pdf_visually_reviewed": True,
        "items": [
            {"key": key, "verdict": verdict, "evidence": "Synthetic test review evidence"}
            for key in keys
        ],
    }


def test_snapshots_policy_photos_versions_and_adapter(api):
    with api() as (client, _):
        ctx = setup_job(client)
        key, job = ctx["job"]["id"], ctx["job"]
        assert job["data"]["status"] == "awaiting_plan"
        assert client.post(f"/api/edit-jobs/{key}/request-plan").status_code == 503
        assert not client.get("/api/capabilities").json()["model"]["configured"]
        updated = result(
            client.put(
                f"/api/articles/{ctx['article']}",
                json={**ctx["article_data"], "body": "Changed later", "expected_version": 1},
            )
        )
        assert updated["version"] == 2
        assert (
            client.put(
                f"/api/articles/{ctx['article']}",
                json={**ctx["article_data"], "expected_version": 1},
            ).status_code
            == 409
        )
        snapshot = client.get(f"/api/edit-jobs/{key}/context").json()["job"]["data"]["snapshot"]
        assert snapshot["articles"][0]["data"]["body"] == ctx["article_data"]["body"]
        assert snapshot["policy"]["data"]["rules"] == [
            "Preserve image aspect ratio.",
            "No vertical separators.",
        ]
        assert snapshot["request"]["section"] == "Education"
        assert client.delete(f"/api/resources/{ctx['photo']}").status_code == 409
        events = client.get(f"/api/resources/{key}/events").json()
        assert (
            events
            and client.get(f"/api/resources/{key}/events?after={events[-1]['sequence']}").json()
            == []
        )


@pytest.mark.parametrize(
    "mutation", ["missing_body", "duplicate", "foreign_article", "shell", "wrong_photo", "nan"]
)
def test_untrusted_plans_rejected(api, mutation):
    with api() as (client, _):
        ctx = setup_job(client)
        plan = ctx["plan"]
        if mutation == "missing_body":
            plan["text"] = [p for p in plan["text"] if p["field"] != "body"]
        elif mutation == "duplicate":
            plan["text"].append(plan["text"][0])
        elif mutation == "foreign_article":
            plan["text"][0]["article_id"] = ctx["photo"]
        elif mutation == "shell":
            plan["command"] = "arbitrary shell"
        elif mutation == "wrong_photo":
            plan["photos"][0]["asset_id"] = ctx["article"]
        else:
            plan["text"][0]["frames"][0]["width"] = -1
        assert client.post(f"/api/edit-jobs/{ctx['job']['id']}/plan", json=plan).status_code == 422
        assert resource(client, ctx["job"]["id"])["data"]["attempts"] == []


def test_photo_and_ad_checklists_cannot_be_implicit(api):
    with api() as (client, _):
        ctx = setup_job(
            client,
            ad_slots={
                "a": {"x": 0, "y": 650, "width": 300, "height": 100},
                "b": {"x": 310, "y": 650, "width": 300, "height": 100},
                "c": {"x": 0, "y": 755, "width": 600, "height": 25},
            },
        )
        url = f"/api/projects/{ctx['project']}/edit-jobs"
        for change in (
            {"photos": []},
            {"ads_reviewed": False},
            {"ads": {"a": True}},
            {"photos": [{"article_id": ctx["article"], "decision": "omit", "reason": ""}]},
        ):
            assert client.post(url, json={**ctx["request"], **change}).status_code == 422
        assert resource(client, ctx["job"]["id"])["data"]["snapshot"]["request"]["ads"] == {
            "a": False,
            "b": False,
            "c": False,
        }


def test_project_isolation_policy_history_and_auth(api):
    with api(token="secret") as (client, _):
        assert client.post("/api/projects", json={"name": "x"}).status_code == 401
        assert client.get("/api/capabilities").status_code == 401
        client.headers["Authorization"] = "Bearer secret"
        ctx = setup_job(client, with_photo=False)
        second = result(client.post("/api/projects", json={"name": "Other"}), 201)["id"]
        assert (
            client.post(
                f"/api/projects/{second}/templates",
                json={"name": "Foreign", "asset_id": ctx["photo"]},
            ).status_code
            == 404
        )
        url = f"/api/projects/{ctx['project']}/policy"
        assert client.put(url, json={"text": "stale", "expected_version": 0}).status_code == 409
        changed = result(client.put(url, json={"text": "User new rule", "expected_version": 1}))
        assert changed["version"] == 2
        history = client.get(
            f"/api/projects/{ctx['project']}/resources?kind=policy-revision"
        ).json()
        assert history["total"] == 2
        assert resource(client, ctx["job"]["id"])["data"]["snapshot"]["policy"]["version"] == 1


def test_policy_limits():
    with pytest.raises(ValueError):
        PolicyInput(expected_version=0, text="x\n" * 513)
    with pytest.raises(ValueError):
        PolicyInput(expected_version=0, text="x" * 4097)


@pytest.fixture
def native(tmp_path):
    suffix = ".exe" if os.name == "nt" else ""
    candidates = [ROOT / "target" / folder for folder in ("debug", "release")]
    folder = next(
        (
            p
            for p in candidates
            if (p / ("designcraft-cli" + suffix)).is_file()
            and (p / ("idml-render" + suffix)).is_file()
        ),
        None,
    )
    cli = (
        Path(os.environ["DESIGNCRAFT_CLI_BIN"])
        if os.getenv("DESIGNCRAFT_CLI_BIN")
        else folder / ("designcraft-cli" + suffix)
        if folder
        else None
    )
    renderer = (
        Path(os.environ["IDML_RENDER_BIN"])
        if os.getenv("IDML_RENDER_BIN")
        else folder / ("idml-render" + suffix)
        if folder
        else None
    )
    if (
        not cli
        or not renderer
        or not cli.is_file()
        or not renderer.is_file()
        or not shutil.which("pdftoppm")
    ):
        pytest.skip("Build designcraft-cli/idml-render and install pdftoppm for native integration")
    settings = Settings(
        renderer=renderer,
        cli=cli,
        data_dir=tmp_path / "api",
    )
    script = tmp_path / "blank.json"
    script.write_text(
        json.dumps(
            [{"command": "file.new", "params": {"width": 612, "height": 792, "facingPages": False}}]
        ),
        encoding="utf-8",
    )
    path = tmp_path / "blank.idml"
    subprocess.run(
        [str(settings.cli), "script", str(script), "--export", str(path)],
        check=True,
        capture_output=True,
        timeout=30,
    )

    @contextmanager
    def launch(**kwargs):
        with TestClient(create_app(replace(settings, **kwargs))) as client:
            yield client, path.read_bytes(), settings

    return launch


def test_native_edit_revision_pdf_review_accept_and_analysis(native):
    with native() as (client, blank, _):
        ctx = setup_job(client, blank)
        key = ctx["job"]["id"]
        result(client.post(f"/api/edit-jobs/{key}/plan", json=ctx["plan"]), 202)
        job = wait(client, key)
        assert job["data"]["status"] == "succeeded", job
        first = job["data"]["attempts"][0]
        assert first["qa"]["source_text_preserved"]
        assert first["qa"]["pdf_preview_generated"] and not first["qa"]["pdf_visually_reviewed"]
        assert not first["qa"]["overset_stories"]
        old_pdf = next(f for f in first["files"] if f["name"] == "layout.pdf")
        assert client.get(old_pdf["download_url"]).content.startswith(b"%PDF")
        assert (
            client.post(
                f"/api/edit-jobs/{key}/accept",
                json={
                    "expected_version": job["version"],
                    "attempt": 1,
                    "acknowledge_remaining_issues": True,
                    "reason": "The synthetic photo intentionally has low pixel resolution.",
                },
            ).status_code
            == 409
        )
        job = result(client.put(f"/api/edit-jobs/{key}/attempts/1/review", json=review_body(job)))
        job = result(
            client.post(
                f"/api/edit-jobs/{key}/revisions",
                json={
                    "expected_version": job["version"],
                    "base_attempt": 1,
                    "request": "Move headline down",
                },
            )
        )
        plan = ctx["plan"]
        plan["expected_version"] = job["version"]
        plan["text"][0]["frames"][0]["y"] += 5
        result(client.post(f"/api/edit-jobs/{key}/plan", json=plan), 202)
        job = wait(client, key)
        assert job["data"]["status"] == "succeeded", job
        assert job["data"]["attempts"][1]["base_attempt"] == 1
        # Old manifest URLs remain pinned to their own attempt.
        assert client.get(old_pdf["download_url"]).content.startswith(b"%PDF")
        job = result(
            client.post(
                f"/api/edit-jobs/{key}/accept",
                json={
                    "expected_version": job["version"],
                    "attempt": 1,
                    "acknowledge_remaining_issues": True,
                    "reason": "The synthetic photo intentionally has low pixel resolution.",
                },
            )
        )
        assert job["data"]["accepted_attempt"] == 1
        archive = client.get(job["data"]["final"]["download_url"])
        with ZipFile(BytesIO(archive.content)) as bundle:
            assert {
                "layout.idml",
                "layout.pdf",
                "layout.png",
                "snapshot.json",
                "review.json",
                "manifest.json",
                "검수결과.md",
            } <= set(bundle.namelist())
            manifest = json.loads(bundle.read("manifest.json"))
            assert manifest["accepted_attempt"] == 1
            assert manifest["total_attempts"] == 2
            assert manifest["acceptance"]["acknowledge_remaining_issues"] is True
        asset = result(
            client.post(
                f"/api/projects/{ctx['project']}/assets",
                data={"type": "source"},
                files={"file": ("source.idml", blank)},
            ),
            201,
        )
        analysis = result(
            client.post(
                f"/api/projects/{ctx['project']}/analyses",
                json={"sources": [{"asset_id": asset["id"], "issue": 1867}]},
            ),
            202,
        )
        analyzed = wait(client, analysis["id"])
        assert analyzed["data"]["status"] == "succeeded", analyzed
        structure = next(f for f in analyzed["data"]["files"] if f["name"].startswith("structure-"))
        evidence = client.get(structure["download_url"]).json()
        assert "article_graph" in evidence
        extraction = result(
            client.post(
                f"/api/projects/{ctx['project']}/templates/extract",
                json={"source_asset_id": asset["id"], "page_index": 0, "printed_page": 23},
            ),
            202,
        )
        extraction = wait(client, extraction["id"])
        assert extraction["data"]["status"] == "succeeded", extraction
        imported = result(
            client.post(
                f"/api/projects/{ctx['project']}/assets/from-analysis",
                json={"analysis_id": extraction["id"], "filename": "template.idml"},
            ),
            201,
        )
        assert imported["data"]["source_analysis_id"] == extraction["id"]


def test_native_failed_attempt_preserved_and_reserved_ads(native):
    with native() as (client, blank, _):
        ctx = setup_job(
            client, blank, ad_slots={"full": {"x": 0, "y": 0, "width": 612, "height": 792}}
        )
        # New job pins a present full-page ad; article placement must fail before edit export.
        request = {**ctx["request"], "ads": {"full": True}}
        job = result(client.post(f"/api/projects/{ctx['project']}/edit-jobs", json=request), 201)
        plan = {**ctx["plan"], "expected_version": job["version"]}
        result(client.post(f"/api/edit-jobs/{job['id']}/plan", json=plan), 202)
        failed = wait(client, job["id"])
        assert failed["data"]["status"] == "failed"
        assert "reserved ad slot" in failed["data"]["error"]
        assert any(f["name"] == "log.md" for f in failed["data"]["attempts"][0]["files"])
        assert (
            client.post(
                f"/api/edit-jobs/{job['id']}/accept",
                json={"expected_version": failed["version"], "attempt": 1},
            ).status_code
            == 409
        )

        for number in range(2, 6):
            revised = result(
                client.post(
                    f"/api/edit-jobs/{job['id']}/revisions",
                    json={
                        "expected_version": failed["version"],
                        "request": "Retry from the template",
                    },
                )
            )
            plan["expected_version"] = revised["version"]
            result(client.post(f"/api/edit-jobs/{job['id']}/plan", json=plan), 202)
            failed = wait(client, job["id"])
            assert len(failed["data"]["attempts"]) == number
        assert (
            client.post(
                f"/api/edit-jobs/{job['id']}/revisions",
                json={"expected_version": failed["version"], "request": "Sixth attempt"},
            ).status_code
            == 409
        )


def test_user_authored_file_is_snapshot_input_not_modified(api, tmp_path):
    policy = tmp_path / "rules.txt"
    policy.write_text("# User text\nPreserve photos.\n", encoding="utf-8")
    with api(policy_path=policy) as (client, _):
        project = result(client.post("/api/projects", json={"name": "Paper"}), 201)["id"]
        current = client.get(f"/api/projects/{project}/policy").json()
        assert current["data"]["rules"] == ["Preserve photos."]
        assert current["data"]["origin"] == "user_authored_file"
        assert policy.read_text(encoding="utf-8") == "# User text\nPreserve photos.\n"


def test_cancel_waiting_plan_is_idempotent(api):
    with api() as (client, _):
        ctx = setup_job(client)
        url = f"/api/resources/{ctx['job']['id']}/cancel"
        first = result(client.post(url))
        second = result(client.post(url))
        assert first["data"]["status"] == "cancelled"
        assert second["version"] == first["version"]
        assert (
            client.post(f"/api/edit-jobs/{ctx['job']['id']}/plan", json=ctx["plan"]).status_code
            == 409
        )


def test_json_body_limit_and_cors(api):
    with api(token="secret", cors_origins=("http://localhost:5173",)) as (client, _):
        large = b"x" * (1024 * 1024 + 1)
        assert client.post("/api/projects", content=large).status_code == 401
        assert (
            client.post(
                "/api/projects",
                content=large,
                headers={"Authorization": "Bearer secret", "Content-Type": "application/json"},
            ).status_code
            == 413
        )
        response = client.options(
            "/api/projects",
            headers={
                "Origin": "http://localhost:5173",
                "Access-Control-Request-Method": "POST",
                "Access-Control-Request-Headers": "authorization,content-type",
            },
        )
        assert response.status_code == 200
        assert response.headers["Access-Control-Allow-Origin"] == "http://localhost:5173"


def test_restart_marks_interrupted_attempt_without_erasing_it(tmp_path):
    settings = Settings(renderer=Path("missing"), data_dir=tmp_path)
    service = EditorialService(settings)
    service.store.start()
    with service.store.transaction() as db:
        project = service.store.create(db, None, "project", {"name": "Synthetic"})
        job = service.store.create(
            db,
            project["id"],
            "edit-job",
            {"status": "running", "attempts": [{"number": 1, "status": "running", "plan": {}}]},
        )
    service.start()
    try:
        with service.store.transaction() as db:
            recovered = service.store.get(db, job["id"])
        assert recovered["data"]["status"] == "failed"
        assert recovered["data"]["attempts"][0]["plan"] == {}
    finally:
        service.stop()


def test_storage_path_escape_rejected(tmp_path):
    with pytest.raises(ValueError):
        Store(tmp_path).path("..", "escape")


def test_model_adapter_clarifications_and_answers(api):
    class AskingPlanner:
        name = "synthetic-question-adapter"

        def plan(self, context):
            return {
                "expected_version": context["job"]["version"],
                "questions": [
                    {
                        "id": "priority",
                        "prompt": "Which story should lead?",
                        "options": ["First", "Second"],
                    }
                ],
            }

    with api(planner=AskingPlanner()) as (client, _):
        ctx = setup_job(client)
        key = ctx["job"]["id"]
        job = result(client.post(f"/api/edit-jobs/{key}/request-plan"), 202)
        assert job["data"]["status"] == "awaiting_input"
        assert (
            client.post(
                f"/api/edit-jobs/{key}/answers",
                json={"expected_version": job["version"], "answers": {"wrong": "First"}},
            ).status_code
            == 422
        )
        answered = result(
            client.post(
                f"/api/edit-jobs/{key}/answers",
                json={"expected_version": job["version"], "answers": {"priority": "First"}},
            )
        )
        assert answered["data"]["status"] == "awaiting_plan"
        assert answered["data"]["clarifications"][0]["answers"] == {"priority": "First"}
        assert answered["data"]["snapshot"]["policy"] == job["data"]["snapshot"]["policy"]


def test_active_edit_cancel_and_capacity(api):
    import threading

    class SlowEngine:
        def __init__(self):
            self.started = threading.Event()

        def edit(self, job, attempt, asset_path, work, cancel, records):
            self.started.set()
            assert cancel.wait(5)
            raise RuntimeError("Synthetic cancellation")

    engine = SlowEngine()
    with api(editorial_engine=engine, max_jobs=1) as (client, _):
        first = setup_job(client)
        second = setup_job(client)
        result(client.post(f"/api/edit-jobs/{first['job']['id']}/plan", json=first["plan"]), 202)
        assert engine.started.wait(2)
        assert (
            client.post(
                f"/api/edit-jobs/{second['job']['id']}/plan", json=second["plan"]
            ).status_code
            == 429
        )
        result(client.post(f"/api/resources/{first['job']['id']}/cancel"))
        cancelled = wait(client, first["job"]["id"])
        assert cancelled["data"]["status"] == "cancelled"
        assert cancelled["data"]["attempts"][0]["status"] == "cancelled"
