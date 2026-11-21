"""Printed-page extraction and template tests; only synthetic documents are used."""

import argparse
import copy
import hashlib
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from test_editorial_library import LIB, fixture
import build_page_guides as GUIDES
from page_identity import declared_numbers, resolve_pages
from workspace_paths import TMP_ROOT


def spread_report(metadata=False):
    report = fixture("Left article")
    left = report["pages"][0]
    right = copy.deepcopy(left)
    right.update(page_id=3, page_number=3)
    right["elements"][0].update(item_id=20, story_id=2)
    story = copy.deepcopy(report["stories"][0])
    story.update(story_id=2, frame_ids=[20])
    report["stories"].append(story)
    first = copy.deepcopy(left)
    first["elements"] = []
    if metadata:
        dateline = "2026년9월11일 금요일 제 1859 호"
        entry = fixture(dateline)["stories"][0]
        entry.update(story_id=3, frame_ids=[30])
        report["stories"].append(entry)
        first["elements"] = [copy.deepcopy(left["elements"][0])]
        first["elements"][0].update(item_id=30, story_id=3)
    left.update(page_id=2, page_number=2)
    report["pages"] = [first, left, right]
    return report


class PageGuideTests(unittest.TestCase):
    def test_image_sizes_are_flexible_and_do_not_hide_placement_correspondence(self):
        for issue, size in (("1230호", [200, 150]), ("1231호", [300, 220])):
            data = fixture(issue)
            data["pages"][0]["elements"].append({"item_id": 30, "kind": "graphic", "story_id": None, "object_style": "Photo",
                "bounds_pt": [100, 900, 100 + size[0], 900 + size[1]], "asset_id": 9, "asset_available": True})
            self.source(f"{issue}/23면.json", data)
        run, _ = self.build(idml_templates=False)
        template = self.read(run, "pages/0023/template.json")
        image = next(s for s in template["slots"] if s["kind"] == "graphic")
        self.assertTrue(image["placement_correspondence_candidate"])
        self.assertFalse(image["reusable_geometry_candidate"])
        self.assertEqual(image["image_size_policy"], "flexible_not_mandatory")
        self.assertEqual({tuple(v["value"]) for v in image["size_observations"]}, {(200, 150), (300, 220)})
        self.assertEqual({v["value"] for v in image["aspect_ratio_observations"]}, {1.3333, 1.3636})
        self.assertEqual(image["source_aspect_ratio_observations"], [])

    def test_image_rules_distinguish_frame_ratio_from_source_ratio_and_keep_unmatched_images(self):
        for issue, bounds in (("1230호", [100, 900, 300, 1000]), ("1231호", [500, 1000, 600, 1200])):
            data = fixture(issue)
            data["pages"][0]["elements"].append({"item_id": 30, "kind": "graphic", "story_id": None, "object_style": "Photo",
                "bounds_pt": bounds, "asset_id": 9, "asset_available": True,
                "layout": {"graphic": {"natural_size_pt": [400, 600], "crop_amounts_pt": [0, 30, 0, 20],
                    "graphic_to_frame_transform": [0.5, 0, 0, 0.5, 0, -30], "fitting": "fillProportionally"}}})
            self.source(f"{issue}/23면.json", data)
        run, _ = self.build(idml_templates=False)
        rules = self.read(run, "pages/0023/rules.json")["image_geometry"]
        self.assertFalse(rules["approved"])
        self.assertEqual(len(rules["observations"]), 2)
        self.assertEqual({v["frame_aspect_ratio"] for v in rules["observations"]}, {2, 0.5})
        for entry in rules["observations"]:
            self.assertAlmostEqual(entry["source_aspect_ratio"], 2 / 3)
            self.assertEqual(entry["crop_amounts_pt"], [0, 30, 0, 20])
            self.assertTrue((run / entry["observation_path"]).is_file())
        image = next(s for s in self.read(run, "pages/0023/template.json")["slots"] if s["kind"] == "graphic")
        self.assertEqual(image["support"]["observed_examples"], 1)
        self.assertFalse(image["reusable_geometry_candidate"])
        self.assertEqual(image["source_aspect_ratio_observations"][0]["value"], 0.6667)
        self.assertIn("사진·그래픽의 크기와 비율", (run / "pages/0023/guide.md").read_text(encoding="utf-8"))

    def test_unavailable_or_zero_image_dimensions_have_no_invented_aspect_ratio(self):
        for bounds in ([0, 0, 100, 0], [0, 0, 0, 100]):
            value = GUIDES.image_measurements({"bounds_pt": bounds, "layout": {"graphic": {
                "natural_size_pt": [0, 0]}}})
            self.assertIsNone(value["frame_aspect_ratio"])
            self.assertIsNone(value["source_aspect_ratio"])
        value = GUIDES.image_measurements({"bounds_pt": [0, 0, 100, 50]})
        self.assertEqual(value["frame_aspect_ratio"], 2)
        self.assertIsNone(value["natural_size_pt"])
        self.assertIsNone(value["source_aspect_ratio"])

    def test_separator_letter_spacing_is_preserved_in_rules_and_guide(self):
        from test_separator_spacing import separator_report
        for issue in ("1230호", "1231호"):
            data = separator_report()
            data["warnings"] = [issue]
            self.source(f"{issue}/23면.json", data)
        run, _ = self.build(idml_templates=False)
        rules = self.read(run, "pages/0023/rules.json")["separator_spacing"]
        horizontal = next(c for c in rules["candidates"] if c["orientation"] == "horizontal")
        self.assertEqual(horizontal["nearest_letter_clearance_pt"]["above"][0]["value"], 9)
        self.assertEqual(horizontal["nearest_letter_clearance_pt"]["above"][0]["status"], "common")
        self.assertFalse(horizontal["approved"])
        guide = (run / "pages/0023/guide.md").read_text(encoding="utf-8")
        self.assertIn("가로·세로 구분선과 글자 여백", guide)
        self.assertIn("9", guide)

    def test_parent_separator_correspondence_uses_position_not_import_local_ids(self):
        from test_separator_spacing import separator_report
        for issue, item in (("1230호", 80), ("1231호", 180)):
            data = separator_report()
            page = data["pages"][0]
            original = page["elements"].pop(1)
            page["parent_separators"] = [{"item_id": item, "source_scope": "parent_page", "parent_spread_index_0based": 0,
                "parent_page_index_0based": 0, **original["separator"]}]
            self.source(f"{issue}/23면.json", data)
        run, _ = self.build(idml_templates=False)
        rules = self.read(run, "pages/0023/rules.json")["separator_spacing"]
        parent = next(c for c in rules["candidates"] if c["reference_slot_id"].startswith("parent-separator-"))
        self.assertEqual(parent["nearest_letter_clearance_pt"]["above"][0]["status"], "common")
        self.assertEqual({r["separator_item_id"] for r in parent["evidence"]}, {80, 180})

    def setUp(self):
        TMP_ROOT.mkdir(parents=True, exist_ok=True)
        self.temp = tempfile.TemporaryDirectory(dir=TMP_ROOT)
        self.root = Path(self.temp.name)
        self.library = self.root / "preserved"
        self.library.mkdir()
        self.output = self.root / "guides"
        self.sources = []

    def tearDown(self):
        self.temp.cleanup()

    def source(self, relative, report):
        data = json.dumps(report, ensure_ascii=False).encode("utf-8")
        identifier = "doc-" + hashlib.sha256(relative.encode()).hexdigest()[:20]
        source = {"document_id": identifier, "issue": relative.split("/")[0], "relative_path": relative,
                  "sha256": hashlib.sha256(data).hexdigest(), "analysis_path": f"analyses/{identifier}.json"}
        path = self.library / source["analysis_path"]
        path.parent.mkdir(exist_ok=True)
        path.write_bytes(data)
        self.sources.append(source)
        self.save_index()
        return source

    def save_index(self):
        (self.library / "library.json").write_text(json.dumps({"schema_version": 1, "newspaper": "Fixture", "sources": self.sources,
            "source_root": str(self.root / "originals-no-longer-present"), "pages": []}, ensure_ascii=False), encoding="utf-8")

    def build(self, **options):
        return GUIDES.build_guides(self.library, self.output, **options)

    def read(self, run, name):
        return json.loads((run / name).read_text(encoding="utf-8"))

    def test_reviewed_forty_percent_ad_and_ad_free_layouts_are_not_mixed(self):
        assignments = []
        for issue, items in (("1230호", [20]), ("1231호", [])):
            report = fixture(issue)
            report["pages"][0]["elements"].append({"item_id": 20, "name": "광고", "kind": "graphic", "story_id": None,
                "asset_id": 9, "asset_available": True, "bounds_pt": [0, 900, 1000, 1500]})
            source = self.source(f"{issue}/23면.json", report)
            assignments.append({"document_id": source["document_id"], "source_sha256": source["sha256"],
                                "document_page_index": 1, "ad_item_ids": items})
        mapping = self.root / "ad-map.json"
        mapping.write_text(json.dumps({"schema_version": 1, "assignments": assignments}), encoding="utf-8")
        run, _ = self.build(ad_map=mapping, idml_templates=False)
        template = self.read(run, "pages/0023/template.json")
        conditions = self.read(run, "pages/0023/rules.json")["advertising_layout_conditions"]
        self.assertEqual({c["presence"] for c in conditions}, {"confirmed_present", "confirmed_absent"})
        self.assertEqual({c["coverage_ratio"] for c in conditions}, {0, .4})
        self.assertEqual(len(template["geometry_comparison_page_ids"]), 1)
        self.assertTrue(all(s["support"]["eligible_examples"] == 1 for s in template["slots"]))
        self.assertTrue(all(not s["reusable_geometry_candidate"] for s in template["slots"]))
        self.assertIn("40.0%", (run / "pages/0023/guide.md").read_text(encoding="utf-8"))

    def test_ad_map_rejects_nonexistent_document_page(self):
        source = self.source("1230호/23면.json", fixture())
        mapping = self.root / "ad-map.json"
        mapping.write_text(json.dumps({"schema_version": 1, "assignments": [{"document_id": source["document_id"],
            "source_sha256": source["sha256"], "document_page_index": 2, "ad_item_ids": []}]}), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "nonexistent document page"):
            self.build(ad_map=mapping, idml_templates=False)

    def test_repeated_short_ad_copy_is_not_preserved_as_fixed_page_text(self):
        for issue in ("1230호", "1231호"):
            report = fixture("문의 1234")
            report["warnings"] = [issue]
            report["pages"][0]["elements"][0]["name"] = "광고문구"
            report["stories"][0]["spans"][0].update(paragraph_style="[Basic Paragraph]", character_style="[None]")
            self.source(f"{issue}/23면.json", report)
        run, _ = self.build(idml_templates=False)
        template = self.read(run, "pages/0023/template.json")
        self.assertEqual(template["fixed_text_candidates"], [])
        self.assertEqual(template["slots"][0]["advertising_status"], "candidate_present")

    def test_page_numbers_from_filename_lists_and_parent_folders(self):
        self.assertEqual(declared_numbers("1230호/22면,23면.idml"), [22, 23])
        self.assertEqual(declared_numbers("1230호/22-23면/layout.json"), [22, 23])
        self.assertEqual(declared_numbers("1230호/23면 폴더/layout.json"), [23])
        self.assertEqual(declared_numbers("1230호/1.idml"), [1])
        self.assertEqual(declared_numbers("1230호/layout.json"), [])
        self.assertEqual(declared_numbers("1230호/23면,23면.idml"), [])

    def test_internal_cover_page_is_preserved_outside_printed_page_groups(self):
        for issue in ("1230호", "1231호"):
            data = spread_report(metadata=True)
            data["warnings"] = [issue]
            self.source(f"{issue}/22면,23면.json", data)
        run, index = self.build()
        self.assertEqual([p["page_number"] for p in index["pages"]], [22, 23])
        self.assertEqual(index["summary"]["observations"], 6)
        self.assertEqual(index["summary"]["unmapped_observations"], 2)
        examples = self.read(run, "pages/0023/examples.json")["examples"]
        self.assertTrue(all(p["document_page_index"] == 3 for p in examples))
        self.assertTrue(all(p["page_identity"]["method"] == "source_path_after_auxiliary_filter" for p in examples))
        for page in index["observations"]:
            self.assertTrue((run / page["observation_path"]).is_file())

    def test_no_internal_page_number_fallback_for_ambiguous_sources(self):
        self.source("1230호/23면.json", fixture("A", shared=True))
        _, index = self.build()
        self.assertEqual(index["pages"], [])
        self.assertEqual(index["summary"]["unmapped_observations"], 2)

    def test_explicit_empty_page_is_not_misclassified_as_an_auxiliary_page(self):
        report = fixture()
        report["pages"][0]["elements"] = []
        self.source("1230호/6면.json", report)
        _, index = self.build()
        self.assertEqual(index["pages"][0]["page_number"], 6)

    def test_visible_folio_corroborates_or_blocks_a_conflicting_path_assignment(self):
        report = fixture("23")
        report["pages"][0]["elements"][0]["bounds_pt"] = [50, 10, 80, 30]
        identity = resolve_pages(report, "1230호/23면.json")[0]
        self.assertEqual(identity["status"], "corroborated")
        identity = resolve_pages(report, "1230호/22면.json")[0]
        self.assertEqual(identity["status"], "conflict")
        self.assertIsNone(identity["page_number"])

    def test_other_page_numbers_do_not_change_the_denominator_or_variants(self):
        self.source("1230호/23면.json", fixture("A", -20))
        self.source("1231호/23면.json", fixture("B", -20))
        self.source("1230호/1면.json", fixture("C", -80))
        run, index = self.build()
        rule = self.read(run, "pages/0023/rules.json")["styles"][0]
        self.assertEqual(rule["presence"]["eligible_examples"], 2)
        self.assertEqual(rule["properties"]["tracking_per_thousand_em"][0]["value"], -20)
        self.assertEqual(len(rule["variants"]), 1)
        self.assertEqual({p["page_number"] for p in index["pages"]}, {1, 23})

    def test_shared_properties_survive_when_complete_format_tuples_differ(self):
        self.source("1230호/23면.json", fixture("A"))
        changed = fixture("B")
        changed["stories"][0]["spans"][0]["format"]["font_size_pt"] = 12
        self.source("1231호/23면.json", changed)
        run, _ = self.build()
        rules = self.read(run, "pages/0023/rules.json")
        style = rules["styles"][0]
        self.assertEqual(len(style["variants"]), 2)
        self.assertEqual(style["common_properties"]["font_family"], "Fixture Font")
        self.assertEqual(style["common_properties"]["tracking_per_thousand_em"], -20)
        self.assertNotIn("font_size_pt", style["common_properties"])

    def test_simultaneous_common_values_remain_sets_not_an_arbitrary_scalar(self):
        for issue in ("1230호", "1231호"):
            data = fixture(issue)
            first = data["stories"][0]["spans"][0]
            first["range"] = {"start": 0, "end": 1}
            other = copy.deepcopy(first)
            other["range"] = {"start": 1, "end": data["stories"][0]["text_bytes"]}
            other["format"]["font_size_pt"] = 12
            data["stories"][0]["spans"].append(other)
            self.source(f"{issue}/23면.json", data)
        run, _ = self.build()
        template = self.read(run, "pages/0023/template.json")
        values = next(iter(template["common_style_value_sets"].values()))
        self.assertEqual(set(values["font_size_pt"]), {11, 12})

    def test_repeated_spans_and_exact_copies_do_not_inflate_independent_support(self):
        data = fixture("same bytes")
        data["stories"][0]["spans"] *= 20
        first = self.source("1230호/23면.json", data)
        self.source("1231호/23면.json", data)
        run, index = self.build()
        rules = self.read(run, "pages/0023/rules.json")
        self.assertEqual(index["pages"][0]["independent_examples"], 1)
        self.assertEqual(len(rules["duplicate_examples"]), 1)
        self.assertEqual(rules["styles"][0]["presence"]["status"], "insufficient_evidence")
        self.assertEqual(rules["styles"][0]["common_properties"], {})
        self.assertEqual((run / first["analysis_path"]).read_bytes(), (self.library / first["analysis_path"]).read_bytes())

    def test_multiple_documents_in_one_issue_do_not_establish_cross_issue_commonality(self):
        self.source("1230호/a/23면.json", fixture("A"))
        self.source("1230호/b/23면.json", fixture("B"))
        run, _ = self.build()
        style = self.read(run, "pages/0023/rules.json")["styles"][0]
        self.assertEqual(style["presence"]["status"], "insufficient_evidence")
        self.assertEqual(style["common_properties"], {})

    def test_serialization_noise_does_not_hide_common_page_properties(self):
        self.source("1230호/23면.json", fixture("A"))
        other = fixture("B")
        other["pages"][0]["width_pt"] += 1e-9
        self.source("1231호/23면.json", other)
        run, _ = self.build()
        template = self.read(run, "pages/0023/template.json")
        self.assertEqual(template["common_page_properties"]["width_pt"], 1000)

    def test_shared_story_formats_are_preserved_without_page_local_rules(self):
        data = fixture("cross-page story", shared=True)
        self.source("1230호/22면,23면.json", data)
        run, index = self.build()
        for entry in index["pages"]:
            self.assertEqual(self.read(run, entry["rules_path"])["styles"], [])
        observation = self.read(run, index["observations"][0]["observation_path"])
        self.assertEqual(observation["formats"][0]["scope"], "shared_story")
        self.assertTrue(observation["frame_style_keys"]["10"])

    def test_unobserved_story_frames_do_not_become_page_specific_style_evidence(self):
        data = fixture("A")
        data["stories"][0]["frame_ids"].append(999)
        self.source("1230호/23면.json", data)
        run, index = self.build()
        self.assertEqual(self.read(run, "pages/0023/rules.json")["styles"], [])
        observation = self.read(run, index["observations"][0]["observation_path"])
        self.assertEqual(observation["formats"][0]["scope"], "unresolved_story_placement")

    def test_native_page_address_preserves_coordinate_space_and_page_number_bases(self):
        data = fixture("A")
        address = {"document_page_index_0based": 0, "spread_index_0based": 0, "page_index_in_spread_0based": 0,
                   "origin_in_spread_pt": [612, 0], "document_page_label": "1"}
        data["pages"][0]["page_address"] = address
        self.source("1230호/23면.json", data)
        run, _ = self.build()
        template = self.read(run, "pages/0023/template.json")
        self.assertEqual(template["reference_render_page_params"], {"page": 0})
        self.assertEqual(template["reference_export_pdf_page_positions"], [1])
        self.assertEqual(template["coordinate_spaces"]["reference_origin_in_spread_pt"], [612, 0])
        self.assertEqual(template["page_number"], 23)

    def test_static_short_text_is_reviewable_and_article_style_hints_are_excluded(self):
        for issue in ("1230호", "1231호"):
            data = fixture("교육")
            data["warnings"] = [issue]
            data["stories"][0]["spans"][0].update(paragraph_style="[Basic Paragraph]", character_style="[None]")
            self.source(f"{issue}/23면.json", data)
        run, _ = self.build()
        template = self.read(run, "pages/0023/template.json")
        self.assertEqual([c["text"] for c in template["fixed_text_candidates"]], ["교육"])
        self.assertEqual(template["idml_template"]["status"], "source_unavailable")
        self.assertFalse((run / "pages/0023/template.idml").exists(), "JSON-only input must not produce a fake IDML")
        for source in self.sources:
            path = self.library / source["analysis_path"]
            data = json.loads(path.read_text(encoding="utf-8"))
            data["stories"][0]["spans"][0]["character_style"] = "사진설명"
            raw = json.dumps(data).encode()
            path.write_bytes(raw)
            source["sha256"] = hashlib.sha256(raw).hexdigest()
        self.save_index()
        run, _ = self.build()
        self.assertEqual(self.read(run, "pages/0023/template.json")["fixed_text_candidates"], [])

    def test_a_common_excerpt_is_not_proof_of_common_complete_text(self):
        for issue in ("1230호", "1231호"):
            data = fixture("같은 시작 문구")
            data["warnings"] = [issue]
            data["stories"][0].update(text_excerpt_truncated=True, text_bytes=10000)
            data["stories"][0]["spans"][0].update(paragraph_style="[Basic Paragraph]", character_style="[None]")
            self.source(f"{issue}/23면.json", data)
        run, _ = self.build()
        self.assertEqual(self.read(run, "pages/0023/template.json")["fixed_text_candidates"], [])

    def test_changed_source_idml_blocks_materialization_without_overwriting_original(self):
        source = self.source("1230호/23면.idml", fixture("A"))
        original = self.root / "originals-no-longer-present" / source["relative_path"]
        original.parent.mkdir(parents=True)
        original.write_bytes(b"changed original IDML")
        run, index = self.build()
        native = self.read(run, "pages/0023/template.json")["idml_template"]
        self.assertEqual(native["status"], "blocked")
        self.assertIn("hash changed", native["reason"])
        self.assertEqual(index["summary"]["templates_blocked"], 1)
        self.assertEqual(original.read_bytes(), b"changed original IDML")
        self.assertFalse((run / "pages/0023/template.idml").exists())

    def test_analysis_only_mode_does_not_try_to_read_a_missing_original_idml(self):
        self.source("1230호/23면.idml", fixture("A"))
        run, index = self.build(idml_templates=False)
        self.assertEqual(index["summary"]["templates_blocked"], 0)
        self.assertEqual(self.read(run, "pages/0023/template.json")["idml_template"]["status"], "disabled")

    def test_stale_frame_ids_or_geometry_block_template_publication(self):
        data = fixture("Article")
        source = self.source("1230호/23면.idml", data)
        original = self.root / "originals-no-longer-present" / source["relative_path"]
        original.parent.mkdir(parents=True)
        original.write_bytes(b"synthetic source")
        source["sha256"] = hashlib.sha256(original.read_bytes()).hexdigest()
        self.save_index()

        def native_result(command, folder, name):
            if name == "export":
                (folder / "template.idml").write_bytes(b"synthetic export")
                return {"pageCount": 1, "verified": {"reopened": True}, "templateBindings": [], "keptStoryHashes": []}
            (folder / "template.png").write_bytes(b"\x89PNG\r\n\x1a\n")
            return {"pageCount": 1}

        with patch("idml_template.executable", return_value=original), patch("idml_template.run_cli", side_effect=native_result):
            run, index = self.build()
        self.assertEqual(index["summary"]["templates_blocked"], 1)
        self.assertIn("frame ids/geometry disagree", self.read(run, "pages/0023/template.json")["idml_template"]["reason"])
        self.assertFalse((run / "pages/0023/template.idml").exists())

    def test_slot_evidence_preserves_source_locks_without_treating_ids_as_rules(self):
        for issue, layer in [("1230호", 7), ("1231호", 8)]:
            data = fixture(issue)
            data["pages"][0]["elements"][0]["layout"] = {"layer_id": layer, "item_locked": True, "ignore_text_wrap": False}
            self.source(f"{issue}/23면.json", data)
        run, _ = self.build()
        slot = self.read(run, "pages/0023/template.json")["slots"][0]
        self.assertTrue(slot["reusable_geometry_candidate"])
        self.assertEqual(slot["common_observed_properties"]["layout.item_locked"], True)
        self.assertNotIn("layout.layer_id", slot["property_observations"])
        self.assertEqual(slot["editing_permission"], "requires_user_instruction_and_source_lock_check")

    def test_geometry_budget_retains_observations_without_claiming_reusable_slots(self):
        self.source("1230호/23면.json", fixture("A"))
        self.source("1231호/23면.json", fixture("B"))
        with patch.object(GUIDES, "MAX_MATCH_WORK", 0):
            run, index = self.build()
        template = self.read(run, "pages/0023/template.json")
        self.assertTrue(template["geometry_matching"]["truncated"])
        self.assertFalse(any(s["reusable_geometry_candidate"] for s in template["slots"]))
        self.assertEqual(len(index["observations"]), 2)

    def test_override_checks_source_hash_and_internal_page_existence(self):
        source = self.source("1230호/spread.json", fixture("A", shared=True))
        mapping = self.root / "map.json"
        assignment = {"document_id": source["document_id"], "source_sha256": source["sha256"], "document_page_index": 2, "page_number": 23}
        mapping.write_text(json.dumps({"schema_version": 1, "assignments": [assignment]}))
        _, index = self.build(page_map=mapping)
        self.assertEqual([p["page_number"] for p in index["pages"]], [23])
        before = (self.output / "latest.json").read_bytes()
        assignment["source_sha256"] = "0" * 64
        mapping.write_text(json.dumps({"schema_version": 1, "assignments": [assignment]}))
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            self.build(page_map=mapping)
        self.assertEqual(before, (self.output / "latest.json").read_bytes())

    def test_failure_does_not_replace_latest_or_modify_original_analyses(self):
        source = self.source("1230호/23면.json", fixture("A"))
        original = (self.library / source["analysis_path"]).read_bytes()
        self.build()
        latest = (self.output / "latest.json").read_bytes()
        published = sorted(p.name for p in self.output.iterdir())
        with self.assertRaisesRegex(ValueError, "no mapped examples"):
            self.build(only_page=9999)
        with patch.object(GUIDES, "MAX_GUIDE_BYTES", 1):
            with self.assertRaisesRegex(ValueError, "128 KiB"):
                self.build()
        self.assertEqual(latest, (self.output / "latest.json").read_bytes())
        self.assertEqual(published, sorted(p.name for p in self.output.iterdir()))
        self.assertEqual(original, (self.library / source["analysis_path"]).read_bytes())

    def test_identical_guide_retry_reuses_published_bundle(self):
        self.source("1230호/23면.json", fixture("A"))
        first, _ = self.build()
        second, _ = self.build()
        self.assertEqual(first, second)
        self.assertEqual(len(list(self.output.glob("run-*"))), 1)

    def test_bad_references_and_duplicate_item_ids_are_rejected(self):
        self.source("1230호/23면.json", fixture("A"))
        self.sources[0]["analysis_path"] = "../outside.json"
        self.save_index()
        with self.assertRaises(ValueError):
            self.build()
        self.sources.clear()
        data = fixture("A")
        data["pages"][0]["elements"] *= 2
        self.source("1230호/23면.json", data)
        with self.assertRaisesRegex(ValueError, "duplicate.*item"):
            self.build()

    def test_standalone_output_cannot_replace_the_source_library(self):
        self.source("1230호/23면.json", fixture())
        with self.assertRaisesRegex(ValueError, "separate"):
            GUIDES.build_guides(self.library, self.library)

    def test_default_pipeline_produces_page_guides_instead_of_a_merged_markdown(self):
        inputs = self.root / "inputs"
        for issue in ("1230호", "1231호"):
            path = inputs / issue / "23면.json"
            path.parent.mkdir(parents=True)
            path.write_text(json.dumps(fixture(issue), ensure_ascii=False), encoding="utf-8")
        output = self.root / "pipeline"
        args = argparse.Namespace(input=inputs, output=output, newspaper="Fixture", input_format="json", renderer=None,
                                  fallback_font=None, timeout=120, top_k=3)
        run, failed = LIB.build(args)
        self.assertEqual(failed, 0)
        self.assertFalse((output / "editing_context.md").exists())
        self.assertFalse((run / "rule_candidates.json").exists())
        self.assertTrue((run / "page-guides/pages/0023/guide.md").is_file())
        pointer = self.read(output, "latest.json")
        self.assertNotIn("editing_context", pointer)
        self.assertEqual(pointer["page_guides"][0]["page_number"], 23)
        guides = self.read(run, "page-guides/index.json")
        self.assertEqual((run / "page-guides" / guides["source_library"]).resolve(), run / "library.json")


if __name__ == "__main__":
    unittest.main()
