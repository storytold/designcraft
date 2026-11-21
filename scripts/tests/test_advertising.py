"""Advertising occupancy must distinguish review from evidence and preserve layout conditions."""

import unittest
from unittest.mock import patch

from test_editorial_library import fixture
import advertising as ADS
import build_editorial_library as LIB


def page_with_ads(rectangles, names=None):
    page = fixture()["pages"][0]
    page.update(width_pt=100, height_pt=100)
    page["elements"] = [{"item_id": i + 1, "kind": "graphic", "bounds_pt": rectangle,
                         "name": names[i] if names else "광고", "object_style": ""} for i, rectangle in enumerate(rectangles)]
    return page


class AdvertisingTests(unittest.TestCase):
    def test_forty_percent_bottom_ad_and_remaining_area_are_explicit(self):
        value = ADS.observe_advertising(page_with_ads([[0, 60, 100, 100]]))
        self.assertEqual(value["presence"], "candidate_present")
        self.assertAlmostEqual(value["coverage_ratio"], .4)
        self.assertAlmostEqual(value["non_advertising_area_ratio"], .6)
        self.assertEqual(value["area_basis"], "trim_page_clipped_frame_aabb_union")

    def test_overlap_and_bleed_are_not_double_counted_or_added_to_page_area(self):
        value = ADS.observe_advertising(page_with_ads([[-10, 60, 60, 110], [40, 60, 110, 100]]))
        self.assertAlmostEqual(value["coverage_ratio"], .4)
        self.assertEqual(value["regions"][0]["bounds_pt"], [-10, 60, 60, 110])

    def test_two_separate_ads_are_added_and_text_ad_is_supported(self):
        page = page_with_ads([[0, 0, 20, 100], [80, 0, 100, 100]])
        page["elements"][0]["kind"] = "text"
        self.assertAlmostEqual(ADS.observe_advertising(page)["coverage_ratio"], .4)

    def test_no_hint_is_unknown_and_complete_review_can_confirm_absence(self):
        page = page_with_ads([[0, 60, 100, 100]], ["article photo"])
        value = ADS.observe_advertising(page)
        self.assertEqual(value["presence"], "unknown")
        self.assertIsNone(value["coverage_ratio"])
        value = ADS.observe_advertising(page, [])
        self.assertEqual(value["presence"], "confirmed_absent")
        self.assertEqual(value["coverage_ratio"], 0)
        self.assertEqual(ADS.observe_advertising(page, [1])["presence"], "confirmed_present")

    def test_graphic_link_is_evidence_but_adobe_is_not_an_ad_token(self):
        page = page_with_ads([[0, 60, 100, 100]], ["Adobe illustration"])
        self.assertEqual(ADS.observe_advertising(page)["presence"], "unknown")
        page["elements"][0]["layout"] = {"graphic": {"source_link": "Links/advertisement.jpg"}}
        self.assertEqual(ADS.observe_advertising(page)["regions"][0]["evidence"][0]["field"], "source_link")

    def test_same_ratio_different_location_is_a_different_layout_condition(self):
        bottom = ADS.observe_advertising(page_with_ads([[0, 60, 100, 100]]))
        side = ADS.observe_advertising(page_with_ads([[60, 0, 100, 100]]))
        self.assertEqual(bottom["coverage_ratio"], side["coverage_ratio"])
        self.assertNotEqual(bottom["layout_condition_id"], side["layout_condition_id"])

    def test_limit_never_reports_partial_occupancy_as_complete(self):
        with patch.object(ADS, "MAX_REGIONS", 1):
            value = ADS.observe_advertising(page_with_ads([[0, 0, 50, 50], [50, 50, 100, 100]]))
        self.assertTrue(value["truncated"])
        self.assertIsNone(value["coverage_ratio"])
        self.assertIsNone(value["layout_condition_id"])

    def test_invalid_geometry_and_review_ids_are_rejected(self):
        for rectangle in ([0, 0, float("nan"), 100], [20, 0, 10, 100]):
            with self.assertRaises(ValueError):
                ADS.observe_advertising(page_with_ads([rectangle]))
        for ids in ([2], [True], [1, 1]):
            with self.assertRaises(ValueError):
                ADS.observe_advertising(page_with_ads([[0, 0, 100, 100]]), ids)

    def test_ad_map_is_bound_to_source_hash_and_internal_page(self):
        source = {"document_id": "doc-fixture", "sha256": "a" * 64}
        value = {"schema_version": 1, "assignments": [{"document_id": "doc-fixture", "source_sha256": "a" * 64,
                 "document_page_index": 3, "ad_item_ids": []}]}
        self.assertEqual(ADS.read_ad_assignments(value, [source]), {("doc-fixture", 3): []})
        value["assignments"][0]["source_sha256"] = "b" * 64
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            ADS.read_ad_assignments(value, [source])

    def test_similarity_does_not_recommend_an_incompatible_ad_layout(self):
        profiles = []
        for i, rectangle in enumerate(([0, 60, 100, 100], [60, 0, 100, 100])):
            report = fixture()
            report["pages"][0].update(width_pt=100, height_pt=100)
            report["pages"][0]["elements"].append(page_with_ads([rectangle])["elements"][0] | {"item_id": 20, "story_id": None})
            source = {"document_id": f"doc-{i}", "issue": str(i), "relative_path": f"{i}/23면.json", "sha256": str(i) * 64}
            profile = LIB.make_profiles(report, source)[0]
            profile["profile_path"] = f"{i}.json"
            profiles.append(profile)
        LIB.relate(profiles, 3)
        self.assertTrue(all(not p["similar_pages"] for p in profiles))


if __name__ == "__main__":
    unittest.main()
