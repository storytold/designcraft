"""Resolve printed page numbers from source paths and explicit, inspectable evidence.

Document-page order is always retained; it is never silently used as a printed page number.
"""

from __future__ import annotations

from pathlib import PurePosixPath
import re

MAX_PAGE_NUMBER = 9999
DATELINE = re.compile(r"\d{4}년\s*\d{1,2}월\s*\d{1,2}일[^\n]{0,100}호")


def declared_numbers(relative: str) -> list[int]:
    path = PurePosixPath(relative.replace("\\", "/"))
    for part in (path.stem, *reversed(path.parts[1:-1])):
        label = re.sub(r"\s*폴더$", "", part).strip()
        if not re.fullmatch(r"\d{1,4}\s*면?(?:\s*[,·~\-]\s*\d{1,4}\s*면?)*", label):
            continue
        if "~" in label or "-" in label:
            match = re.fullmatch(r"(\d{1,4})\s*면?\s*[~\-]\s*(\d{1,4})\s*면?", label)
            if not match:
                return []
            first, last = map(int, match.groups())
            numbers = list(range(first, last + 1)) if 0 < first <= last < first + 1000 else []
        else:
            numbers = [int(value) for value in re.findall(r"\d{1,4}", label)]
        return numbers if numbers and all(0 < n <= MAX_PAGE_NUMBER for n in numbers) and len(set(numbers)) == len(numbers) else []
    return []


def auxiliary_candidate(page: dict, stories: dict) -> bool:
    elements = page["elements"]
    if not elements:
        return True
    if len(elements) > 2:
        return False
    for element in elements:
        if element.get("kind") != "text":
            return False
        story = stories.get(element.get("story_id"), {})
        text = story.get("text_excerpt", "").strip()
        # An excerpt alone cannot establish that the complete story is only a dateline.
        if story.get("text_excerpt_truncated") or story.get("text_bytes", 0) > len(story.get("text_excerpt", "").encode("utf-8")):
            return False
        if text and not DATELINE.fullmatch(text):
            return False
    return True


def folios(page: dict, stories: dict) -> list[dict]:
    found = []
    width, height = page["width_pt"], page["height_pt"]
    for element in page["elements"]:
        if element.get("kind") != "text":
            continue
        story = stories.get(element.get("story_id"), {})
        value = story.get("text_excerpt", "").strip()
        if not re.fullmatch(r"\d{1,4}", value) or story.get("text_excerpt_truncated"):
            continue
        if story.get("text_bytes", 0) > len(story.get("text_excerpt", "").encode("utf-8")):
            continue
        x0, y0, x1, y1 = element["bounds_pt"]
        if (0 <= x0 < x1 <= width and 0 <= y0 < y1 <= height and y1 - y0 <= height * .06
                and (y1 <= height * .15 or y0 >= height * .85) and 0 < int(value) <= MAX_PAGE_NUMBER):
            found.append({"number": int(value), "item_id": element["item_id"], "story_id": element["story_id"], "bounds_pt": element["bounds_pt"]})
    return found


def resolve_pages(report: dict, relative: str) -> list[dict]:
    pages = report["pages"]
    stories = {s["story_id"]: s for s in report["stories"]}
    declared = declared_numbers(relative)
    auxiliary = [auxiliary_candidate(p, stories) for p in pages]
    content = [i for i, flag in enumerate(auxiliary) if not flag]
    observed = [folios(p, stories) for p in pages]
    assignments = {}
    method = None
    # A numbered one-page file remains a numbered example even when no elements were extracted.
    if declared and len(pages) == len(declared):
        assignments = dict(enumerate(declared))
        method = "source_path_page_order"
    elif declared and len(content) == len(declared):
        assignments = dict(zip(content, declared))
        method = "source_path_after_auxiliary_filter"
    else:
        for i, matches in enumerate(observed):
            candidates = {v["number"] for v in matches if v["number"] in declared}
            if len(candidates) == 1:
                assignments[i] = next(iter(candidates))
        method = "source_path_and_folio"
    # Duplicate printed numbers inside a source are ambiguous without an explicit override.
    duplicated = {n for n in assignments.values() if list(assignments.values()).count(n) > 1}
    result = []
    for i in range(len(pages)):
        number = assignments.get(i)
        visible = {f["number"] for f in observed[i]}
        conflict = number is not None and (number in duplicated or bool(visible and visible != {number}))
        if conflict:
            number = None
        status = ("corroborated" if visible == {number} else "path_assigned") if number is not None else (
            "conflict" if conflict else "auxiliary_candidate" if auxiliary[i] else "unresolved")
        result.append({"page_number": number, "status": status,
                       "method": method if number is not None else None,
                       "document_page_index": i + 1, "source_path_numbers": declared,
                       "observed_folios": observed[i], "auxiliary_candidate": auxiliary[i],
                       "requires_review": status != "corroborated",
                       "note": "Path order and metadata-only page filtering are explicit mapping assumptions, not a confirmed newspaper taxonomy."})
    return result
