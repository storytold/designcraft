"""Bounded separator/letter clearance evidence; no editorial rules are approved here."""

from __future__ import annotations

import math

MAX_WORK = 1_000_000
MAX_SEPARATORS = 2048
MAX_CLEARANCES = 10_000
MAX_INK_BOXES = 200_000
MAX_LIBRARY_RECORDS = 100_000


def rectangle(value):
    if not isinstance(value, list) or len(value) != 4:
        raise ValueError("invalid separator/text rectangle")
    if any(isinstance(v, bool) or not isinstance(v, (float, int)) or not math.isfinite(v) or abs(v) > 1e9 for v in value):
        raise ValueError("invalid separator/text geometry")
    if value[2] < value[0] or value[3] < value[1]:
        raise ValueError("inverted separator/text rectangle")
    return value


def new_budget():
    return {"work": 0, "separators": 0, "clearances": 0, "ink_boxes": 0, "truncated": False}


def source_id(value):
    if isinstance(value, bool) or not isinstance(value, int) or not 0 <= value <= 2**63 - 1:
        raise ValueError("invalid separator source identifier")
    return value


def separator(element, native_available):
    if element.get("kind") != "shape":
        return None
    value = element.get("separator")
    if value is not None:
        if not isinstance(value, dict) or value.get("orientation") not in {"horizontal", "vertical"}:
            raise ValueError("invalid native separator orientation")
        rect = rectangle(value.get("paint_bounds_pt"))
        points = value.get("centerline_pt")
        if not isinstance(points, list) or len(points) != 2 or any(not isinstance(p, list) or len(p) != 2 for p in points):
            raise ValueError("invalid separator centerline")
        rectangle([min(p[0] for p in points), min(p[1] for p in points), max(p[0] for p in points), max(p[1] for p in points)])
        edge = value.get("edge")
        if edge not in {None, "top", "bottom", "left", "right"}:
            raise ValueError("invalid separator border edge")
        return {"item_id": source_id(element["item_id"]), "orientation": value["orientation"], "centerline_pt": points, "edge": edge,
                "paint_bounds_pt": rect, "source": value.get("source"), "paint_edge_known": True,
                "status": "native_frame_border_candidate" if edge else "native_separator_candidate", "source_scope": "document_page"}
    if native_available:
        return None
    rect = rectangle(element["bounds_pt"])
    width, height = rect[2] - rect[0], rect[3] - rect[1]
    if max(width, height) < 12 or min(width, height) > 3 or max(width, height) < min(width, height) * 10:
        return None
    horizontal = width >= height
    center = [[rect[0], (rect[1] + rect[3]) / 2], [rect[2], (rect[1] + rect[3]) / 2]] if horizontal else [
        [(rect[0] + rect[2]) / 2, rect[1]], [(rect[0] + rect[2]) / 2, rect[3]]]
    return {"item_id": source_id(element["item_id"]), "orientation": "horizontal" if horizontal else "vertical", "centerline_pt": center,
            "paint_bounds_pt": rect, "source": "legacy_thin_shape_aabb", "paint_edge_known": False,
            "status": "geometry_only_candidate", "source_scope": "document_page", "edge": None}


def clearance(rule, box, orientation):
    along, normal = (0, 1) if orientation == "horizontal" else (1, 0)
    if min(rule[along + 2], box[along + 2]) <= max(rule[along], box[along]):
        return None
    before, after = ("above", "below") if orientation == "horizontal" else ("left", "right")
    if box[normal + 2] <= rule[normal]:
        return before, rule[normal] - box[normal + 2]
    if box[normal] >= rule[normal + 2]:
        return after, box[normal] - rule[normal + 2]
    return "overlap", -(min(rule[normal + 2], box[normal + 2]) - max(rule[normal], box[normal]))


def observe_page(page, number, native_available=False, budget=None):
    budget = new_budget() if budget is None else budget
    start = budget["work"]
    separators, frames = [], []
    for element in page["elements"]:
        candidates = [separator(element, native_available)]
        borders = element.get("border_edges", [])
        if not isinstance(borders, list) or len(borders) > 4:
            raise ValueError("invalid rectangular border edges")
        candidates.extend(separator({"kind": "shape", "item_id": element["item_id"], "separator": edge}, True) for edge in borders)
        for candidate in candidates:
            if candidate is None:
                continue
            if budget["separators"] >= MAX_SEPARATORS:
                budget["truncated"] = True
            else:
                budget["separators"] += 1
                separators.append(candidate)
        if element.get("kind") == "text":
            box = rectangle(element["bounds_pt"])
            rendered = element.get("rendered") or {}
            if not isinstance(rendered, dict):
                raise ValueError("invalid rendered text geometry")
            boxes = rendered.get("glyph_ink_bounds_pt")
            complete = rendered.get("glyph_ink_bounds_complete", False)
            if not isinstance(complete, bool):
                raise ValueError("invalid glyph geometry completeness")
            if boxes is not None:
                if not isinstance(boxes, list) or len(boxes) + budget["ink_boxes"] > MAX_INK_BOXES:
                    raise ValueError("separator measurement exceeds 200000 glyph boxes")
                budget["ink_boxes"] += len(boxes)
                for ink in boxes:
                    rectangle(ink)
            search = box[:]
            for ink in boxes or []:
                search = [min(search[0], ink[0]), min(search[1], ink[1]), max(search[2], ink[2]), max(search[3], ink[3])]
            frames.append((source_id(element["item_id"]), box, boxes, complete, search))
    parents = page.get("parent_separators", [])
    if not isinstance(parents, list) or len(parents) > 50_000:
        raise ValueError("invalid parent separator list")
    for value in parents:
        if not isinstance(value, dict) or value.get("source_scope") != "parent_page":
            raise ValueError("invalid parent separator scope")
        candidate = separator({"kind": "shape", "item_id": value.get("item_id"), "separator": value}, True)
        candidate["source_scope"] = "parent_page"
        candidate["parent_spread_index_0based"] = source_id(value.get("parent_spread_index_0based"))
        candidate["parent_page_index_0based"] = source_id(value.get("parent_page_index_0based"))
        if budget["separators"] >= MAX_SEPARATORS:
            budget["truncated"] = True
            break
        budget["separators"] += 1
        separators.append(candidate)
    records = []
    def spend():
        if budget["work"] >= MAX_WORK or budget["clearances"] >= MAX_CLEARANCES:
            budget["truncated"] = True
            return False
        budget["work"] += 1
        return True
    for rule in separators:
        for item, frame, boxes, complete, search in frames:
            if not spend():
                break
            frame_gap = clearance(rule["paint_bounds_pt"], frame, rule["orientation"])
            if clearance(rule["paint_bounds_pt"], search, rule["orientation"]) is None:
                continue
            selected = {}
            for index, box in enumerate(boxes or []):
                if not spend():
                    break
                gap = clearance(rule["paint_bounds_pt"], box, rule["orientation"])
                if gap is not None and (gap[0] not in selected or gap[1] < selected[gap[0]][0]):
                    selected[gap[0]] = (gap[1], index, box)
            base = {"separator_item_id": rule["item_id"], "text_item_id": item, "orientation": rule["orientation"],
                    "edge": rule.get("edge"), "separator_source": rule.get("source"),
                    "separator_source_scope": rule["source_scope"],
                    "frame_clearance_pt": round(max(0, frame_gap[1]), 4) if frame_gap else None,
                    "frame_overlaps_rule": frame_gap is not None and frame_gap[0] == "overlap",
                    "frame_bounds_pt": frame, "paint_edge_known": rule["paint_edge_known"]}
            if not selected and frame_gap is not None:
                records.append(base | {"side": frame_gap[0], "glyph_clearance_pt": None, "glyph_index": None, "glyph_bounds_pt": None,
                    "status": "no_visible_glyphs" if boxes == [] and complete else "glyph_unmeasured", "measurement_complete": False})
                budget["clearances"] += 1
            for side, (gap, index, box) in sorted(selected.items()):
                if budget["clearances"] >= MAX_CLEARANCES:
                    budget["truncated"] = True
                    break
                valid = complete and rule["paint_edge_known"] and not budget["truncated"]
                records.append(base | {"side": side, "glyph_clearance_pt": round(gap, 4), "glyph_index": index,
                    "glyph_bounds_pt": box, "measurement_complete": valid,
                    "status": "measured_glyph_outline_aabb" if valid else "partial_glyph_measurement"})
                budget["clearances"] += 1
            if budget["truncated"]:
                break
        if budget["truncated"]:
            break
    return {"schema_version": 1, "document_page_index": number, "native_separator_evidence": native_available,
            "separators": separators, "text_clearances": records,
            "measurement": "perpendicular gap from separator paint AABB to projected glyph-outline AABB; negative means AABB overlap",
            "limits": {"comparisons": budget["work"] - start, "maximum_document_comparisons": MAX_WORK, "truncated": budget["truncated"]},
            "limitations": ["Separator semantics are candidates. Diagonal/curved rules and paragraph decorations may be absent; parent text is excluded.",
                            "Glyph AABBs are composed-font estimates, not raster/PDF pixel measurements; clipping and text decorations are excluded.",
                            "Frame distance and letter distance differ. Missing/incomplete glyph geometry is not measured whitespace."]}
