"""Build bounded, source-backed ad-presence combinations for the editing harness."""

from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
sys.pycache_prefix = sys.pycache_prefix or str(ROOT / "tmp/pycache")
sys.path.insert(0, str(ROOT / "scripts"))
from workspace_paths import TMP_ROOT, new_workspace, publish_run
from advertising import observe_advertising, union_area
from build_editing_context import inside, read_json, resolve_library
from build_editorial_library import read_report
from build_page_guides import validated_sources
from idml_template import executable, file_hash, run_cli

MAX_FRAMES = 256
EPS = .01


def execute_json(command, folder, name):
    try:
        return run_cli(command, folder, name)
    except json.JSONDecodeError:
        # `run --cmd` emits JSONL; `script` emits one pretty-printed report.
        return read_json(folder / (name + ".jsonl"))


def write_json(path, value):
    data = json.dumps(value, ensure_ascii=False, indent=2, allow_nan=False).encode("utf-8")
    if len(data) > 32 * 1024 * 1024:
        raise ValueError("harness JSON exceeds 32 MiB")
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)


def intersect(a, b):
    result = [max(a[0], b[0]), max(a[1], b[1]), min(a[2], b[2]), min(a[3], b[3])]
    return result if result[2] - result[0] > EPS and result[3] - result[1] > EPS else None


def subtract(rect, obstacles):
    pieces = [list(rect)]
    for obstacle in obstacles:
        remaining = []
        for piece in pieces:
            hit = intersect(piece, obstacle)
            if hit is None:
                remaining.append(piece)
                continue
            x0, y0, x1, y1 = piece
            a, b, c, d = hit
            for part in ([x0, y0, x1, b], [x0, d, x1, y1], [x0, b, a, d], [c, b, x1, d]):
                if part[2] - part[0] > EPS and part[3] - part[1] > EPS:
                    remaining.append(part)
        pieces = remaining
        if len(pieces) > MAX_FRAMES:
            raise ValueError("article geometry exceeds harness frame budget")
    return pieces


def disjoint(rectangles):
    result = []
    for rectangle in rectangles:
        result.extend(subtract(rectangle, result))
        if len(result) > MAX_FRAMES:
            raise ValueError("article geometry exceeds harness frame budget")
    return result


def observed_variants(slots, max_templates=4, eligible_issues=None):
    """Keep the requested ad-free option and recurring observed combinations only."""
    if not 2 <= max_templates <= 4:
        raise ValueError("conservative template budget must be 2-4")
    units = {}
    for slot in slots:
        for evidence in slot["evidence"]:
            key = evidence["source_sha256"], evidence["document_page_index"]
            unit = units.setdefault(key, {"slots": set(), "issues": set()})
            unit["slots"].add(slot["slot_id"])
            unit["issues"].add(evidence["issue"])
    patterns = {}
    for key, unit in units.items():
        pattern = tuple(sorted(unit["slots"]))
        record = patterns.setdefault(pattern, {"source_units": [], "issues": set()})
        record["source_units"].append(list(key))
        record["issues"].update(unit["issues"])
    eligible = set(eligible_issues) if eligible_issues is not None else {issue for u in units.values() for issue in u["issues"]}
    ranked = sorted(patterns.items(), key=lambda p: (-len(p[1]["issues"]), -len(p[1]["source_units"]), p[0]))
    selected = [{"variant_id": "ads-none", "active": [], "basis": "explicit_ad_free_editing_option", "independent_issues": [], "source_units": []}]
    deferred = []
    for pattern, record in ranked:
        share = len(record["issues"]) / len(eligible) if eligible else 0
        summary = {"active_ad_slots": list(pattern), "independent_issues": sorted(record["issues"]), "source_units": record["source_units"],
                   "eligible_issue_count": len(eligible), "issue_share": share}
        if len(record["source_units"]) < 2 or len(record["issues"]) < 2:
            deferred.append(summary | {"reason": "insufficient_independent_issue_support"})
        elif share < .2:
            deferred.append(summary | {"reason": "rare_pattern_below_twenty_percent_of_issues"})
        elif len(selected) >= max_templates:
            deferred.append(summary | {"reason": "conservative_template_budget"})
        else:
            active = [slot for slot in slots if slot["slot_id"] in pattern]
            selected.append({"variant_id": "ads-" + "-".join(s["slot_id"][3:] for s in active), "active": active,
                "basis": "recurring_observed_combination", "independent_issues": summary["independent_issues"], "source_units": record["source_units"],
                "eligible_issue_count": len(eligible), "issue_share": share})
    return selected, deferred


def discover_slots(library, examples_path):
    folder, index_path = resolve_library(library)
    sources = {s["document_id"]: s for s in validated_sources(read_json(index_path))}
    examples = read_json(examples_path)
    entries = examples.get("examples")
    if not isinstance(entries, list) or len(entries) > 1000:
        raise ValueError("invalid examples list")
    slots, cache, seen, issues = [], {}, set(), set()
    total_items = catalog_bytes = 0
    for example in entries:
        source = sources.get(example.get("document_id"))
        page = example.get("document_page_index")
        if source is None or source["sha256"] != example.get("source_sha256"):
            raise ValueError("example source SHA-256 is unknown or changed")
        if isinstance(page, bool) or not isinstance(page, int) or not 1 <= page <= 1000:
            raise ValueError("invalid example internal page")
        unit = source["sha256"], page
        if unit in seen:
            continue
        seen.add(unit)
        issues.add(source["issue"])
        identifier = source["document_id"]
        if identifier not in cache:
            cache.clear()  # Do not retain every source report in memory.
            cache[identifier] = read_report(inside(folder, source["analysis_path"]))
        report = cache[identifier]
        if page > len(report["pages"]):
            raise ValueError("example references a missing internal page")
        observation = observe_advertising(report["pages"][page - 1])
        total_items += len(report["pages"][page - 1]["elements"])
        if total_items > 50_000:
            raise ValueError("source discovery exceeds 50000 page elements")
        if observation["truncated"]:
            raise ValueError("source ad extraction was truncated; review it before building variants")
        for region in observation["regions"]:
            bounds = region["bounds_normalized"]
            if bounds[2] <= bounds[0] or bounds[3] <= bounds[1]:
                continue
            matches = [s for s in slots if max(abs(a - b) for a, b in zip(s["bounds_normalized"], bounds)) <= .01]
            if len(matches) > 1:
                raise ValueError("ambiguous source ad-slot correspondence")
            if matches:
                slot = matches[0]
            else:
                if len(slots) >= 64:
                    raise ValueError("source ad-slot catalog exceeds 64 entries")
                source_page = report["pages"][page - 1]
                exact = [v / (source_page["width_pt"] if i % 2 == 0 else source_page["height_pt"])
                         for i, v in enumerate(region["clipped_bounds_pt"])]
                slot = {"bounds_normalized": bounds, "placement_bounds_normalized": exact, "status": "source_metadata_candidate", "evidence": []}
                slots.append(slot)
            evidence = {"document_id": identifier, "source_sha256": source["sha256"], "issue": source["issue"],
                "document_page_index": page, "item_id": region["item_id"], "bounds_pt": region["bounds_pt"], "labels": region["evidence"]}
            catalog_bytes += len(json.dumps(evidence, ensure_ascii=False).encode("utf-8"))
            if catalog_bytes > 8 * 1024 * 1024:
                raise ValueError("source ad evidence exceeds 8 MiB")
            slot["evidence"].append(evidence)
    slots.sort(key=lambda s: (s["bounds_normalized"][1], s["bounds_normalized"][0], s["bounds_normalized"][3:]))
    for i, slot in enumerate(slots, 1):
        slot["slot_id"] = f"ad-{i:03}"
    return examples["page_number"], slots, sorted(issues)


def run_renderer(renderer, source, output, folder, font_dir=None):
    command = [str(renderer), "--in", str(source), "--analysis", str(output)]
    if font_dir is not None:
        command += ["--font-dir", str(font_dir)]
    stdout, stderr = folder / "render.stdout.log", folder / "render.stderr.log"
    with stdout.open("wb") as out, stderr.open("wb") as err:
        child = subprocess.Popen(command, stdin=subprocess.DEVNULL, stdout=out, stderr=err)
        try:
            deadline = time.monotonic() + 120
            while child.poll() is None:
                if time.monotonic() > deadline or stdout.stat().st_size + stderr.stat().st_size > 8 * 1024 * 1024:
                    raise ValueError("renderer timeout/log budget exceeded")
                time.sleep(.05)
            if child.returncode:
                raise ValueError(f"renderer failed: {stderr.read_bytes()[:4096].decode('utf-8', errors='replace')}")
        finally:
            if child.poll() is None:
                child.kill()
            child.wait()


def source_edits(page, stories, all_bounds):
    """Only replace blank, unlocked source items inside the potential advertising zones."""
    edits, extras = [], []
    for element in page["elements"]:
        rect = element["bounds_pt"]
        if not any(intersect(rect, ad) for ad in all_bounds):
            continue
        layout = element.get("layout") or {}
        if any(layout.get(k) for k in ("item_locked", "layer_locked", "ancestor_locked")):
            raise ValueError(f"ad zone intersects locked source item {element['item_id']}")
        if element["kind"] == "graphic":
            raise ValueError("base template still contains artwork in an ad zone; clear/review it first")
        remaining = subtract(rect, all_bounds)
        identifier = element["item_id"]
        if element["kind"] == "text":
            if stories[element["story_id"]]["text_bytes"]:
                raise ValueError(f"ad zone intersects nonblank story {element['story_id']}; use a blank template")
            if remaining:
                remaining.sort(key=lambda r: -(r[2] - r[0]) * (r[3] - r[1]))
                edits.append(("transform.set", {"ids": [identifier], "bounds": remaining[0]}))
                extras.extend(remaining[1:])
                continue
        elif remaining:
            raise ValueError(f"ad zone partly intersects non-text item {identifier}; source review required")
        edits.append(("edit.clear", {"ids": [identifier]}))
    return edits, extras


def build(library, examples, template, output, *, cli=None, renderer=None, font_dir=None, max_templates=4):
    _, library_index = resolve_library(library)
    page_number, slots, issues = discover_slots(library_index, examples)
    template = template.resolve(strict=True)
    output = output.resolve()
    if output == template.parent or output in template.parents:
        raise ValueError("variant output must be a separate child/new directory")
    run, scratch = new_workspace("ad-template-build")
    run.mkdir(parents=True)
    write_json(run / "ad-slots.json", {"page_number": page_number, "slots": slots,
        "note": "Source metadata candidates, not a decision about advertisements in the new issue."})
    variants, deferred = observed_variants(slots, max_templates, issues)
    binary = executable(cli)
    if binary is None or not binary.is_file():
        raise ValueError("build designcraft-cli first")
    renderer = (renderer or binary.with_name("idml-render" + binary.suffix)).resolve(strict=True)
    font_dir = font_dir.resolve(strict=True) if font_dir else None
    fonts = ["--font-dir", str(font_dir)] if font_dir else []
    source_hash = file_hash(template)
    work = scratch / "source"
    work.mkdir()
    inspection = execute_json([str(binary), "run", *fonts, "--in", str(template), "--cmd", "document.inspect"], work, "inspect")
    if inspection["pageCount"] != 1:
        raise ValueError("harness expects a single-page blank template")
    live_page = next(p for spread in inspection["spreads"] for p in spread["pages"])
    run_renderer(renderer, template, work / "analysis.json", work, font_dir)
    report = read_report(work / "analysis.json")
    page = report["pages"][0]
    width, height = page["width_pt"], page["height_pt"]
    if width * height > 20_000_000 or max(width, height) > 16384:
        raise ValueError("template preview exceeds pixel budget")
    origin = page["page_address"]["origin_in_spread_pt"]
    if any(abs(v) > EPS for v in origin):
        raise ValueError("single-page template has a nonzero origin; normalize it before variant generation")
    for slot in slots:
        slot["bounds_pt"] = [v * (width if i % 2 == 0 else height) for i, v in enumerate(slot["placement_bounds_normalized"])]
    for selection in variants:
        active = selection["active"]
        if any(intersect(a["bounds_pt"], b["bounds_pt"]) for i, a in enumerate(active) for b in active[i + 1:]):
            raise ValueError("one observed pattern contains overlapping ad frames; review whether they form one ad before generating templates")
    all_bounds = [s["bounds_pt"] for s in slots]
    edits, extra_rects = source_edits(page, {s["story_id"]: s for s in report["stories"]}, all_bounds)
    columns = live_page["columnRects"]
    if not 1 <= len(columns) <= 40:
        raise ValueError("invalid source column guides")
    para = next((s for s in inspection["paragraphStyles"] if s == "본문_단락"), "[Basic Paragraph]")
    char = next((s for s in inspection["characterStyles"] if s == "본문명조 11pt"), "[None]")
    entries = []
    for selection in variants:
        variant_id, active = selection["variant_id"], selection["active"]
        folder = run / variant_id
        folder.mkdir()
        variant_work = scratch / variant_id
        variant_work.mkdir()
        active_bounds = [s["bounds_pt"] for s in active]
        freed = disjoint([piece for col in columns for rect in all_bounds if (hit := intersect(col, rect))
                          for piece in subtract(hit, active_bounds)])
        article_rects = extra_rects + freed
        if len(article_rects) > MAX_FRAMES:
            raise ValueError("variant exceeds article frame budget")
        commands = list(edits)
        def add(command, **params):
            index = len(commands)
            commands.append((command, params))
            return index
        for slot in active:
            index = add("frame.create", rect=slot["bounds_pt"], content="unassigned")
            ref = f"${index}.id"
            add("object.rename", id=ref, name="H_AD_" + slot["slot_id"])
            add("object.fill", ids=[ref], swatch="[Black]", tint=.08)
            add("object.stroke", ids=[ref], swatch="[Black]", weight=.5)
            add("object.lock", ids=[ref])
        for i, rect in enumerate(article_rects, 1):
            index = add("frame.create", rect=rect, content="text", text=" ")
            ref = f"${index}.id"
            add("object.rename", id=ref, name=f"H_ARTICLE_{i:03}")
            add("object.fill", ids=[ref], swatch="[None]")
            add("object.stroke", ids=[ref], swatch="[None]", weight=0)
            add("object.textFrameOptions", ids=[ref], inset=0, autoSize="off", firstBaseline="ascent")
            add("style.paragraph.apply", name=para, clearOverrides=True)
            add("style.character.apply", name=char)
            add("story.setText", story=f"${index}.story", text="")
        script = variant_work / "edit.dcs"
        script.write_text("\n".join(c + " " + json.dumps(p, ensure_ascii=False) for c, p in commands) + "\n", encoding="utf-8")
        idml, preview = folder / "template.idml", folder / "template.png"
        result = execute_json([str(binary), "script", str(script), *fonts, "--in", str(template), "--export", str(idml)], variant_work, "edit")
        if result.get("error"):
            raise ValueError("template editing command failed")
        reopened = execute_json([str(binary), "run", *fonts, "--in", str(idml), "--cmd", "document.inspect", "--export", str(preview)], variant_work, "reopen")
        run_renderer(renderer, idml, variant_work / "analysis.json", variant_work, font_dir)
        verified = read_report(variant_work / "analysis.json")
        items = verified["pages"][0]["elements"]
        named = {e["name"]: e for e in items if e.get("name", "").startswith("H_")}
        for slot in active:
            item = named.get("H_AD_" + slot["slot_id"])
            if item is None or max(abs(a - b) for a, b in zip(item["bounds_pt"], slot["bounds_pt"])) > EPS or not item["layout"]["item_locked"]:
                raise ValueError("ad reservation did not survive IDML round trip")
        actual_ads = [e for e in items if e.get("name", "").startswith("H_AD_")]
        if len(actual_ads) != len(active) or reopened["pageCount"] != 1:
            raise ValueError("variant reopened with wrong ad/page count")
        for item in items:
            if item["kind"] == "text" and any(intersect(item["bounds_pt"], ad) for ad in active_bounds):
                raise ValueError("article frame overlaps a reserved ad")
        new_articles = [e for e in items if e.get("name", "").startswith("H_ARTICLE_")]
        if len(new_articles) != len(article_rects):
            raise ValueError("reclaimed article frames were lost during export")
        for i, expected in enumerate(article_rects, 1):
            item = named[f"H_ARTICLE_{i:03}"]
            if max(abs(a - b) for a, b in zip(item["bounds_pt"], expected)) > EPS:
                raise ValueError("reclaimed article geometry changed during export")
        entry = {"variant_id": variant_id, "active_ad_slots": [s["slot_id"] for s in active],
            "inactive_ad_slots": [s["slot_id"] for s in slots if s not in active],
            "reserved_regions_pt": active_bounds, "reclaimed_article_frames_pt": freed,
            "reclaimed_article_area_pt2": union_area(freed), "idml": f"{variant_id}/template.idml", "preview": f"{variant_id}/template.png",
            "article_style": {"paragraph": para, "character": char}, "verified": True,
            **{key: selection[key] for key in ("basis", "independent_issues", "source_units", "issue_share", "eligible_issue_count") if key in selection}}
        write_json(folder / "template.json", entry | {"actual_ad_items": actual_ads, "actual_new_article_items": new_articles})
        entries.append(entry)
        print(variant_id, "ads", len(active), "reclaimed frames", len(freed), flush=True)
    if file_hash(template) != source_hash:
        raise ValueError("base template changed during generation")
    index = {"schema_version": 1, "page_number": page_number, "source_library": str(library_index), "base_template": str(template), "base_sha256": source_hash,
             "slot_count": len(slots), "variant_count": len(entries), "slots": slots, "variants": entries,
             "selection_policy": {"max_templates": max_templates, "min_independent_issues_for_new_ad_template": 2,
                                  "min_share_of_analyzed_issues": .2,
                                  "enumerate_unobserved_combinations": False}, "deferred_observations": deferred,
             "limitations": ["Slots are metadata candidates from preserved original pages; unlabelled/parent-page ads need review.",
                             "Only blank, unlocked document-page frames are adapted; fixed text and parent content are retained.",
                             "Reclaimed column frames are editable space, not a finished article layout or a quality score."]}
    write_json(run / "index.json", index)
    lines = [f"# {page_number}면 광고 조합 템플릿", "", f"원본에서 찾은 광고 자리 {len(slots)}개 · 대표 템플릿 {len(entries)}개.",
             f"광고 없음 1개와 두 호 이상·분석 호의 20% 이상에서 반복된 광고 배치만 생성합니다(최대 {max_templates}개). 드문 배치는 index.json에 관찰로 남깁니다.",
             "광고 이름은 ad-slots.json의 원본 좌표·파일명 근거로 확인하세요. 이번 호에 실릴 광고 조합을 선택합니다.", "",
             "| 조합 | 포함 광고 자리 | IDML | 미리보기 |", "|---|---|---|---|"]
    lines += [f"| {e['variant_id']} | {', '.join(e['active_ad_slots']) or '없음'} | [템플릿]({e['idml']}) | [PNG]({e['preview']}) |" for e in entries]
    (run / "README.md").write_text("\n".join(lines) + "\n", encoding="utf-8")
    run = publish_run(run, output)
    write_json(output / "latest.json", {"run": run.name, "index": f"{run.name}/index.json", "readme": f"{run.name}/README.md"})
    (output / "README.md").write_text(f"[최신 광고 조합 템플릿]({run.name}/README.md)\n", encoding="utf-8")
    return run, index


def resolve_page_inputs(library, page_number=None, examples=None, template=None):
    if (examples is None) != (template is None):
        raise ValueError("provide both --examples and --template, or select --page from the library")
    if examples is not None:
        actual = read_json(examples)["page_number"]
        if page_number is not None and actual != page_number:
            raise ValueError("selected page differs from examples")
        return actual, examples.resolve(strict=True), template.resolve(strict=True)
    if isinstance(page_number, bool) or not isinstance(page_number, int) or not 1 <= page_number <= 9999:
        raise ValueError("choose a printed page with --page (for example --page 23)")
    run, index = resolve_library(library)
    value = read_json(index)
    guide_index = inside(run, value.get("page_guides_path", "page-guides/index.json"))
    guides = read_json(guide_index)
    entry = next((p for p in guides["pages"] if p["page_number"] == page_number), None)
    if entry is None or entry.get("idml_template_status") != "ready":
        raise ValueError("the selected page has no ready template in the current library")
    return page_number, inside(guide_index.parent, entry["examples_path"]), inside(guide_index.parent, entry["idml_path"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--library", type=Path, default=ROOT / "outputs/editorial-library")
    parser.add_argument("--page", type=int, help="printed page to load directly from the current analysis library")
    parser.add_argument("--examples", type=Path)
    parser.add_argument("--template", type=Path)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--font-dir", type=Path, default=ROOT / "test/fonts")
    parser.add_argument("--cli", type=Path)
    parser.add_argument("--renderer", type=Path)
    parser.add_argument("--max-templates", type=int, choices=(2, 3, 4), default=4)
    args = parser.parse_args()
    try:
        page, examples, template = resolve_page_inputs(args.library, args.page, args.examples, args.template)
        output = args.output or TMP_ROOT / f"ad-templates/{page:04}"
        run, index = build(args.library, examples, template, output, cli=args.cli, renderer=args.renderer, font_dir=args.font_dir, max_templates=args.max_templates)
        print(f"{index['slot_count']} slots / {index['variant_count']} variants: {run / 'README.md'}")
        return 0
    except (OSError, ValueError, KeyError, TypeError, RecursionError) as error:
        print(f"error: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
