#!/usr/bin/env python3
"""User-authored newspaper rules, page overrides and source-format checks."""

from __future__ import annotations

import argparse
from collections import defaultdict
import hashlib
import json
import math
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parents[1]
sys.pycache_prefix = sys.pycache_prefix or str(ROOT / "tmp/pycache")

if __package__:
    from .build_editing_context import MAX_JSON, cell, inside, parse_json, read_json, resolve_library
    from .workspace_paths import TMP_ROOT, new_workspace, publish_run
else:
    from build_editing_context import MAX_JSON, cell, inside, parse_json, read_json, resolve_library
    from workspace_paths import TMP_ROOT, new_workspace, publish_run

PAGE_FIELDS = {"width_pt", "height_pt", "margins.top", "margins.bottom", "margins.inside", "margins.outside",
               "column_guides.count", "column_guides.gutter"}
STYLE_FIELDS = {"font_family", "font_style", "font_size_pt", "leading", "auto_leading_ratio",
                "tracking_per_thousand_em", "horizontal_scale", "vertical_scale", "alignment",
                "left_indent_pt", "right_indent_pt", "first_line_indent_pt", "space_before_pt", "space_after_pt"}
MAX_RULES = 512
MAX_POLICY_FACTS = 2048
MAX_TEXT_BYTES = 256 * 1024
DEFAULT_POLICY_PATH = ROOT / "corpus/editorial-rules.txt"
MISSING = object()


def default_policy_path():
    return DEFAULT_POLICY_PATH if DEFAULT_POLICY_PATH.is_file() else None


def strip_policy_comments(data):
    """Remove // and /* */ comments while preserving strings and JSON error line positions."""
    parts, start, index, comments, quoted = [], 0, 0, 0, False
    while index < len(data):
        char = data[index]
        if quoted:
            if char == "\\":
                index += 2
                continue
            if char == '"':
                quoted = False
        elif char == '"':
            quoted = True
        elif data.startswith("//", index) or data.startswith("/*", index):
            comments += 1
            if comments > 10_000:
                raise ValueError("policy exceeds 10000 comments")
            if data[index + 1] == "/":
                end = data.find("\n", index + 2)
                end = len(data) if end == -1 else end
            else:
                end = data.find("*/", index + 2)
                if end == -1:
                    raise ValueError("unterminated policy block comment")
                end += 2
            parts.extend((data[start:index], re.sub(r"[^\r\n]", " ", data[index:end])))
            start = index = end
            continue
        index += 1
    parts.append(data[start:])
    return "".join(parts)


def read_policy(path, newspaper=None):
    """Preserve one user instruction per text line; retain explicit JSON/JSONC compatibility."""
    plain = path.suffix.lower() == ".txt"
    if not plain and path.suffix.lower() not in {".json", ".jsonc"}:
        raise ValueError("policy input must be .txt, .json or .jsonc")
    limit = MAX_TEXT_BYTES if plain else MAX_JSON
    with path.open("rb") as stream:
        data = stream.read(limit + 1)
    if len(data) > limit:
        raise ValueError("text policy exceeds 256 KiB" if plain else "policy exceeds 32 MiB")
    text = data.decode("utf-8-sig")
    if not plain:
        return parse_json(strip_policy_comments(text))
    if not isinstance(newspaper, str) or not newspaper.strip():
        raise ValueError("text policy requires the selected newspaper context")
    policy = empty_policy(newspaper)
    policy["instructions"] = []
    for line_number, line in enumerate(text.splitlines(), 1):
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        if len(line) > 4096:
            raise ValueError("each text rule must be at most 4096 characters")
        if len(policy["instructions"]) >= MAX_RULES:
            raise ValueError("policy exceeds 512 rules")
        policy["instructions"].append({"id": f"user-line-{line_number}", "text": line, "line_number": line_number})
    return policy


def canonical(value):
    return json.dumps(value, sort_keys=True, ensure_ascii=False, separators=(",", ":"), allow_nan=False)


def comparable(value):
    if isinstance(value, float):
        if not math.isfinite(value):
            raise ValueError("non-finite editorial rule value")
        value = round(value, 4)
        return int(value) if value.is_integer() else value
    if isinstance(value, dict):
        return {k: comparable(v) for k, v in value.items()}
    return value


def fingerprint(value):
    return hashlib.sha256(canonical(value).encode("utf-8")).hexdigest()


def page_number(value):
    if isinstance(value, bool) or not isinstance(value, int) or not 1 <= value <= 9999:
        raise ValueError("printed page number must be 1-9999")
    return value


def field_value(value, field):
    for name in field.split("."):
        if not isinstance(value, dict) or name not in value:
            return MISSING
        value = value[name]
    return value


def selector_key(selector):
    return canonical(selector)


def validate_selector(selector):
    if not isinstance(selector, dict):
        raise ValueError("invalid policy selector")
    if selector == {"kind": "page"}:
        return selector
    if set(selector) != {"kind", "paragraph_style", "character_style"} or selector["kind"] != "style":
        raise ValueError("selector must be page or an exact paragraph/character style pair")
    if any(not isinstance(selector[k], str) or len(selector[k]) > 4096 for k in ("paragraph_style", "character_style")):
        raise ValueError("invalid policy style name")
    return selector


def validate_value(field, value, selector):
    allowed = PAGE_FIELDS if selector["kind"] == "page" else STYLE_FIELDS
    if field not in allowed:
        raise ValueError(f"unsupported editorial property: {field}")
    if field in {"font_family", "font_style", "alignment"}:
        if not isinstance(value, str) or not value.strip() or len(value) > 4096:
            raise ValueError(f"invalid text property: {field}")
    elif field == "leading":
        if value == {"kind": "auto"}:
            return
        if not isinstance(value, dict) or set(value) != {"kind", "value"} or value["kind"] != "points":
            raise ValueError("leading must be auto or points with a positive value")
        validate_value("font_size_pt", value["value"], {"kind": "style"})
    else:
        if isinstance(value, bool) or not isinstance(value, (int, float)) or not math.isfinite(value) or abs(value) > 1_000_000:
            raise ValueError(f"invalid numeric property: {field}")
        if field in {"width_pt", "height_pt", "font_size_pt", "horizontal_scale", "vertical_scale", "auto_leading_ratio"} and value <= 0:
            raise ValueError(f"property must be positive: {field}")
        if (field.startswith("margins.") or field == "column_guides.gutter") and value < 0:
            raise ValueError(f"property must be nonnegative: {field}")
        if field == "column_guides.count" and (not isinstance(value, int) or not 1 <= value <= 1000):
            raise ValueError("column count must be an integer from 1 to 1000")


def validate_policy(value, newspaper):
    required = {"schema_version", "newspaper", "global", "page_overrides"}
    if not isinstance(value, dict) or not required.issubset(value) or set(value) - required - {"instructions"}:
        raise ValueError("policy needs schema_version, newspaper, global and page_overrides")
    if type(value["schema_version"]) is not int or value["schema_version"] != 1 or value["newspaper"] != newspaper:
        raise ValueError("policy schema or newspaper does not match the analysis")
    if not isinstance(newspaper, str) or not newspaper.strip() or len(newspaper) > 256:
        raise ValueError("invalid newspaper")
    overrides = value["page_overrides"]
    if not isinstance(overrides, list) or len(overrides) > 1000:
        raise ValueError("policy allows at most 1000 page overrides")
    levels, numbers = [("global", value["global"])], set()
    for entry in overrides:
        if not isinstance(entry, dict) or set(entry) != {"page_number", "rules"}:
            raise ValueError("page override needs page_number and rules")
        number = page_number(entry["page_number"])
        if number in numbers:
            raise ValueError("duplicate page override")
        numbers.add(number)
        levels.append((str(number), entry["rules"]))
    instructions = value.get("instructions", [])
    if not isinstance(instructions, list) or len(instructions) > MAX_RULES:
        raise ValueError("policy exceeds 512 text rules")
    identifiers = set()
    for instruction in instructions:
        if not isinstance(instruction, dict) or set(instruction) != {"id", "text", "line_number"}:
            raise ValueError("invalid user text rule")
        identifier, line = instruction["id"], instruction["text"]
        if not isinstance(identifier, str) or not re.fullmatch(r"[a-zA-Z0-9_-]{1,80}", identifier) or identifier in identifiers:
            raise ValueError("duplicate or invalid text rule id")
        if not isinstance(line, str) or not line.strip() or len(line) > 4096 or "\n" in line or "\r" in line:
            raise ValueError("invalid text rule content")
        number = instruction["line_number"]
        if isinstance(number, bool) or not isinstance(number, int) or not 1 <= number <= MAX_TEXT_BYTES:
            raise ValueError("invalid text rule source line")
        identifiers.add(identifier)
    rule_count, fact_count = len(instructions), 0
    for _, rules in levels:
        if not isinstance(rules, list):
            raise ValueError("policy rules must be arrays")
        assigned = set()
        rule_count += len(rules)
        if rule_count > MAX_RULES:
            raise ValueError("policy exceeds 512 rules")
        for rule in rules:
            if not isinstance(rule, dict) or set(rule) != {"id", "approved", "selector", "properties", "reason"}:
                raise ValueError("rule needs id, approved, selector, properties and reason")
            identifier = rule["id"]
            if not isinstance(identifier, str) or not re.fullmatch(r"[a-zA-Z0-9_-]{1,80}", identifier) or identifier in identifiers:
                raise ValueError("duplicate or invalid policy rule id")
            identifiers.add(identifier)
            if not isinstance(rule["approved"], bool) or not isinstance(rule["reason"], str) or len(rule["reason"]) > 2048:
                raise ValueError("invalid approval or reason")
            if rule["approved"] and not rule["reason"].strip():
                raise ValueError("approved rules require a review reason")
            selector = validate_selector(rule["selector"])
            properties = rule["properties"]
            if not isinstance(properties, dict) or not properties or len(properties) > 32:
                raise ValueError("rule needs 1-32 properties")
            fact_count += len(properties)
            if fact_count > MAX_POLICY_FACTS:
                raise ValueError("policy exceeds 2048 property assignments")
            for field, expected in properties.items():
                validate_value(field, expected, selector)
                identity = selector_key(selector), field
                if rule["approved"] and identity in assigned:
                    raise ValueError("conflicting approved assignments in one policy level")
                if rule["approved"]:
                    assigned.add(identity)
    return value


def empty_policy(newspaper):
    return {"schema_version": 1, "newspaper": newspaper, "global": [], "page_overrides": []}


def resolve_policy(policy, number):
    page_number(number)
    policy = validate_policy(policy, policy.get("newspaper"))
    levels = [("global", policy["global"])]
    levels.extend(("page_override", p["rules"]) for p in policy["page_overrides"] if p["page_number"] == number)
    facts = {}
    for scope, rules in levels:
        for rule in rules:
            if not rule["approved"]:
                continue
            for field, expected in rule["properties"].items():
                identity = selector_key(rule["selector"]), field
                old = facts.get(identity)
                facts[identity] = {"selector": rule["selector"], "property": field, "expected": expected,
                                   "rule_id": rule["id"], "scope": scope, "reason": rule["reason"],
                                   "overridden_rule_id": old["rule_id"] if old else None}
    return {"schema_version": 1, "newspaper": policy["newspaper"], "page_number": number,
            "policy_sha256": fingerprint(policy), "rules": [facts[k] for k in sorted(facts)],
            "instructions": policy.get("instructions", []),
            "precedence": ["approved_global", "approved_page_override", "explicit_current_job_instruction_recorded_separately"],
            "observations_are_mandatory": False}


def write_layer(target, newspaper, page_numbers, policy_path=None, only_page=None):
    """Package only explicit user policy; never inspect formats or infer global rules."""
    if __package__:
        from .build_editorial_library import write_json
    else:
        from build_editorial_library import write_json
    policy = validate_policy(read_policy(policy_path, newspaper) if policy_path else empty_policy(newspaper), newspaper)
    numbers = list(page_numbers)
    if len(numbers) > 1000:
        raise ValueError("global policy allows at most 1000 target pages")
    numbers = sorted({page_number(n) for n in numbers})
    if only_page is not None:
        page_number(only_page)
    result = {"schema_version": 1, "newspaper": newspaper, "scope": "newspaper_wide", "rule_source": "user_only",
        "inference_enabled": False, "user_policy_provided": policy_path is not None, "policy": policy,
        "policy_sha256": fingerprint(policy),
        "summary": {"page_numbers": len(numbers), "user_global_rules": len(policy["global"]) + len(policy.get("instructions", [])),
                    "user_text_rules": len(policy.get("instructions", [])),
                    "approved_global_rules": sum(r["approved"] for r in policy["global"]) + len(policy.get("instructions", [])),
                    "approved_page_overrides": sum(r["approved"] for p in policy["page_overrides"] for r in p["rules"])},
        "limitations": ["Only rules explicitly supplied by the user can enter this layer. No global candidates or drafts are inferred from analysis.",
                        "Without a user policy, global rules and page overrides remain empty.",
                        "Reviewed rules do not edit IDML automatically; check source formats after editing and also inspect the PDF."]}
    write_json(target / "global-rules.json", result)
    for number in numbers:
        if only_page is None or only_page == number:
            write_json(target / f"pages/{number:04}/effective-rules.json", resolve_policy(policy, number))
    lines = [f"# {cell(newspaper)} — 전역 편집 규칙", "", "전역 규칙과 면별 예외는 사용자가 직접 추가합니다.",
             "분석 결과에서 전역 규칙·추천 후보·정책 초안을 자동으로 만들지 않습니다.", "",
             "사용자는 텍스트 파일에 한 줄당 규칙 하나를 작성합니다. 적힌 문장을 그대로 편집 지침으로 사용하세요.",
             "이미지 비율 등 자연어 규칙은 에이전트가 편집·PDF 검토에서 확인하고 규칙별 결과와 근거를 기록하세요.",
             "적용 순서: 사용자 전역 규칙 → 사용자 면별 예외 → 별도로 기록한 이번 작업의 명시적 지시.",
             "면별 rules.json의 과거 관찰은 전역 규칙으로 등록되거나 사용자 규칙을 덮어쓰지 않습니다.", "",
             "- [사용자 정책 스냅샷](global-rules.json)",
             "- 각 면의 `pages/면번호/effective-rules.json`에서 실제 적용 규칙과 예외의 출처를 확인하세요.", "",
             f"대상 면 {len(numbers)}개 · 사용자 전역 규칙 {result['summary']['user_global_rules']}개 · 승인된 전역 규칙 {result['summary']['approved_global_rules']}개.", "",
             "## 사용자가 작성한 문장 규칙", ""]
    for instruction in policy.get("instructions", []):
        lines.append(f"- {cell(instruction['text'])} (입력 {instruction['line_number']}행)")
    if not policy.get("instructions"):
        lines.append("등록된 문장 규칙이 없습니다.")
    levels = [("전역", policy["global"])] + [(f"{p['page_number']}면 예외", p["rules"]) for p in policy["page_overrides"]]
    structured = [(scope, rule) for scope, rules in levels for rule in rules if rule["approved"]]
    if structured:
        lines.extend(["", "## 수치로 지정한 규칙", "", "| 범위 | 규칙 ID | 대상 | 속성값 | 지정 이유 |", "|---|---|---|---|---|"])
        for scope, rule in structured:
            selector = rule["selector"]
            label = "지면" if selector["kind"] == "page" else selector["paragraph_style"] + " / " + selector["character_style"]
            lines.append(f"| {cell(scope)} | {cell(rule['id'])} | {cell(label)} | {cell(canonical(rule['properties']))} | {cell(rule['reason'])} |")
    content = "\n".join(lines) + "\n"
    if len(content.encode("utf-8")) > 512 * 1024:
        raise ValueError("global guide exceeds 512 KiB")
    (target / "global-guide.md").write_text(content, encoding="utf-8")
    return result


def build_layer(library, output, policy_path=None):
    if __package__:
        from .build_editorial_library import write_json
    else:
        from build_editorial_library import write_json
    source_run, library_path = resolve_library(library)
    output = output.resolve()
    if output == source_run or output in source_run.parents or source_run in output.parents:
        raise ValueError("global output and source library must be separate")
    index = read_json(library_path)
    guide_path = inside(source_run, index.get("page_guides_path", "page-guides/index.json"))
    guides = read_json(guide_path)
    entries = guides.get("pages")
    if guides.get("newspaper") != index.get("newspaper") or not isinstance(entries, list) or len(entries) > 1000:
        raise ValueError("invalid page-guide index or newspaper")
    numbers = []
    for entry in entries:
        if not isinstance(entry, dict):
            raise ValueError("invalid page-guide entry")
        number = page_number(entry.get("page_number"))
        if number in numbers:
            raise ValueError("duplicate printed page in guide index")
        numbers.append(number)
    if not numbers:
        raise ValueError("no mapped target pages for user policy")
    run, _ = new_workspace("editorial-policy")
    run.mkdir()
    layer = write_layer(run, index["newspaper"], numbers, policy_path)
    write_json(run / "index.json", {"schema_version": 1, "newspaper": index["newspaper"], "source_library": str(library_path),
        "source_guide_index_sha256": hashlib.sha256(guide_path.read_bytes()).hexdigest(), "global_rules_path": "global-rules.json",
        "global_guide_path": "global-guide.md", "rule_source": "user_only", "summary": layer["summary"],
        "pages": [{"page_number": n, "effective_rules_path": f"pages/{n:04}/effective-rules.json"} for n in sorted(numbers)]})
    (run / "README.md").write_text("# 사용자 전역 편집 규칙\n\n[전역 가이드](global-guide.md) · [색인](index.json)\n", encoding="utf-8")
    run = publish_run(run, output)
    write_json(output / "latest.json", {"run": run.name, "index": f"{run.name}/index.json", "global_rules": f"{run.name}/global-rules.json"})
    (output / "README.md").write_text(f"[최신 사용자 전역 편집 규칙]({run.name}/global-guide.md)\n", encoding="utf-8")
    return run, layer


def check_report(layer, report, number, page_index=1):
    policy = validate_policy(layer.get("policy"), layer.get("newspaper"))
    effective = resolve_policy(policy, number)
    if isinstance(page_index, bool) or not isinstance(page_index, int) or not 1 <= page_index <= len(report["pages"]):
        raise ValueError("analysis page-index is one-based and must exist")
    page = report["pages"][page_index - 1]
    results, by_style = [], defaultdict(list)
    for fact in effective["rules"]:
        result = fact | {"checked_values": 0, "violation_count": 0, "unresolved_values": 0, "evidence": []}
        results.append(result)
        if fact["selector"]["kind"] == "style":
            s = fact["selector"]
            by_style[(s["paragraph_style"], s["character_style"])].append(result)
    def check(result, actual, evidence):
        if actual is MISSING:
            result["unresolved_values"] += 1
            return
        result["checked_values"] += 1
        if canonical(comparable(actual)) != canonical(comparable(result["expected"])):
            result["violation_count"] += 1
            if len(result["evidence"]) < 16:
                result["evidence"].append(evidence | {"actual": actual})
    for result in results:
        if result["selector"]["kind"] == "page":
            check(result, field_value(page, result["property"]), {"document_page_index": page_index})
    items = {e.get("item_id") for e in page["elements"] if e.get("kind") == "text"}
    total_spans = total_frames = 0
    for story in report["stories"]:
        frames = story.get("frame_ids", [])
        if not isinstance(frames, list):
            raise ValueError("invalid analysis story frames")
        total_frames += len(frames)
        if total_frames > 50_000 or len(page["elements"]) > 50_000:
            raise ValueError("policy check exceeds 50000 frame references/elements")
        local = bool(frames) and set(frames).issubset(items)
        touches = any(frame in items for frame in frames)
        if not touches:
            continue
        for span in story["spans"]:
            total_spans += 1
            if total_spans > 50_000:
                raise ValueError("policy check exceeds 50000 spans")
            selected = by_style.get((span.get("paragraph_style"), span.get("character_style")), [])
            for result in selected:
                if not local:
                    result["unresolved_values"] += 1
                else:
                    check(result, field_value(span.get("format"), result["property"]),
                          {"story_id": story.get("story_id"), "paragraph_index": span.get("paragraph_index"), "range": span.get("range")})
    for result in results:
        result["status"] = ("failed" if result["violation_count"] else "incomplete" if result["unresolved_values"] else
                            "passed" if result["checked_values"] else "not_observed")
    violations = sum(r["violation_count"] for r in results)
    incomplete = sum(r["status"] in {"incomplete", "not_observed"} for r in results)
    manual = [rule | {"status": "not_checked", "verification": "agent_editing_and_visual_review"} for rule in effective["instructions"]]
    status = ("failed" if violations else "incomplete" if incomplete else "manual_review_required" if manual else
              "no_approved_rules" if not results else "passed")
    return {"schema_version": 1, "newspaper": policy["newspaper"], "page_number": number, "document_page_index": page_index,
            "policy_sha256": effective["policy_sha256"], "status": status, "violation_count": violations,
            "incomplete_rules": incomplete, "results": results, "manual_review": manual, "analysis_warnings": report.get("warnings", []),
            "limitations": ["Checks resolved source formats and page properties, not rendered glyphs, font availability, semantic roles or PDF quality.",
                            "Shared/unlocalized stories and missing style matches cannot be certified as compliant.",
                            "Natural-language instructions require agent verification; this checker does not infer or certify their meaning.",
                            "Current-job user exceptions must be recorded separately; this report checks the saved shared policy."]}


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    build = commands.add_parser("build", help="package explicit user rules for the selected library; no global inference")
    build.add_argument("--library", type=Path, default=ROOT / "outputs/editorial-library")
    build.add_argument("--output", type=Path, required=True)
    build.add_argument("--policy", type=Path, default=default_policy_path(), help="user rules; defaults to corpus/editorial-rules.txt when present")
    check = commands.add_parser("check", help="check edited native analysis against the approved policy snapshot")
    check.add_argument("--rules", type=Path, required=True, help="global-rules.json from the selected analysis/global bundle")
    check.add_argument("--analysis", type=Path, required=True)
    check.add_argument("--page", type=int, required=True, help="actual printed page number")
    check.add_argument("--page-index", type=int, default=1, help="one-based internal analysis page; default 1 for a single-page template")
    check.add_argument("--output", type=Path, required=True, help="check report under repository tmp/")
    args = parser.parse_args(argv)
    try:
        if args.command == "build":
            run, layer = build_layer(args.library, args.output, args.policy)
            print(f"Global rules: {run / 'global-guide.md'}")
            print(json.dumps(layer["summary"], ensure_ascii=False))
            return 0
        if __package__:
            from .build_editorial_library import read_report, write_json
        else:
            from build_editorial_library import read_report, write_json
        output = args.output.resolve()
        if not output.is_relative_to(TMP_ROOT.resolve()) or output in {args.rules.resolve(), args.analysis.resolve()}:
            raise ValueError("policy check output must be a separate file under repository tmp/")
        result = check_report(read_json(args.rules), read_report(args.analysis), args.page, args.page_index)
        write_json(output, result)
        print(f"{result['status']}: {result['violation_count']} violations; {output}")
        return 0 if result["status"] == "passed" else 1 if result["status"] == "failed" else 2
    except (OSError, ValueError, KeyError, TypeError, AttributeError, RecursionError, OverflowError) as error:
        print(f"error: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
