"""User-only rule registration, inheritance and honest compliance reporting."""

import argparse
from contextlib import redirect_stdout
import copy
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from test_editorial_library import LIB, fixture
import build_page_guides as GUIDES
import editorial_policy as POLICY
from workspace_paths import TMP_ROOT


STYLE = {"kind": "style", "paragraph_style": "본문", "character_style": "본문명조 11pt"}


def rule(identifier, properties, approved=True, selector=None):
    return {"id": identifier, "approved": approved, "selector": selector or STYLE,
            "properties": properties, "reason": "Reviewed fixture decision" if approved else ""}


def policy():
    result = POLICY.empty_policy("Fixture")
    result["global"] = [rule("body", {"font_family": "Fixture Font", "font_size_pt": 11, "leading": {"kind": "points", "value": 15}})]
    result["page_overrides"] = [{"page_number": 23, "rules": [rule("page23-size", {"font_size_pt": 12}),
        rule("draft-leading", {"leading": {"kind": "points", "value": 18}}, False)]}]
    return result


class PolicyTests(unittest.TestCase):
    def test_text_rules_preserve_lines_without_creating_numeric_rules(self):
        TMP_ROOT.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=TMP_ROOT) as folder:
            path = Path(folder) / "rules.txt"
            path.write_text('\ufeff# 설명\n이미지의 비율을 유지한다\n\n23면에서는 사진 아래에 캡션을 배치한다\n본문의 # 표기를 보존한다\n', encoding="utf-8")
            value = POLICY.validate_policy(POLICY.read_policy(path, "Fixture"), "Fixture")
            self.assertEqual([r["text"] for r in value["instructions"]], ["이미지의 비율을 유지한다", "23면에서는 사진 아래에 캡션을 배치한다", "본문의 # 표기를 보존한다"])
            self.assertEqual([r["line_number"] for r in value["instructions"]], [2, 4, 5])
            self.assertEqual(value["global"], [])
            self.assertEqual(value["page_overrides"], [])
            self.assertEqual(POLICY.resolve_policy(value, 23)["instructions"], value["instructions"])
            result = POLICY.check_report({"newspaper": "Fixture", "policy": value}, fixture(), 23)
            self.assertEqual(result["status"], "manual_review_required")
            self.assertEqual(result["results"], [])
            self.assertEqual(len(result["manual_review"]), 3)
            self.assertTrue(all(r["status"] == "not_checked" for r in result["manual_review"]))
            value["global"] = [rule("numeric", {"font_size_pt": 12})]
            self.assertEqual(POLICY.check_report({"newspaper": "Fixture", "policy": value}, fixture(), 23)["status"], "failed")

    def test_text_input_limits_and_empty_files(self):
        TMP_ROOT.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=TMP_ROOT) as folder:
            path = Path(folder) / "rules.txt"
            path.write_text('# 예시: 이미지 비율 유지\n\n', encoding="utf-8")
            self.assertEqual(POLICY.read_policy(path, "Fixture")["instructions"], [])
            with self.assertRaisesRegex(ValueError, "newspaper context"):
                POLICY.read_policy(path)
            with patch.object(POLICY, "MAX_TEXT_BYTES", 8), self.assertRaisesRegex(ValueError, "256 KiB"):
                POLICY.read_policy(path, "Fixture")
            path.write_text('가' * 4097, encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "4096"):
                POLICY.read_policy(path, "Fixture")
            path.write_text('이미지 비율 유지\n' * 513, encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "512"):
                POLICY.read_policy(path, "Fixture")

    def test_comment_reader_preserves_quoted_content_and_ignores_comment_examples(self):
        TMP_ROOT.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=TMP_ROOT) as folder:
            path = Path(folder) / "policy.jsonc"
            value = policy()
            value["global"][0]["reason"] = 'https://example.test/a // text /* text */ C:\\temp "quoted"'
            data = json.dumps(value, ensure_ascii=False).replace('"global": [', '"global": [ /* 사용자 입력 */')
            path.write_text('\ufeff// 설명\n/* 여러 줄\n 설명 */\n' + data + '\n// 비활성 예시: {"approved": true}', encoding="utf-8")
            self.assertEqual(POLICY.read_policy(path), value)
            POLICY.validate_policy(POLICY.read_policy(path), "Fixture")
            path.write_text('// {"global": [{"approved":true}]}\n' + json.dumps(POLICY.empty_policy("Fixture")), encoding="utf-8")
            self.assertEqual(POLICY.read_policy(path), POLICY.empty_policy("Fixture"))

    def test_comment_errors_and_resource_limits_remain_errors(self):
        with self.assertRaisesRegex(ValueError, "unterminated"):
            POLICY.strip_policy_comments('{ /* missing end')
        with self.assertRaisesRegex(ValueError, "10000 comments"):
            POLICY.strip_policy_comments('// x\n' * 10001 + '{}')
        with self.assertRaises(json.JSONDecodeError) as caught:
            POLICY.parse_json(POLICY.strip_policy_comments('{\n/* first\nsecond */\nBAD\n}'))
        self.assertEqual(caught.exception.lineno, 4)
        with self.assertRaisesRegex(ValueError, "non-finite"):
            POLICY.parse_json(POLICY.strip_policy_comments('{"value": NaN /* invalid */}'))
        with self.assertRaisesRegex(ValueError, "structure exceeds"):
            POLICY.parse_json('{"deep":' * 50 + '0' + '}' * 50)
        TMP_ROOT.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=TMP_ROOT) as folder:
            path = Path(folder) / "oversized.jsonc"
            path.write_text('{"value": 1}', encoding="utf-8")
            with patch.object(POLICY, "MAX_JSON", 8), self.assertRaisesRegex(ValueError, "32 MiB"):
                POLICY.read_policy(path)

    def test_page_exception_overrides_only_approved_fields_and_keeps_origin(self):
        source = policy()
        before = copy.deepcopy(source)
        facts = {r["property"]: r for r in POLICY.resolve_policy(source, 23)["rules"]}
        self.assertEqual(facts["font_family"]["expected"], "Fixture Font")
        self.assertEqual(facts["font_size_pt"]["expected"], 12)
        self.assertEqual(facts["font_size_pt"]["overridden_rule_id"], "body")
        self.assertEqual(facts["leading"]["expected"], {"kind": "points", "value": 15})
        self.assertEqual(source, before)
        self.assertEqual(next(r for r in POLICY.resolve_policy(source, 21)["rules"] if r["property"] == "font_size_pt")["expected"], 11)

    def test_bad_policy_and_ambiguous_approvals_are_rejected(self):
        invalid = []
        p = policy(); p["global"].append(rule("conflict", {"font_size_pt": 10})); invalid.append(p)
        p = policy(); p["newspaper"] = "Other"; invalid.append(p)
        p = policy(); p["global"][0]["approved"] = "true"; invalid.append(p)
        p = policy(); p["global"][0]["reason"] = ""; invalid.append(p)
        p = policy(); p["global"][0]["properties"] = {"font_size_pt": True}; invalid.append(p)
        p = policy(); p["global"][0]["properties"] = {"font_size_pt": float("nan")}; invalid.append(p)
        p = policy(); p["global"][0]["properties"] = {"unknown": 1}; invalid.append(p)
        p = policy(); p["global"][0]["selector"] = {"kind": "role", "name": "body"}; invalid.append(p)
        for p in invalid:
            with self.subTest(policy=p), self.assertRaises(ValueError):
                POLICY.validate_policy(p, "Fixture")

    def test_checker_detects_exceptions_and_does_not_certify_missing_or_shared_styles(self):
        layer = {"newspaper": "Fixture", "policy": policy()}
        report = fixture()
        self.assertEqual(POLICY.check_report(layer, report, 21)["status"], "passed")
        result = POLICY.check_report(layer, report, 23)
        self.assertEqual(result["status"], "failed")
        self.assertEqual(result["violation_count"], 1)
        self.assertEqual(next(r for r in result["results"] if r["status"] == "failed")["rule_id"], "page23-size")
        self.assertEqual(POLICY.check_report(layer, fixture(shared=True), 21)["status"], "incomplete")
        report["stories"][0]["spans"][0]["paragraph_style"] = "Renamed"
        self.assertEqual(POLICY.check_report(layer, report, 21)["status"], "incomplete")
        layer["policy"] = POLICY.empty_policy("Fixture")
        self.assertEqual(POLICY.check_report(layer, report, 21)["status"], "no_approved_rules")


class IntegrationTests(unittest.TestCase):
    def setUp(self):
        TMP_ROOT.mkdir(exist_ok=True, parents=True)
        self.temp = tempfile.TemporaryDirectory(dir=TMP_ROOT)
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.inputs = self.root / "inputs"
        for issue in ("a", "b"):
            for number in (21, 23):
                LIB.write_json(self.inputs / issue / f"{number}면.json", fixture(issue + str(number)))
        self.options = argparse.Namespace(input=self.inputs, output=self.root / "library", newspaper="Fixture", input_format="json",
            renderer=None, fallback_font=None, timeout=120, top_k=3, idml_templates=False)

    def test_only_supplied_user_rules_enter_global_and_page_layers(self):
        run, failed = LIB.build(self.options)
        self.assertEqual(failed, 0)
        integrated = json.loads((run / "page-guides/global-rules.json").read_text(encoding="utf-8"))
        self.assertEqual(integrated["policy"], POLICY.empty_policy("Fixture"))
        self.assertEqual(integrated["rule_source"], "user_only")
        self.assertFalse(integrated["inference_enabled"])
        self.assertNotIn("candidates", integrated)
        self.assertFalse((run / "page-guides/policy-draft.json").exists())
        rules_path = self.root / "reviewed-policy.jsonc"
        rules_path.write_text('// 사용자가 작성한 규칙\n' + json.dumps(policy(), ensure_ascii=False), encoding="utf-8")
        single, index = GUIDES.build_guides(run, self.root / "single", only_page=23, idml_templates=False, editorial_policy=rules_path)
        self.assertEqual(index["global_rules_summary"]["user_global_rules"], 1)
        self.assertFalse((single / "pages/0021").exists())
        effective = json.loads((single / "pages/0023/effective-rules.json").read_text(encoding="utf-8"))
        self.assertEqual(next(r for r in effective["rules"] if r["property"] == "font_size_pt")["expected"], 12)
        self.assertIn("../../global-guide.md", (single / "pages/0023/guide.md").read_text(encoding="utf-8"))
        standalone, layer = POLICY.build_layer(run, self.root / "global", rules_path)
        self.assertEqual(layer["policy"], policy())
        self.assertTrue(layer["user_policy_provided"])
        self.assertNotIn("candidates", layer)
        self.assertFalse((standalone / "policy-draft.json").exists())
        configured = argparse.Namespace(**vars(self.options))
        configured.output = self.root / "configured-library"
        configured.editorial_policy = rules_path
        configured_run, failed = LIB.build(configured)
        self.assertEqual(failed, 0)
        self.assertEqual(json.loads((configured_run / "page-guides/global-rules.json").read_text(encoding="utf-8"))["policy"], policy())
        self.assertEqual(run, LIB.build(self.options)[0])

    def test_all_cli_builders_read_the_default_line_file_and_keep_manual_review_honest(self):
        run, _ = LIB.build(self.options)
        rules_path = self.root / "rules.txt"
        rules_path.write_text('이미지의 비율을 유지한다\n기사 원문을 임의로 요약하지 않는다\n', encoding="utf-8")
        with patch.object(POLICY, "DEFAULT_POLICY_PATH", rules_path), redirect_stdout(io.StringIO()):
            self.assertEqual(POLICY.main(["build", "--library", str(run), "--output", str(self.root / "text-policy")]), 0)
            self.assertEqual(GUIDES.main(["--library", str(run), "--output", str(self.root / "text-guides"), "--no-idml-templates"]), 0)
            self.assertEqual(LIB.main(["--input", str(self.inputs), "--output", str(self.root / "text-library"), "--newspaper", "Fixture", "--input-format", "json", "--no-idml-templates"]), 0)
        pointer = json.loads((self.root / "text-policy/latest.json").read_text(encoding="utf-8"))
        rules_file = self.root / "text-policy" / pointer["global_rules"]
        layer = POLICY.read_json(rules_file)
        self.assertEqual(layer["summary"]["user_text_rules"], 2)
        self.assertEqual(layer["policy"]["global"], [])
        for output, nested in (("text-guides", ""), ("text-library", "page-guides/")):
            latest = POLICY.read_json(self.root / output / "latest.json")
            bundle = self.root / output / latest["run"]
            self.assertEqual(POLICY.read_json(bundle / (nested + "global-rules.json"))["policy"], layer["policy"])
            self.assertEqual(POLICY.read_json(bundle / (nested + "pages/0023/effective-rules.json"))["instructions"], layer["policy"]["instructions"])
            self.assertIn("이미지의 비율을 유지한다", (bundle / (nested + "global-guide.md")).read_text(encoding="utf-8"))
        LIB.write_json(self.root / "analysis.json", fixture())
        with redirect_stdout(io.StringIO()):
            self.assertEqual(POLICY.main(["check", "--rules", str(rules_file), "--analysis", str(self.root / "analysis.json"), "--page", "23", "--output", str(self.root / "manual-check.json")]), 2)
        self.assertEqual(POLICY.read_json(self.root / "manual-check.json")["status"], "manual_review_required")

    def test_standalone_does_not_read_or_promote_even_legacy_observations(self):
        self.options.legacy_context = True
        run, _ = LIB.build(self.options)
        self.assertTrue((run / "rule_candidates.json").is_file())
        read_json = POLICY.read_json
        allowed = {run / "library.json", run / "page-guides/index.json"}
        def index_only(path):
            self.assertIn(path, allowed)
            return read_json(path)
        with patch.object(POLICY, "read_json", side_effect=index_only):
            output, layer = POLICY.build_layer(run, self.root / "global")
        self.assertFalse(layer["user_policy_provided"])
        self.assertEqual(layer["policy"], POLICY.empty_policy("Fixture"))
        self.assertEqual(layer["summary"]["user_global_rules"], 0)
        self.assertFalse((output / "policy-draft.json").exists())

    def test_check_cli_exit_codes_and_invalid_policy_preserve_previous_results(self):
        run, _ = LIB.build(self.options)
        first, _ = POLICY.build_layer(run, self.root / "global")
        pointer = (self.root / "global/latest.json").read_bytes()
        bad = policy(); bad["global"][0]["approved"] = "yes"
        LIB.write_json(self.root / "bad.json", bad)
        with self.assertRaises(ValueError):
            POLICY.build_layer(run, self.root / "global", self.root / "bad.json")
        self.assertEqual(pointer, (self.root / "global/latest.json").read_bytes())
        LIB.write_json(self.root / "analysis.json", fixture())
        LIB.write_json(self.root / "rules.json", {"newspaper": "Fixture", "policy": policy()})
        args = ["check", "--analysis", str(self.root / "analysis.json"), "--rules", str(self.root / "rules.json"), "--output", str(self.root / "check.json")]
        with redirect_stdout(io.StringIO()):
            self.assertEqual(POLICY.main(args + ["--page", "21"]), 0)
            self.assertEqual(POLICY.main(args + ["--page", "23"]), 1)
            empty_rules = first / "global-rules.json"
            args[args.index("--rules") + 1] = str(empty_rules)
            self.assertEqual(POLICY.main(args + ["--page", "21"]), 2)
