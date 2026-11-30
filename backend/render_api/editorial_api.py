"""Authenticated /api routes. Original inputs and policy never change during execution."""

import hashlib
import json
import os
import shutil
from pathlib import Path
from tempfile import TemporaryFile
from typing import Annotated, Literal
from uuid import UUID, uuid4

from fastapi import APIRouter, Depends, File, Form, HTTPException, Query, Response, UploadFile
from fastapi.responses import FileResponse
from starlette.concurrency import run_in_threadpool

from .article_routes import register_article_import
from .editorial_engine import digest
from .editorial_models import (
    Accept,
    AnalysisAsset,
    AnalysisData,
    AnalysisInput,
    Answers,
    ArticleInput,
    ArticleUpdate,
    AssetData,
    ClarificationRequest,
    EditInput,
    EditJobData,
    Event,
    Plan,
    PolicyData,
    PolicyInput,
    ProjectInput,
    Resource,
    ResourceList,
    ReviewInput,
    Revision,
    TemplateExtraction,
    TemplateInput,
)
from .editorial_service import ACTIVE, EditorialService, payload
from .photo_nas import (
    MAX_SUBFOLDER_LENGTH,
    NasError,
    NasLimitError,
    PhotoNas,
    issue_path,
    photo_name,
)
from .uploads import CHUNK, InvalidPackage, unpack, unpack_fonts


def editorial_router(service: EditorialService, authenticate):
    router = APIRouter(prefix="/api", dependencies=[Depends(authenticate)], tags=["editorial"])
    store = service.store
    register_article_import(router, service)

    def nas_configured():
        return bool(os.getenv("OKINEWS_NAS_ACCOUNT") and os.getenv("OKINEWS_NAS_PASSWORD"))

    def project_nas(project_id, folder, subfolder):
        with store.transaction() as db:
            store.get(db, project_id, "project")
        try:
            issue_path(folder, subfolder)
        except NasError as error:
            raise HTTPException(422, str(error)) from None
        if not nas_configured():
            raise HTTPException(503, "서버에 옥천신문 NAS 연결 정보가 설정되지 않았습니다.")
        return PhotoNas(os.environ["OKINEWS_NAS_ACCOUNT"], os.environ["OKINEWS_NAS_PASSWORD"])

    @router.get("/capabilities")
    def capabilities():
        return {
            "api_version": "1.0",
            "model": {
                "configured": service.planner is not None,
                "adapter": service.planner.name if service.planner else "unconfigured",
            },
            "cli_available": bool(service.settings.cli and service.settings.cli.is_file()),
            "renderer_available": service.settings.renderer.is_file(),
            "pdf_preview_available": shutil.which(service.settings.pdftoppm) is not None,
            "okinews_nas_configured": nas_configured(),
            "max_attempts": 5,
            "max_upload_bytes": service.settings.max_upload_bytes,
            "policy": "user-authored; natural-language checks require recorded review",
            "authentication": (
                "none"
                if not service.settings.token
                else "single shared token; single tenant"
            ),
        }

    @router.post("/projects", response_model=Resource[ProjectInput], status_code=201)
    def create_project(body: ProjectInput):
        with store.transaction() as db:
            return store.create(db, None, "project", payload(body))

    @router.get("/projects", response_model=ResourceList)
    def projects(
        limit: Annotated[int, Query(ge=1, le=100)] = 20,
        offset: Annotated[int, Query(ge=0, le=10000)] = 0,
    ):
        with store.transaction() as db:
            rows = db.execute(
                "SELECT * FROM resources WHERE kind='project' "
                "ORDER BY created DESC LIMIT ? OFFSET ?",
                (limit, offset),
            ).fetchall()
            return dict(
                items=[store.decode(row) for row in rows],
                total=db.execute("SELECT count(*) FROM resources WHERE kind='project'").fetchone()[
                    0
                ],
                limit=limit,
                offset=offset,
            )

    @router.get("/resources/{resource_id}", response_model=Resource)
    def get_resource(resource_id: UUID):
        with store.transaction() as db:
            return store.get(db, resource_id)

    def add_typed_reader(path, kind, model):
        def read(resource_id: UUID):
            with store.transaction() as db:
                return store.get(db, resource_id, kind)

        router.add_api_route(
            path,
            read,
            methods=["GET"],
            response_model=Resource[model],
            name="get_" + kind.replace("-", "_"),
        )

    for path, kind, model in (
        ("/projects/{resource_id}", "project", ProjectInput),
        ("/articles/{resource_id}", "article", ArticleInput),
        ("/assets/{resource_id}", "asset", AssetData),
        ("/templates/{resource_id}", "template", TemplateInput),
        ("/analyses/{resource_id}", "analysis", AnalysisData),
        ("/edit-jobs/{resource_id}", "edit-job", EditJobData),
    ):
        add_typed_reader(path, kind, model)

    @router.get("/projects/{project_id}/resources", response_model=ResourceList)
    def resources(
        project_id: UUID,
        kind: Literal[
            "asset", "article", "policy", "policy-revision", "template", "analysis", "edit-job"
        ],
        limit: Annotated[int, Query(ge=1, le=100)] = 20,
        offset: Annotated[int, Query(ge=0, le=10000)] = 0,
    ):
        with store.transaction() as db:
            store.get(db, project_id, "project")
            return store.list(db, project_id, kind, limit, offset)

    @router.post(
        "/projects/{project_id}/assets", response_model=Resource[AssetData], status_code=201
    )
    async def upload(
        project_id: UUID,
        file: Annotated[UploadFile, File()],
        type: Annotated[Literal["source", "template", "photo", "reference", "font"], Form()],
    ):
        return await register_asset(project_id, file, type)

    async def register_asset(project_id, file, type, *, reuse_photo=False):
        suffix = Path(file.filename or "").suffix.lower()
        allowed = {
            "source": {".idml", ".zip"},
            "template": {".idml", ".zip"},
            "photo": {".png", ".jpg", ".jpeg"},
            "reference": {".pdf"},
            "font": {".otf", ".ttf", ".zip"},
        }
        if suffix not in allowed[type]:
            raise HTTPException(415, "Unsupported file extension for asset type")
        with store.transaction() as db:
            store.get(db, project_id, "project")
        key = uuid4().hex
        directory = store.path("assets", key)
        directory.mkdir(parents=True)
        path = directory / ("upload" + suffix)
        download_entry = path.name
        committed = False
        font_files = []
        try:
            size = 0
            with path.open("xb") as stream:
                while chunk := await file.read(CHUNK):
                    size += len(chunk)
                    if size > service.settings.max_upload_bytes:
                        raise HTTPException(413, "Asset exceeds upload limit")
                    await run_in_threadpool(stream.write, chunk)
            if not size:
                raise HTTPException(400, "Empty file")
            if suffix == ".zip":
                try:
                    if type == "font":
                        font_files = await run_in_threadpool(
                            unpack_fonts, path, directory / "package", service.settings
                        )
                        path = font_files[0]
                    else:
                        path = await run_in_threadpool(
                            unpack, path, directory / "package", service.settings
                        )
                except (InvalidPackage, ValueError, OSError) as error:
                    raise HTTPException(400, str(error)) from error
            with path.open("rb") as stream:
                header = stream.read(8)
            signatures = {
                "photo": (b"\x89PNG\r\n\x1a\n", b"\xff\xd8\xff"),
                "source": (b"PK",),
                "template": (b"PK",),
                "reference": (b"%PDF",),
                "font": (b"OTTO", b"\x00\x01\x00\x00"),
            }
            if not any(header.startswith(sig) for sig in signatures[type]):
                raise HTTPException(400, "File content does not match asset type")
            data = {
                "type": type,
                "original_name": Path(file.filename or "asset").name[:256],
                "entry": path.relative_to(directory).as_posix(),
                "size": size,
                "sha256": await run_in_threadpool(digest, path),
                "download_entry": download_entry,
                "download_sha256": await run_in_threadpool(digest, directory / download_entry),
            }
            if font_files:
                data["font_files"] = [
                    {
                        "entry": font.relative_to(directory).as_posix(),
                        "sha256": await run_in_threadpool(digest, font),
                    }
                    for font in font_files
                ]
            with store.transaction() as db:
                if reuse_photo:
                    existing = db.execute(
                        "SELECT * FROM resources WHERE project=? AND kind='asset' "
                        "AND json_extract(data, '$.type') = 'photo' "
                        "AND json_extract(data, '$.original_name') = ? "
                        "AND json_extract(data, '$.sha256') = ? LIMIT 1",
                        (project_id.hex, data["original_name"], data["sha256"]),
                    ).fetchone()
                    if existing is not None:
                        asset = store.decode(existing)
                        original = store.path("assets", asset["id"], asset["data"]["entry"])
                        if original.is_file():
                            return asset
                result = store.create(db, project_id, "asset", data, key)
            committed = True
            return result
        finally:
            await file.close()
            if not committed and directory.resolve().parent == store.path("assets"):
                await run_in_threadpool(shutil.rmtree, directory)

    @router.get("/projects/{project_id}/imports/nas/photos")
    def nas_photos(
        project_id: UUID,
        folder: Annotated[str, Query(min_length=1, max_length=255)],
        offset: Annotated[int, Query(ge=0, le=10000)] = 0,
        subfolder: Annotated[str, Query(max_length=MAX_SUBFOLDER_LENGTH)] = "",
    ):
        nas = project_nas(project_id, folder, subfolder)
        try:
            return nas.list_photos(folder, offset, 100, subfolder=subfolder)
        except NasError as error:
            raise HTTPException(502, str(error)) from None

    @router.post(
        "/projects/{project_id}/imports/nas/photos",
        response_model=Resource[AssetData],
        status_code=201,
    )
    async def import_nas_photo(
        project_id: UUID,
        folder: Annotated[str, Query(min_length=1, max_length=255)],
        name: Annotated[str, Query(min_length=1, max_length=255)],
        subfolder: Annotated[str, Query(max_length=MAX_SUBFOLDER_LENGTH)] = "",
    ):
        if not photo_name(name):
            raise HTTPException(422, "JPG 또는 PNG 사진 파일 이름을 입력해주세요.")
        nas = await run_in_threadpool(project_nas, project_id, folder, subfolder)
        with TemporaryFile(mode="w+b", dir=service.settings.data_dir) as stream:
            try:
                await run_in_threadpool(
                    nas.download,
                    folder,
                    name,
                    stream,
                    service.settings.max_upload_bytes,
                    subfolder=subfolder,
                )
            except NasLimitError as error:
                raise HTTPException(413, str(error)) from None
            except NasError as error:
                raise HTTPException(502, str(error)) from None
            return await register_asset(
                project_id, UploadFile(stream, filename=name), "photo", reuse_photo=True
            )

    @router.get("/assets/{asset_id}/download", response_class=FileResponse)
    def asset_download(asset_id: UUID):
        with store.transaction() as db:
            asset = store.get(db, asset_id, "asset")
        data = asset["data"]
        path = store.path("assets", asset["id"], data.get("download_entry", data["entry"]))
        if not path.is_file() or digest(path) != data.get("download_sha256", data["sha256"]):
            raise HTTPException(409, "Original uploaded asset is missing or changed")
        return FileResponse(path, filename=data["original_name"])

    @router.post(
        "/projects/{project_id}/articles", response_model=Resource[ArticleInput], status_code=201
    )
    def create_article(project_id: UUID, body: ArticleInput):
        with store.transaction() as db:
            store.get(db, project_id, "project")
            for photo in body.photos:
                service.asset(db, photo.asset_id, project_id, {"photo"})
            if len({photo.asset_id for photo in body.photos}) != len(body.photos):
                raise HTTPException(422, "Duplicate photo in article")
            return store.create(db, project_id, "article", payload(body))

    @router.put("/articles/{article_id}", response_model=Resource[ArticleInput])
    def update_article(article_id: UUID, body: ArticleUpdate):
        with store.transaction() as db:
            resource = store.get(db, article_id, "article")
            for photo in body.photos:
                service.asset(db, photo.asset_id, resource["project_id"], {"photo"})
            data = payload(body)
            del data["expected_version"]
            return store.update(db, resource, data, body.expected_version)

    @router.get("/projects/{project_id}/policy")
    def policy(project_id: UUID):
        with store.transaction() as db:
            store.get(db, project_id, "project")
            return service.policy(db, project_id)

    @router.put("/projects/{project_id}/policy", response_model=Resource[PolicyData])
    def put_policy(project_id: UUID, body: PolicyInput):
        with store.transaction() as db:
            store.get(db, project_id, "project")
            current = service.policy(db, project_id)
            if current["version"] != body.expected_version:
                raise HTTPException(409, "Policy version conflict")
            data = payload(body)
            del data["expected_version"]
            data.update(
                rules=[
                    s.strip()
                    for s in body.text.splitlines()
                    if s.strip() and not s.lstrip().startswith("#")
                ],
                origin="explicit_user_input",
                sha256=hashlib.sha256(body.text.encode()).hexdigest(),
            )
            result = (
                store.update(db, current, data, body.expected_version)
                if current["id"]
                else store.create(db, project_id, "policy", data)
            )
            store.create(
                db,
                project_id,
                "policy-revision",
                {"policy_id": result["id"], "version": result["version"], **data},
            )
            return result

    @router.post(
        "/projects/{project_id}/templates", response_model=Resource[TemplateInput], status_code=201
    )
    def template(project_id: UUID, body: TemplateInput):
        with store.transaction() as db:
            store.get(db, project_id, "project")
            service.asset(db, body.asset_id, project_id, {"template", "source"})
            if body.analysis_id:
                store.get(db, body.analysis_id, "analysis", project_id)
            return store.create(db, project_id, "template", payload(body))

    @router.post(
        "/projects/{project_id}/analyses", response_model=Resource[AnalysisData], status_code=202
    )
    def analysis(project_id: UUID, body: AnalysisInput):
        with store.transaction() as db:
            store.get(db, project_id, "project")
            service.capacity(db)
            sources = [
                {"asset": service.asset(db, s.asset_id, project_id, {"source"}), "issue": s.issue}
                for s in body.sources
            ]
            result = store.create(
                db,
                project_id,
                "analysis",
                {
                    "status": "queued",
                    "error": None,
                    "files": [],
                    "snapshot": {
                        "sources": sources,
                        "policy": service.policy(db, project_id),
                        "fonts": service.project_fonts(db, project_id),
                    },
                },
            )
        service.notify()
        return result

    @router.post(
        "/projects/{project_id}/templates/extract",
        response_model=Resource[AnalysisData],
        status_code=202,
    )
    def extract_template(project_id: UUID, body: TemplateExtraction):
        with store.transaction() as db:
            store.get(db, project_id, "project")
            service.capacity(db)
            source = service.asset(db, body.source_asset_id, project_id, {"source"})
            result = store.create(
                db,
                project_id,
                "analysis",
                {
                    "status": "queued",
                    "error": None,
                    "files": [],
                    "snapshot": {
                        "extract_template": payload(body),
                        "source": source,
                        "policy": service.policy(db, project_id),
                        "fonts": service.project_fonts(db, project_id),
                    },
                },
            )
        service.notify()
        return result

    @router.post(
        "/projects/{project_id}/assets/from-analysis",
        response_model=Resource[AssetData],
        status_code=201,
    )
    def analysis_asset(project_id: UUID, body: AnalysisAsset):
        with store.transaction() as db:
            analysis = store.get(db, body.analysis_id, "analysis", project_id)
            if analysis["data"]["status"] != "succeeded":
                raise HTTPException(409, "Analysis has not succeeded")
        if body.filename != "template.idml":
            raise HTTPException(422, "Select the extracted template.idml artifact")
        source, _ = service.file(body.analysis_id, body.filename)
        key = uuid4().hex
        path = store.path("assets", key, "template.idml")
        path.parent.mkdir(parents=True)
        shutil.copyfile(source, path)
        try:
            with store.transaction() as db:
                return store.create(
                    db,
                    project_id,
                    "asset",
                    {
                        "type": "template",
                        "entry": path.name,
                        "original_name": path.name,
                        "sha256": digest(path),
                        "size": path.stat().st_size,
                        "source_analysis_id": analysis["id"],
                    },
                    key,
                )
        except Exception:
            path.unlink(missing_ok=True)
            path.parent.rmdir()
            raise

    @router.post(
        "/projects/{project_id}/edit-jobs", response_model=Resource[EditJobData], status_code=201
    )
    def edit_job(project_id: UUID, body: EditInput):
        if len(set(body.article_ids)) != len(body.article_ids):
            raise HTTPException(422, "Duplicate articles")
        if not body.ads_reviewed:
            raise HTTPException(
                422, "Confirm advertising review, including when no ads are present"
            )
        with store.transaction() as db:
            store.get(db, project_id, "project")
            template = store.get(db, body.template_id, "template", project_id)
            if set(body.ads) != set(template["data"]["ad_slots"]):
                raise HTTPException(422, "Answer every template ad slot independently")
            articles = [store.get(db, key, "article", project_id) for key in body.article_ids]
            decisions = {d.article_id.hex: d for d in body.photos}
            if len(decisions) != len(body.photos) or set(decisions) != {a["id"] for a in articles}:
                raise HTTPException(
                    422, "Exactly one photo checklist decision is required per article"
                )
            assets = {}
            for article in articles:
                decision = decisions[article["id"]]
                available = {p["asset_id"] for p in article["data"]["photos"]}
                if not {p.hex for p in decision.asset_ids} <= available:
                    raise HTTPException(422, "Photo does not belong to the selected article")
                for key in decision.asset_ids:
                    assets[key.hex] = service.asset(db, key, project_id, {"photo"})
            snapshot = {
                "request": payload(body),
                "articles": articles,
                "template": template,
                "template_asset": service.asset(db, template["data"]["asset_id"], project_id),
                "assets": assets,
                "policy": service.policy(db, project_id),
                "fonts": [
                    service.asset(db, key, project_id, {"font"}) for key in body.font_asset_ids
                ]
                if body.font_asset_ids is not None
                else service.project_fonts(db, project_id),
            }
            return store.create(
                db,
                project_id,
                "edit-job",
                {
                    "status": "awaiting_plan",
                    "snapshot": snapshot,
                    "attempts": [],
                    "base_attempt": None,
                    "revision_requests": [],
                    "error": None,
                    "accepted_attempt": None,
                    "model_status": "configured" if service.planner else "unconfigured",
                },
            )

    @router.get("/edit-jobs/{job_id}/context")
    def context(job_id: UUID):
        with store.transaction() as db:
            resource = store.get(db, job_id, "edit-job")
        return {
            "job": resource,
            "plan_schema": Plan.model_json_schema(),
            "constraints": [
                "Use source fields verbatim; no invented or summarized copy.",
                "Article photos follow the explicit checklist; preserve reserved ad rectangles.",
                "User policy, historical observations and current instructions are separate.",
                "Coordinates are spread points; page_index is zero-based. "
                "printed_page is independent.",
            ],
        }

    @router.post("/edit-jobs/{job_id}/plan", response_model=Resource[EditJobData], status_code=202)
    def submit(job_id: UUID, body: Plan):
        with store.transaction() as db:
            result = service.submit_plan(db, store.get(db, job_id, "edit-job"), body)
        service.notify()
        return result

    @router.post(
        "/edit-jobs/{job_id}/request-plan", response_model=Resource[EditJobData], status_code=202
    )
    def request_plan(job_id: UUID):
        if service.planner is None:
            raise HTTPException(
                503, {"code": "model_not_configured", "next": "POST /api/edit-jobs/{id}/plan"}
            )
        # Adapters must implement their own bounded provider timeout. Optimistic versioning
        # rejects a result if the user revised/cancelled while the provider was planning.
        with store.transaction() as db:
            resource = store.get(db, job_id, "edit-job")
        if resource["data"]["status"] != "awaiting_plan":
            raise HTTPException(409, "Job must be awaiting a plan")
        try:
            output = service.planner.plan(context(job_id))
            if (
                isinstance(output, ClarificationRequest)
                or isinstance(output, dict)
                and "questions" in output
            ):
                questions = ClarificationRequest.model_validate(output)
                questions.expected_version = resource["version"]
                return ask_questions(job_id, questions)
            plan = Plan.model_validate(output)
        except HTTPException:
            raise
        except Exception as error:
            raise HTTPException(
                502, {"code": "planning_failed", "detail": str(error)[:1024]}
            ) from error
        plan.expected_version = resource["version"]
        return submit(job_id, plan)

    @router.post("/edit-jobs/{job_id}/questions", response_model=Resource[EditJobData])
    def ask_questions(job_id: UUID, body: ClarificationRequest):
        with store.transaction() as db:
            resource = store.get(db, job_id, "edit-job")
            data = resource["data"]
            if data["status"] != "awaiting_plan":
                raise HTTPException(409, "Job must be awaiting a plan")
            if len({q.id for q in body.questions}) != len(body.questions):
                raise HTTPException(422, "Duplicate question IDs")
            data.update(status="awaiting_input", pending_questions=payload(body.questions))
            return store.update(db, resource, data, body.expected_version, "questions_requested")

    @router.post("/edit-jobs/{job_id}/answers", response_model=Resource[EditJobData])
    def answers(job_id: UUID, body: Answers):
        with store.transaction() as db:
            resource = store.get(db, job_id, "edit-job")
            data = resource["data"]
            questions = data.get("pending_questions", [])
            if data["status"] != "awaiting_input":
                raise HTTPException(409, "Job is not awaiting answers")
            if set(body.answers) != {q["id"] for q in questions} or not all(
                a.strip() for a in body.answers.values()
            ):
                raise HTTPException(422, "Answer every pending question")
            data.setdefault("clarifications", []).append(
                {"questions": questions, "answers": body.answers}
            )
            data.update(status="awaiting_plan", pending_questions=[])
            return store.update(db, resource, data, body.expected_version, "answers_recorded")

    @router.post("/edit-jobs/{job_id}/revisions", response_model=Resource[EditJobData])
    def revision(job_id: UUID, body: Revision):
        with store.transaction() as db:
            resource = store.get(db, job_id, "edit-job")
            data = resource["data"]
            if (
                data["status"] in ACTIVE
                or data["status"] == "accepted"
                or len(data["attempts"]) >= 5
            ):
                raise HTTPException(409, "Job cannot be revised in its current state")
            if body.base_attempt is not None and (
                body.base_attempt > len(data["attempts"])
                or data["attempts"][body.base_attempt - 1]["status"] != "succeeded"
            ):
                raise HTTPException(409, "Choose a successfully rendered base attempt")
            data.update(status="awaiting_plan", base_attempt=body.base_attempt, error=None)
            data["revision_requests"].append(payload(body))
            return store.update(db, resource, data, body.expected_version, "revision_requested")

    @router.put(
        "/edit-jobs/{job_id}/attempts/{attempt}/review", response_model=Resource[EditJobData]
    )
    def review(job_id: UUID, attempt: int, body: ReviewInput):
        with store.transaction() as db:
            resource = store.get(db, job_id, "edit-job")
            data = resource["data"]
            if data["status"] == "accepted" or not 1 <= attempt <= len(data["attempts"]):
                raise HTTPException(409, "Attempt cannot be reviewed")
            entry = data["attempts"][attempt - 1]
            if entry["status"] != "succeeded":
                raise HTTPException(409, "Only rendered attempts can be reviewed")
            required = set(entry["qa"]["required_review_keys"]) | {
                p["key"] for p in entry["qa"]["policy"]
            }
            keys = [i.key for i in body.items]
            if len(set(keys)) != len(keys) or not required <= set(keys):
                raise HTTPException(422, {"required_review_keys": sorted(required)})
            entry["review"] = payload(body)
            return store.update(db, resource, data, body.expected_version, "review_recorded")

    @router.post("/edit-jobs/{job_id}/accept", response_model=Resource[EditJobData])
    def accept(job_id: UUID, body: Accept):
        # Serialize publication with the same lock as queue claims and cancellation.
        with service.condition, store.transaction() as db:
            resource = store.get(db, job_id, "edit-job")
            data = resource["data"]
            if (
                resource["version"] != body.expected_version
                or data["status"] in ACTIVE
                or data["status"] == "accepted"
            ):
                raise HTTPException(409, "Job version/state conflict")
            if body.attempt > len(data["attempts"]):
                raise HTTPException(409, "Attempt does not exist")
            entry = data["attempts"][body.attempt - 1]
            if (
                entry["status"] != "succeeded"
                or not entry["review"]
                or not entry["review"]["pdf_visually_reviewed"]
            ):
                raise HTTPException(
                    409, "A successful attempt with recorded PDF visual review is required"
                )
            issues = (
                entry["qa"]["overset_stories"]
                or entry["qa"].get("missing_font_families")
                or entry["qa"].get("preflight", {}).get("issues")
                or any(i["verdict"] != "pass" for i in entry["review"]["items"])
            )
            if issues and not (body.acknowledge_remaining_issues and body.reason.strip()):
                raise HTTPException(409, "Acknowledge remaining issues and record the reason")
            data["final"] = service.publish(resource, entry, payload(body))
            data.update(status="accepted", accepted_attempt=body.attempt, acceptance=payload(body))
            return store.update(db, resource, data, body.expected_version, "accepted")

    @router.get("/edit-jobs/{job_id}/final", response_class=FileResponse)
    def final(job_id: UUID):
        with store.transaction() as db:
            resource = store.get(db, job_id, "edit-job")
        if resource["data"]["status"] != "accepted":
            raise HTTPException(409, "No accepted result")
        path = service.final_path(job_id)
        if not path.is_file() or digest(path) != resource["data"]["final"]["sha256"]:
            raise HTTPException(409, "Final package is missing or changed")
        return FileResponse(path, media_type="application/zip", filename="final.zip")

    @router.get("/resources/{resource_id}/files/{filename}", response_class=FileResponse)
    def download(
        resource_id: UUID, filename: str, attempt: Annotated[int | None, Query(ge=1, le=5)] = None
    ):
        path, media_type = service.file(resource_id, filename, attempt)
        return FileResponse(path, media_type=media_type, filename=filename)

    @router.get("/resources/{resource_id}/events", response_model=list[Event])
    def events(
        resource_id: UUID,
        after: Annotated[int, Query(ge=0)] = 0,
        limit: Annotated[int, Query(ge=1, le=100)] = 100,
    ):
        with store.transaction() as db:
            resource = store.get(db, resource_id)
            rows = db.execute(
                "SELECT * FROM events WHERE resource=? AND sequence>? ORDER BY sequence LIMIT ?",
                (resource["id"], after, limit),
            ).fetchall()
        return [
            dict(
                sequence=row["sequence"],
                type=row["type"],
                at=row["at"],
                data=json.loads(row["data"]),
            )
            for row in rows
        ]

    @router.post("/resources/{resource_id}/cancel", response_model=Resource)
    def cancel(resource_id: UUID):
        return service.cancel(resource_id)

    @router.delete("/resources/{resource_id}", status_code=204)
    def delete(resource_id: UUID):
        with service.condition, store.transaction() as db:
            resource = store.get(db, resource_id)
            if resource["data"].get("status") in ACTIVE:
                raise HTTPException(409, "Cancel active work before deleting")
            if resource["kind"] in {"policy", "policy-revision", "edit-job", "analysis"}:
                raise HTTPException(409, "Policy history and job evidence are retained")
            rows = db.execute(
                "SELECT id,project,data FROM resources WHERE id<>?", (resource["id"],)
            ).fetchall()
            if any(
                resource["id"] in row["data"]
                or (resource["kind"] == "project" and row["project"] == resource["id"])
                for row in rows
            ):
                raise HTTPException(409, "Resource is referenced by another resource or snapshot")
            db.execute("DELETE FROM resources WHERE id=?", (resource["id"],))
            if resource["kind"] == "asset":
                directory = store.path("assets", resource["id"])
                if directory.parent != store.path("assets"):
                    raise HTTPException(409, "Unsafe asset path")
                shutil.rmtree(directory)
        return Response(status_code=204)

    return router
