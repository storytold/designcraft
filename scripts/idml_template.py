"""Materialize verified single-page blank IDMLs through the native editing engine."""

from __future__ import annotations

import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import time

if __package__:
    from .workspace_paths import new_workspace
else:
    from workspace_paths import new_workspace

MAX_SOURCE_BYTES = 256 * 1024 * 1024
MAX_LOG_BYTES = 8 * 1024 * 1024
ARTICLE_STYLE = re.compile(r"본문|제목|기자|사진|캡션|caption|byline|headline|body", re.IGNORECASE)


def file_hash(path):
    h, total = hashlib.sha256(), 0
    with path.open("rb") as stream:
        while block := stream.read(1024 * 1024):
            total += len(block)
            if total > MAX_SOURCE_BYTES:
                raise ValueError("template source IDML exceeds 256 MiB")
            h.update(block)
    return h.hexdigest()


def executable(explicit=None):
    if explicit is not None:
        return explicit.resolve()
    root = Path(__file__).resolve().parents[1]
    suffix = ".exe" if os.name == "nt" else ""
    candidates = [root / "target" / profile / ("designcraft-cli" + suffix) for profile in ("release", "debug")]
    candidates = [p for p in candidates if p.is_file()]
    return max(candidates, key=lambda p: p.stat().st_mtime_ns) if candidates else None


def run_cli(command, folder, name, timeout=120):
    stdout, stderr = folder / (name + ".jsonl"), folder / (name + ".stderr.log")
    with stdout.open("wb") as out, stderr.open("wb") as err:
        child = subprocess.Popen(command, stdin=subprocess.DEVNULL, stdout=out, stderr=err)
        try:
            deadline = time.monotonic() + timeout
            while child.poll() is None:
                if time.monotonic() > deadline:
                    raise ValueError("template CLI timed out")
                if stdout.stat().st_size + stderr.stat().st_size > MAX_LOG_BYTES:
                    raise ValueError("template CLI log exceeds 8 MiB")
                time.sleep(.05)
            if stdout.stat().st_size + stderr.stat().st_size > MAX_LOG_BYTES:
                raise ValueError("template CLI log exceeds 8 MiB")
            if child.returncode:
                err.flush()
                detail = stderr.read_bytes()[:4096].decode("utf-8", errors="replace")
                raise ValueError(f"template CLI failed ({child.returncode}): {detail}")
        finally:
            if child.poll() is None:
                child.kill()
            child.wait()
    values = [json.loads(line) for line in stdout.read_text(encoding="utf-8").splitlines() if line.strip()]
    if len(values) != 1 or not isinstance(values[0], dict):
        raise ValueError("template CLI did not return one structured result")
    return values[0]


def fixed_text_candidates(template, examples):
    by_id = {p["page_id"]: p for p in examples}
    result, used = [], set()
    for slot in template["slots"]:
        if slot["kind"] != "text" or slot.get("advertising_status", "unresolved") != "unresolved" or slot["support"]["status"] != "common" or not slot["reusable_geometry_candidate"]:
            continue
        entries = []
        for evidence in slot["evidence"]:
            page = by_id[evidence["page_id"]]
            frame = next((e for e in page["elements"] if e["item_id"] == evidence["item_id"]), None)
            story = page["story_text_observations"].get(str(frame.get("story_id"))) if frame else None
            if not story or not story["complete"] or story["scope"] != "page_story":
                entries = []
                break
            entries.append(story)
        if not entries or len({e["text"] for e in entries}) != 1:
            continue
        text = entries[0]["text"]
        if not text.strip() or len(text) > 80 or "\n" in text or "\r" in text:
            continue
        if text.strip().isdigit() and text.strip() != str(template["page_number"]):
            continue
        if any(ARTICLE_STYLE.search(name) for entry in entries for pair in entry["style_pairs"] for name in pair):
            continue  # Source labels are used only as a conservative exclusion, never proof of a fixed role.
        identifier = slot["reference_story_id"]
        if identifier in used:
            continue
        used.add(identifier)
        result.append({"source_story_id": identifier, "text": text, "status": "fixed_text_candidate",
                       "reason": "complete short text and frame geometry identical in every independent example; article-style hints excluded",
                       "evidence_page_ids": slot["support"]["evidence_page_ids"]})
    return result


def create_idml(template, examples, source_root, destination, cli=None, enabled=True, font_dir=None):
    template["fixed_text_candidates"] = fixed_text_candidates(template, examples)
    if not enabled:
        return {"status": "disabled", "reason": "IDML template materialization explicitly disabled"}
    if not isinstance(source_root, str):
        return {"status": "source_unavailable", "reason": "original IDML root was not provided; analysis observations remain available"}
    relative = Path(template["reference"]["source_relative_path"])
    if relative.suffix.lower() != ".idml":
        return {"status": "source_unavailable", "reason": "analysis JSON alone cannot create an original-backed IDML template"}
    try:
        size = template["reference_page_properties"]
        if size["width_pt"] * size["height_pt"] > 20_000_000 or max(size["width_pt"], size["height_pt"]) > 16_384:
            raise ValueError("template preview exceeds its 20-million-pixel/16384-pixel bounds")
        source_base = Path(source_root).resolve(strict=True)
        source = (source_base / relative).resolve(strict=True)
        if not source.is_relative_to(source_base) or not source.is_file():
            raise ValueError("template source path escapes the original IDML root")
        if file_hash(source) != template["reference"]["source_sha256"]:
            raise ValueError("original IDML hash changed; reanalyze the source before creating its template")
        binary = executable(cli)
        if binary is None or not binary.is_file():
            raise ValueError("build the editing CLI first: cargo build -p designcraft-cli")
        font_args = ["--font-dir", str(Path(font_dir).resolve(strict=True))] if font_dir is not None else []
        destination = destination.resolve(strict=True)
        _, work = new_workspace("idml-template")
        # Retain CLI logs and intermediate exports in tmp, including failed attempts.
        idml, preview = work / "template.idml", work / "template.png"
        params = {"page": template["reference"]["document_page_index"] - 1, "pageNumber": template["page_number"],
                  "keepStories": [c["source_story_id"] for c in template["fixed_text_candidates"]], "path": str(idml)}
        exported = run_cli([str(binary), "run", *font_args, "--in", str(source), "--cmd", "file.exportTemplate=" + json.dumps(params, ensure_ascii=False)], work, "export")
        if exported.get("pageCount") != 1 or not exported.get("verified", {}).get("reopened"):
            raise ValueError("template export did not verify a single reopened page")
        expected = {c["source_story_id"]: "sha256:" + hashlib.sha256(c["text"].encode("utf-8")).hexdigest() for c in template["fixed_text_candidates"]}
        actual = {e["sourceStory"]: e["hash"] for e in exported.get("keptStoryHashes", [])}
        if actual != expected:
            raise ValueError("retained text does not match the complete source observations; template ids may be stale")
        inspection = run_cli([str(binary), "run", *font_args, "--in", str(idml), "--cmd", "document.inspect", "--page", "0", "--export", str(preview)], work, "preview")
        with preview.open("rb") as image:
            png_signature = image.read(8)
        if inspection.get("pageCount") != 1 or png_signature != b"\x89PNG\r\n\x1a\n":
            raise ValueError("template reopen/render verification failed")
        if file_hash(source) != template["reference"]["source_sha256"]:
            raise ValueError("original IDML changed during template generation")
        bindings = {entry["sourceItem"]: entry for entry in exported["templateBindings"]}
        for slot in template["slots"]:
            binding = bindings.get(slot["reference_item_id"])
            bounds = binding.get("boundsPt") if binding else None
            if not isinstance(bounds, list) or len(bounds) != 4 or any(abs(a - b) > .01 for a, b in zip(bounds, slot["reference_bounds_pt"])):
                raise ValueError("source frame ids/geometry disagree with preserved analysis; reanalyze before creating its template")
        for filename in ("template.idml", "template.png"):
            target = (destination / filename).resolve()
            if not target.is_relative_to(destination):
                raise ValueError("invalid generated template path")
            shutil.copyfile(work / filename, target)
        for slot in template["slots"]:
            slot["template_binding"] = bindings.get(slot["reference_item_id"])
        return {"status": "ready", "idml_path": "template.idml", "preview_path": "template.png", "page_index_0based": 0,
                "page_number": template["page_number"], "source_unchanged": True,
                "cleared_stories": exported["clearedStories"], "cleared_graphics": exported["clearedGraphics"],
                "roundtrip_verified": True, "render_verified": True, "warnings": exported.get("warnings", []),
                "template_story_ids": sorted({entry["templateStory"] for entry in exported["templateBindings"] if entry.get("templateStory") is not None}),
                "retained_text_is_reviewable": True,
                "limitation": "Native supported-model export; unknown IDML features are not preserved opaquely. Parent-page content is retained. Empty text keeps the first paragraph/run format and native style definitions, not all historical emphasis runs."}
    except (OSError, ValueError, KeyError, TypeError, RecursionError, OverflowError) as error:
        return {"status": "blocked", "reason": str(error)[:4096]}
