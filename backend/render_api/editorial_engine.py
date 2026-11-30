"""Native execution of validated plans. No model-supplied commands or filesystem paths."""

import hashlib
import json
import os
import shutil
import signal
import subprocess
import sys
import threading
import time
from collections import Counter
from dataclasses import replace
from pathlib import Path

from .config import ROOT
from .editorial_models import Plan
from .jobs import LogTail


def write_json(path, value):
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2), encoding="utf-8")


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


class NativeEngine:
    def __init__(self, settings):
        self.settings = settings

    def with_fonts(self, assets, asset_path, work):
        """Stage immutable project fonts alongside configured external fonts."""
        fonts = work / "fonts"
        fonts.mkdir()
        count = 0
        if self.settings.font_dir:
            for path in self.settings.font_dir.rglob("*"):
                count += 1
                if count > 4096:
                    raise ValueError("Configured font folder exceeds its entry limit")
                if path.is_file() and path.suffix.lower() in {".ttf", ".otf", ".ttc"}:
                    shutil.copyfile(path, fonts / f"server-{count}{path.suffix.lower()}")
                    self.check_quota(work)
        for asset in assets:
            source = asset_path(asset)
            members = asset["data"].get("font_files")
            if members:
                # Uploaded paths were validated at extraction; hashes freeze each member.
                base = source
                for _ in Path(asset["data"]["entry"]).parts:
                    base = base.parent
                sources = []
                for member in members:
                    path = (base / member["entry"]).resolve()
                    if not path.is_relative_to(base.resolve()) or digest(path) != member["sha256"]:
                        raise ValueError("Uploaded font ZIP member is missing or changed")
                    sources.append(path)
            else:
                sources = [source]
            for index, path in enumerate(sources):
                count += 1
                if count > 4224:
                    raise ValueError("Font file count exceeds its limit")
                shutil.copyfile(path, fonts / f"{asset['id']}-{index}{path.suffix.lower()}")
                self.check_quota(work)
        return NativeEngine(replace(self.settings, font_dir=fonts))

    def check_quota(self, directory):
        size = count = 0
        for base, dirs, files in os.walk(directory):
            if len(dirs) + count > self.settings.max_output_files * 8:
                raise RuntimeError("Work entry quota exceeded")
            for name in files:
                path = Path(base) / name
                if path.is_symlink():
                    raise ValueError("Unexpected output symlink")
                try:
                    size += path.stat().st_size
                except FileNotFoundError:
                    continue
                count += 1
                if (
                    size > self.settings.max_output_bytes
                    or count > self.settings.max_output_files * 8
                ):
                    raise RuntimeError("Work output quota exceeded")

    def command(self, args, directory, cancel, records):
        """Bound process lifetime, captured output and produced file count/bytes."""
        args = list(map(str, args))
        output = LogTail(min(self.settings.max_output_bytes, 8 * 1024 * 1024))
        errors = LogTail(self.settings.max_log_bytes)
        try:
            process = subprocess.Popen(
                args,
                cwd=directory,
                stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                start_new_session=os.name != "nt",
                creationflags=subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0,
                env={
                    **os.environ,
                    "PYTHONIOENCODING": "utf-8",
                    "PYTHONPYCACHEPREFIX": str(ROOT / "tmp/pycache"),
                },
            )
        except OSError as error:
            records.append({"command": args, "exit_code": None, "error": str(error)})
            raise
        readers = [
            threading.Thread(target=tail.drain, args=(stream,), daemon=True)
            for tail, stream in ((output, process.stdout), (errors, process.stderr))
        ]
        for reader in readers:
            reader.start()
        deadline = time.monotonic() + self.settings.timeout_seconds
        failure = None
        try:
            while process.poll() is None:
                if cancel.wait(0.05):
                    raise RuntimeError("Cancelled")
                if time.monotonic() > deadline:
                    raise RuntimeError("Process time limit exceeded")
                self.check_quota(directory)
        except Exception as error:
            failure = str(error)
        finally:
            if process.poll() is None:
                if os.name == "nt":
                    process.kill()
                else:
                    os.killpg(process.pid, signal.SIGKILL)
            process.wait(timeout=5)
            for reader in readers:
                reader.join(timeout=5)
            records.append(
                {
                    "command": args,
                    "exit_code": process.returncode,
                    "stderr": errors.data.decode("utf-8", errors="replace"),
                    "logs_truncated": errors.truncated,
                    "error": failure,
                }
            )
        if failure or process.returncode:
            raise RuntimeError(failure or f"Process exited with code {process.returncode}")
        self.check_quota(directory)
        if output.truncated:
            raise RuntimeError("Process JSON response exceeds the output budget")
        return output.data.decode("utf-8")

    def cli(self, commands, input_path, output_path, work, cancel, records):
        if self.settings.cli is None:
            raise RuntimeError("Configure DESIGNCRAFT_CLI_BIN")
        script = work / f"commands-{len(records):03}.json"
        write_json(script, commands)
        args = [self.settings.cli, "script", script, "--in", input_path]
        if output_path:
            args += ["--export", output_path]
        if self.settings.font_dir:
            args += ["--font-dir", self.settings.font_dir]
        result = json.loads(self.command(args, work, cancel, records))
        if result.get("completed") != len(commands):
            raise RuntimeError("CLI did not complete all commands")
        return result["results"]

    def inspect(self, input_path, work, cancel, records):
        return self.cli(
            [{"command": "document.inspect", "params": {}}], input_path, None, work, cancel, records
        )[0]

    def structure(self, report, output, document_id, work, cancel, records):
        code = (
            "import json,sys; from pathlib import Path; "
            "sys.path.insert(0,sys.argv[1]); from layout_relations import extract_structure; "
            "r=json.loads(Path(sys.argv[2]).read_text(encoding='utf-8')); "
            "Path(sys.argv[3]).write_text(json.dumps(extract_structure(r,sys.argv[4]),"
            "ensure_ascii=False),encoding='utf-8')"
        )
        self.command(
            [sys.executable, "-c", code, ROOT / "scripts", report, output, document_id],
            work,
            cancel,
            records,
        )

    def analyze(self, snapshot, asset_path, work, cancel, records):
        """Reuse native observations and the existing article-graph extractor per source."""
        if snapshot.get("fonts"):
            return self.with_fonts(snapshot["fonts"], asset_path, work).analyze(
                {**snapshot, "fonts": []}, asset_path, work, cancel, records
            )
        if snapshot.get("extract_template"):
            request = snapshot["extract_template"]
            result = self.cli(
                [
                    {
                        "command": "file.exportTemplate",
                        "params": {
                            "page": request["page_index"],
                            "pageNumber": request["printed_page"],
                            "path": str(work / "template.idml"),
                        },
                    }
                ],
                asset_path(snapshot["source"]),
                None,
                work,
                cancel,
                records,
            )[0]
            write_json(work / "template-bindings.json", result)
            return {
                "template": "template.idml",
                "bindings": "template-bindings.json",
                "source_sha256": snapshot["source"]["data"]["sha256"],
                "printed_page": request["printed_page"],
                "source_page_index": request["page_index"],
            }
        results = []
        for index, source in enumerate(snapshot["sources"]):
            output = work / f"source-{index + 1:03}.json"
            args = [
                self.settings.renderer,
                "--in",
                asset_path(source["asset"]),
                "--analysis",
                output,
            ]
            if self.settings.font_dir:
                args += ["--font-dir", self.settings.font_dir]
            self.command(args, work, cancel, records)
            # Extraction runs in a child too: hostile geometry cannot block the API process.
            structure = work / f"structure-{index + 1:03}.json"
            self.structure(output, structure, source["asset"]["id"], work, cancel, records)
            results.append(
                {
                    "asset_id": source["asset"]["id"],
                    "issue": source["issue"],
                    "source_sha256": source["asset"]["data"]["sha256"],
                    "native": output.name,
                    "structure": structure.name,
                }
            )
        return {
            "sources": results,
            "policy": snapshot["policy"],
            "scope": "Source observations; article ownership candidates remain unresolved. "
            "No inferred global policy or mandatory template count.",
        }

    def edit(self, job, attempt, asset_path, work, cancel, records):
        snapshot = job["snapshot"]
        if snapshot.get("fonts"):
            engine = self.with_fonts(snapshot["fonts"], asset_path, work)
            return engine.edit(
                {**job, "snapshot": {**snapshot, "fonts": []}},
                attempt,
                asset_path,
                work,
                cancel,
                records,
            )
        plan = Plan.model_validate(attempt["plan"])
        template = snapshot["template"]["data"]
        input_path = Path(attempt["input_path"])
        document = self.inspect(input_path, work, cancel, records)
        # Names survive export/import; transient native item IDs need not survive.
        names = set(template["replaceable_names"]) if not attempt.get("base_attempt") else set()
        for slot, object_names in template.get("ad_slot_names", {}).items():
            if not snapshot["request"]["ads"][slot]:
                names.update(object_names)
        prefix = f"editorial-api:{job['job_id']}:"
        removable = [
            item["id"]
            for spread in document["spreads"]
            for item in spread["items"]
            if item.get("name", "").startswith(prefix) or item.get("name") in names
        ]
        pages = [
            (spread["index"], page) for spread in document["spreads"] for page in spread["pages"]
        ]
        if template["page_index"] >= len(pages):
            raise ValueError("Template page index is outside the document")
        spread, page = pages[template["page_index"]]
        page_bounds = page["bounds"]
        articles = {a["id"]: a["data"] for a in snapshot["articles"]}
        commands = []

        def emit(command, **params):
            commands.append({"command": command, "params": params})
            return len(commands) - 1

        if removable:
            emit("edit.clear", ids=removable)

        def check_rect(rect):
            bounds = rect.bounds()
            if any(
                (
                    bounds[0] < page_bounds[0],
                    bounds[1] < page_bounds[1],
                    bounds[2] > page_bounds[2],
                    bounds[3] > page_bounds[3],
                )
            ):
                raise ValueError("Placement is outside the selected template page")
            for slot, ad in template["ad_slots"].items():
                if not snapshot["request"]["ads"][slot]:
                    continue
                right, bottom = ad["x"] + ad["width"], ad["y"] + ad["height"]
                if min(bounds[2], right) > max(bounds[0], ad["x"]) and min(bounds[3], bottom) > max(
                    bounds[1], ad["y"]
                ):
                    raise ValueError(f"Placement intersects reserved ad slot: {slot}")

        def rename(ref):
            emit("object.rename", id=ref, name=prefix + str(len(commands)))

        def text_frames(text, rects, style):
            first = previous = None
            for rect in rects:
                check_rect(rect)
                index = emit(
                    "frame.create",
                    spread=spread,
                    rect=rect.bounds(),
                    content="text",
                    text=text if first is None else "",
                    caret=False,
                )
                ref = f"${index}.id"
                rename(ref)
                if first is None:
                    first = index
                else:
                    emit("text.thread", **{"from": previous, "to": ref})
                previous = ref
            emit("text.select", story=f"${first}.story", anchor=0, focus=len(text.encode("utf-8")))
            attrs = {"size": style.size, "leading": {"kind": "points", "value": style.leading}}
            if style.font_family:
                attrs["fontFamily"] = style.font_family
            emit("type.char", attrs=attrs)

        for placement in plan.text:
            article = articles[placement.article_id.hex]
            text = article.get(placement.field, "")
            if placement.field == "caption":
                text = next(
                    p["caption"]
                    for p in article["photos"]
                    if p["asset_id"] == placement.photo_asset_id.hex
                )
            text_frames(text, placement.frames, placement.style)
        for photo in plan.photos:
            check_rect(photo.rect)
            index = emit("frame.create", spread=spread, rect=photo.rect.bounds(), content="graphic")
            ref = f"${index}.id"
            rename(ref)
            emit(
                "file.place",
                path=str(asset_path(snapshot["assets"][photo.asset_id.hex])),
                frame=ref,
                embed=True,
            )
            emit("object.fit", ids=[ref], mode=photo.fitting)
        for identity in plan.identity:
            text_frames(str(snapshot["request"][identity.field]), [identity.rect], identity.style)
        for separator in plan.separators:
            check_rect(separator.rect)
            index = emit(
                "frame.create", spread=spread, rect=separator.rect.bounds(), content="unassigned"
            )
            ref = f"${index}.id"
            rename(ref)
            emit("object.color", ids=[ref], color="#000000", target="fill")
            emit("object.stroke", ids=[ref], weight=0)
        emit("preflight.run")
        output = work / "layout.idml"
        result = self.cli(commands, input_path, output, work, cancel, records)
        write_json(work / "preflight.json", result[-1])
        # Reopen the exported file and preserve proof that every supplied component survived.
        reopened = self.inspect(output, work, cancel, records)
        managed = [
            item
            for s in reopened["spreads"]
            for item in s["items"]
            if item.get("name", "").startswith(prefix)
        ]
        expected_count = (
            sum(len(p.frames) for p in plan.text)
            + len(plan.photos)
            + len(plan.identity)
            + len(plan.separators)
        )
        if len(managed) != expected_count:
            raise RuntimeError("Managed frame count changed during export or revision")
        ids = [s["id"] for s in reopened["stories"]]
        stories = (
            self.cli(
                [{"command": "story.get", "params": {"story": key}} for key in ids],
                output,
                None,
                work,
                cancel,
                records,
            )
            if ids
            else []
        )
        actual = Counter(s["text"] for s in stories)
        expected = [
            a[field]
            for a in articles.values()
            for field in ("title", "subtitle", "body", "reporter")
            if a.get(field)
        ]
        expected += [
            photo["caption"]
            for a in articles.values()
            for photo in a["photos"]
            if photo["caption"] and photo["asset_id"] in {p.asset_id.hex for p in plan.photos}
        ]
        if any(actual[text] < count for text, count in Counter(expected).items()):
            raise RuntimeError("Export/reopen text preservation failed")
        analysis = work / "analysis.json"
        args = [
            self.settings.renderer,
            "--in",
            output,
            "--analysis",
            analysis,
            "--pdf",
            work / "layout.pdf",
        ]
        if self.settings.font_dir:
            args += ["--font-dir", self.settings.font_dir]
        self.command(args, work, cancel, records)
        with (work / "layout.pdf").open("rb") as stream:
            pdf_header = stream.read(4)
        if pdf_header != b"%PDF":
            raise RuntimeError("Renderer did not produce a PDF")
        self.command(
            [self.settings.pdftoppm, "-png", "-r", "100", work / "layout.pdf", work / "pdf-page"],
            work,
            cancel,
            records,
        )
        pngs = list(work.glob("pdf-page-*.png"))

        def is_png(path):
            with path.open("rb") as stream:
                return stream.read(8) == b"\x89PNG\r\n\x1a\n"

        if len(pngs) != reopened["pageCount"] or not all(map(is_png, pngs)):
            raise RuntimeError("PDF page previews are missing or invalid")
        shutil.copyfile(pngs[template["page_index"]], work / "layout.png")
        report = json.loads(analysis.read_text(encoding="utf-8"))
        self.structure(analysis, work / "structure.json", job["job_id"], work, cancel, records)
        policy = snapshot["policy"]["data"]
        rules = policy["rules"] + policy["page_exceptions"].get(
            str(snapshot["request"]["printed_page"]), []
        )
        qa = {
            "source_text_preserved": True,
            "export_reopened": True,
            "pdf_rendered": True,
            "pdf_preview_generated": True,
            "pdf_visually_reviewed": False,
            "overset_stories": [s["id"] for s in reopened["stories"] if s.get("overset")],
            "preflight": result[-1],
            "editorial_quality": "requires_review",
            "policy": [
                {"key": f"policy:{i}", "text": rule, "status": "requires_review"}
                for i, rule in enumerate(rules)
            ],
            "missing_font_families": [
                f.get("source_family")
                for f in report.get("fonts", [])
                if not f.get("family_available", True)
            ],
            "analysis_version": report.get("article_evidence_version"),
            "editorial_diagnostics_file": "structure.json",
            "required_review_keys": [
                "identity",
                "article_flow",
                "whitespace",
                "photos",
                "separators",
                "fonts",
                "preflight",
            ],
        }
        write_json(work / "qa.json", qa)
        return qa
