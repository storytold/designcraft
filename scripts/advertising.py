"""Bounded advertising observations; metadata hints never certify absence or ownership."""

from __future__ import annotations

import hashlib
import json
import math
import re

MAX_REGIONS = 512
AD_WORD = re.compile(r"광고|(?<![a-z0-9])(?:ad|ads|advert|advertisement|advertising)(?![a-z0-9])", re.IGNORECASE)


def number(value):
    if isinstance(value, bool) or not isinstance(value, (int, float)) or not math.isfinite(value) or abs(value) > 1e9:
        raise ValueError("invalid advertising geometry")
    return value


def union_area(rectangles):
    """Exact axis-aligned rectangle union, bounded by MAX_REGIONS (no double counting)."""
    if len(rectangles) > MAX_REGIONS:
        raise ValueError("advertising region limit exceeded")
    xs = sorted({r[i] for r in rectangles for i in (0, 2)})
    area = 0.0
    for left, right in zip(xs, xs[1:]):
        intervals = sorted((r[1], r[3]) for r in rectangles if r[0] < right and r[2] > left)
        height, end = 0.0, -math.inf
        for top, bottom in intervals:
            height += max(0, bottom - max(top, end))
            end = max(end, bottom)
        area += (right - left) * height
    return area


def observe_advertising(page, reviewed_ids=None):
    width, height = number(page["width_pt"]), number(page["height_pt"])
    if width <= 0 or height <= 0 or len(page["elements"]) > 50_000:
        raise ValueError("invalid advertising page or element limit")
    ids = [e["item_id"] for e in page["elements"]]
    if any(isinstance(i, bool) or not isinstance(i, int) or i < 0 for i in ids) or len(set(ids)) != len(ids):
        raise ValueError("invalid advertising item IDs")
    reviewed = reviewed_ids is not None
    if reviewed:
        if not isinstance(reviewed_ids, list) or len(reviewed_ids) > MAX_REGIONS or any(isinstance(i, bool) or not isinstance(i, int) for i in reviewed_ids):
            raise ValueError("invalid reviewed advertising item IDs")
        selected = set(reviewed_ids)
        if len(selected) != len(reviewed_ids) or not selected.issubset(ids):
            raise ValueError("advertising map has duplicate or absent page item IDs")
    regions, count = [], 0
    for element in page["elements"]:
        evidence = []
        layout = element.get("layout") or {}
        if not isinstance(layout, dict):
            raise ValueError("invalid advertising layout metadata")
        graphic = layout.get("graphic") or {}
        if not isinstance(graphic, dict):
            raise ValueError("invalid advertising graphic metadata")
        labels = {"name": element.get("name"), "object_style": element.get("object_style"),
                  **{field: graphic.get(field) for field in ("asset_name", "source_link", "source_link_relative")}}
        for field, value in labels.items():
            if value is not None and (not isinstance(value, str) or len(value) > 4096):
                raise ValueError("invalid advertising source label")
            if value and AD_WORD.search(value):
                evidence.append({"field": field, "value": value})
        if not (element["item_id"] in selected if reviewed else evidence):
            continue
        count += 1
        if len(regions) >= MAX_REGIONS:
            continue
        bounds = element["bounds_pt"]
        if not isinstance(bounds, list) or len(bounds) != 4:
            raise ValueError("invalid advertising bounds")
        x0, y0, x1, y1 = map(number, bounds)
        if x1 < x0 or y1 < y0:
            raise ValueError("inverted advertising bounds")
        clipped = [max(0, min(width, x0)), max(0, min(height, y0)), max(0, min(width, x1)), max(0, min(height, y1))]
        regions.append({"item_id": element["item_id"], "kind": element["kind"], "bounds_pt": list(bounds),
                        "clipped_bounds_pt": clipped, "bounds_normalized": [round(v / (width if i % 2 == 0 else height), 4) for i, v in enumerate(clipped)],
                        "status": "user_reviewed" if reviewed else "metadata_candidate", "evidence": evidence})
    truncated = count > MAX_REGIONS
    presence = ("confirmed_present" if count else "confirmed_absent") if reviewed else ("candidate_present" if count else "unknown")
    area = None if truncated or (not reviewed and not count) else union_area([r["clipped_bounds_pt"] for r in regions])
    ratio = area / (width * height) if area is not None else None
    signature = [presence, sorted({tuple(r["bounds_normalized"]) for r in regions})]
    condition = "ad-" + hashlib.sha256(json.dumps(signature, separators=(",", ":")).encode()).hexdigest()[:20]
    return {"schema_version": 1, "presence": presence, "reviewed": reviewed, "region_count": count, "regions": regions,
            "area_pt2": area, "page_area_pt2": width * height, "coverage_ratio": ratio,
            "non_advertising_area_ratio": 1 - ratio if ratio is not None else None,
            "area_basis": "trim_page_clipped_frame_aabb_union", "layout_condition_id": None if truncated else condition,
            "truncated": truncated,
            "limitations": ["Metadata matches are advertising candidates; no match does not certify an ad-free page.",
                            "AABB area is approximate for rotation/clipping; parent-page and unobserved items are excluded.",
                            "Remaining page area includes margins, headers and other content; it is not certified article capacity.",
                            "A reviewed item list is the user's complete advertising selection for this page; [] explicitly confirms absence."]}


def read_ad_assignments(value, sources):
    if value is None:
        return {}
    if not isinstance(value, dict):
        raise ValueError("invalid ad map")
    assignments = value.get("assignments")
    if value.get("schema_version") != 1 or not isinstance(assignments, list) or len(assignments) > 1000:
        raise ValueError("ad map needs schema_version 1 and at most 1000 assignments")
    sources = {s["document_id"]: s for s in sources}
    result = {}
    for entry in assignments:
        if not isinstance(entry, dict):
            raise ValueError("invalid ad map entry")
        doc, page, items = entry.get("document_id"), entry.get("document_page_index"), entry.get("ad_item_ids")
        if not isinstance(doc, str) or doc not in sources or entry.get("source_sha256") != sources[doc]["sha256"]:
            raise ValueError("ad map source is unknown or source SHA-256 changed")
        if isinstance(page, bool) or not isinstance(page, int) or not 1 <= page <= 1000:
            raise ValueError("invalid ad map page index")
        if not isinstance(items, list) or len(items) > MAX_REGIONS or any(isinstance(i, bool) or not isinstance(i, int) or i < 0 for i in items):
            raise ValueError("invalid ad map item IDs")
        if (doc, page) in result or len(set(items)) != len(items):
            raise ValueError("duplicate ad map assignment or item ID")
        result[doc, page] = items
    return result
