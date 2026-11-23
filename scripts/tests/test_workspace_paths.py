"""Publication preserves final results and confines incomplete/duplicate work to tmp."""

import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import workspace_paths as PATHS


class WorkspaceTests(unittest.TestCase):
    def setUp(self):
        PATHS.TMP_ROOT.mkdir(parents=True, exist_ok=True)
        self.temp = tempfile.TemporaryDirectory(dir=PATHS.TMP_ROOT)
        self.root = Path(self.temp.name).resolve()
        self.patches = [patch.object(PATHS, "ROOT", self.root), patch.object(PATHS, "TMP_ROOT", self.root / "tmp")]
        for item in self.patches:
            item.start()
        self.addCleanup(self.temp.cleanup)
        self.addCleanup(self.stop_patches)

    def stop_patches(self):
        for item in reversed(self.patches):
            item.stop()

    def staged(self, content="verified"):
        result, work = PATHS.new_workspace("analysis")
        result.mkdir()
        (result / "result.json").write_text(content)
        (work / "debug.log").write_text("diagnostics")
        return result, work

    def test_publication_moves_only_results_and_retains_diagnostics(self):
        result, work = self.staged()
        output = self.root / "outputs"
        final = PATHS.publish_run(result, output)
        self.assertEqual(final.parent, output)
        self.assertFalse(result.exists())
        self.assertTrue((final / "result.json").is_file())
        self.assertTrue((work / "debug.log").is_file())
        self.assertFalse((final / "debug.log").exists())

    def test_identical_retry_stays_in_tmp_but_changed_bytes_publish(self):
        result, _ = self.staged()
        output = self.root / "outputs"
        first = PATHS.publish_run(result, output)
        (output / "latest.json").write_text(json.dumps({"run": first.name}))
        retry, _ = self.staged()
        self.assertEqual(PATHS.publish_run(retry, output), first)
        self.assertTrue(retry.is_relative_to(PATHS.TMP_ROOT))
        self.assertTrue(retry.is_dir())
        changed, _ = self.staged("modified")
        self.assertNotEqual(PATHS.publish_run(changed, output), first)
        self.assertEqual((first / "result.json").read_text(), "verified")

    def test_unpublished_work_and_invalid_publications_do_not_touch_outputs(self):
        result, work = self.staged()
        output = self.root / "outputs"
        self.assertFalse(output.exists())
        with self.assertRaises(ValueError):
            PATHS.publish_run(result, result.parent)
        with self.assertRaises(ValueError):
            PATHS.publish_run(work, output)
        with self.assertRaises(ValueError):
            PATHS.new_workspace("../escape")
        self.assertFalse(output.exists())
        self.assertTrue(result.is_dir())

    def test_transient_windows_directory_lock_retries_the_same_atomic_move(self):
        result, _ = self.staged()
        real_rename = Path.rename
        attempts = []
        def rename(source, destination):
            attempts.append((source, destination))
            if len(attempts) < 3:
                error = PermissionError('temporary Windows sharing lock')
                error.winerror = 5
                raise error
            return real_rename(source, destination)
        with patch.object(Path, 'rename', autospec=True, side_effect=rename), patch.object(PATHS.time, 'sleep'):
            final = PATHS.publish_run(result, self.root / 'outputs')
        self.assertEqual(len(attempts), 3)
        self.assertEqual(len(set(attempts)), 1)
        self.assertEqual((final / 'result.json').read_text(), 'verified')

    def test_persistent_windows_lock_leaves_staging_and_existing_outputs_intact(self):
        result, _ = self.staged()
        error = PermissionError('persistent Windows lock')
        error.winerror = 5
        output = self.root / 'outputs'
        with patch.object(Path, 'rename', side_effect=error) as rename, patch.object(PATHS.time, 'sleep'):
            with self.assertRaises(PermissionError):PATHS.publish_run(result, output)
        self.assertEqual(rename.call_count, 8)
        self.assertTrue(result.is_dir())
        self.assertEqual(list(output.iterdir()), [])


if __name__ == "__main__":
    unittest.main()
