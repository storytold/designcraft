"""Separator paint edges, actual glyph boxes, partial evidence and work bounds."""

import copy
import unittest
from unittest.mock import patch

from test_editorial_library import fixture
import layout_relations as REL
import separator_spacing as SPACING


def separator_report():
    data = fixture("Two lines of text")
    data["separator_evidence_version"] = 1
    text = data["pages"][0]["elements"][0]
    text["bounds_pt"] = [10, 10, 90, 90]
    text["rendered"] = {"line_count": 2, "story_range": {"start": 0, "end": 17}, "glyph_ink_bounds_complete": True,
                        "glyph_ink_bounds_pt": [[15, 20, 30, 40], [15, 60, 30, 80]]}
    data["pages"][0]["elements"].extend([
        {"item_id": 20, "kind": "shape", "bounds_pt": [10, 50, 90, 50], "story_id": None,
         "separator": {"orientation": "horizontal", "centerline_pt": [[10, 50], [90, 50]],
                       "paint_bounds_pt": [10, 49, 90, 51], "source": "straight_stroked_path"}},
        {"item_id": 30, "kind": "shape", "bounds_pt": [40, 10, 40, 90], "story_id": None,
         "separator": {"orientation": "vertical", "centerline_pt": [[40, 10], [40, 90]],
                       "paint_bounds_pt": [39, 10, 41, 90], "source": "straight_stroked_path"}},
    ])
    return data


class SeparatorTests(unittest.TestCase):
    def test_horizontal_and_vertical_clearances_use_paint_and_letter_edges(self):
        data = separator_report()
        original = copy.deepcopy(data)
        graph = REL.extract_structure(data, "doc-separators")
        page = REL.structure_for_page(graph, 1, data["pages"][0]["elements"])["separator_spacing"]
        self.assertEqual({s["orientation"] for s in page["separators"]}, {"horizontal", "vertical"})
        horizontal = [r for r in page["text_clearances"] if r["separator_item_id"] == 20]
        self.assertEqual({r["side"]: r["glyph_clearance_pt"] for r in horizontal}, {"above": 9, "below": 9})
        self.assertTrue(all(r["frame_clearance_pt"] == 0 and r["frame_overlaps_rule"] for r in horizontal))
        vertical = next(r for r in page["text_clearances"] if r["separator_item_id"] == 30)
        self.assertEqual((vertical["side"], vertical["glyph_clearance_pt"]), ("left", 9))
        self.assertTrue(all(r["measurement_complete"] for r in page["text_clearances"]))
        self.assertEqual(data, original)

    def test_old_reports_do_not_turn_frame_gaps_into_letter_gaps(self):
        data = separator_report()
        del data["separator_evidence_version"]
        for element in data["pages"][0]["elements"]:
            element.pop("separator", None)
            element.pop("rendered", None)
        page = SPACING.observe_page(data["pages"][0], 1)
        self.assertFalse(page["native_separator_evidence"])
        self.assertEqual(len(page["separators"]), 2)
        self.assertTrue(all(r["glyph_clearance_pt"] is None and not r["measurement_complete"] for r in page["text_clearances"]))

    def test_parent_rule_evidence_stays_separate_from_document_elements(self):
        data = separator_report()
        page = data["pages"][0]
        original = page["elements"].pop(1)
        page["parent_separators"] = [{"item_id": 80, "source_scope": "parent_page", "parent_spread_index_0based": 0,
            "parent_page_index_0based": 0, **original["separator"]}]
        observed = SPACING.observe_page(page, 1, True)
        record = next(r for r in observed["text_clearances"] if r["separator_item_id"] == 80)
        self.assertEqual(record["separator_source_scope"], "parent_page")
        self.assertEqual(record["glyph_clearance_pt"], 9)
        self.assertFalse(any(e["item_id"] == 80 for e in page["elements"]))

    def test_text_frame_border_is_scoped_by_edge_and_measures_its_own_inset(self):
        data = separator_report()
        page = data["pages"][0]
        text = page["elements"][0]
        text["border_edges"] = [{"orientation": "horizontal", "centerline_pt": [[10, 10], [90, 10]],
            "paint_bounds_pt": [10, 9, 90, 11], "source": "rectangular_frame_border", "edge": "top"}]
        measured = SPACING.observe_page(page, 1, True)
        edge = next(r for r in measured["text_clearances"] if r["separator_item_id"] == text["item_id"] and r["edge"] == "top")
        self.assertEqual(edge["text_item_id"], text["item_id"])
        self.assertEqual(edge["glyph_clearance_pt"], 9)
        self.assertEqual(edge["separator_source"], "rectangular_frame_border")

    def test_partial_measurements_and_overlaps_are_not_clean_whitespace(self):
        data = separator_report()
        text = data["pages"][0]["elements"][0]
        text["rendered"]["glyph_ink_bounds_pt"].append([20, 48, 30, 52])
        page = SPACING.observe_page(data["pages"][0], 1, True)
        collision = next(r for r in page["text_clearances"] if r["separator_item_id"] == 20 and r["side"] == "overlap")
        self.assertEqual(collision["glyph_clearance_pt"], -2)
        text["rendered"]["glyph_ink_bounds_complete"] = False
        partial = SPACING.observe_page(data["pages"][0], 1, True)
        self.assertTrue(all(not r["measurement_complete"] for r in partial["text_clearances"]))

    def test_limits_and_invalid_geometry_are_reported(self):
        data = separator_report()
        with patch.object(SPACING, "MAX_WORK", 1):
            page = SPACING.observe_page(data["pages"][0], 1, True)
        self.assertTrue(page["limits"]["truncated"])
        self.assertTrue(all(not r["measurement_complete"] for r in page["text_clearances"]))
        data["pages"][0]["elements"][0]["rendered"]["glyph_ink_bounds_pt"][0][0] = float("nan")
        with self.assertRaisesRegex(ValueError, "geometry"):
            SPACING.observe_page(data["pages"][0], 1, True)
