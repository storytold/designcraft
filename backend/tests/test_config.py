from pathlib import Path

import pytest

from render_api.config import ROOT, Settings


@pytest.mark.parametrize("working_directory", ["backend", "tmp"])
def test_settings_keep_repository_paths_when_working_directory_changes(
    monkeypatch, tmp_path, working_directory
):
    monkeypatch.chdir(ROOT / "backend" if working_directory == "backend" else tmp_path)
    values = {
        "IDML_RENDER_BIN": "target/debug/idml-render.exe",
        "DESIGNCRAFT_CLI_BIN": "target/debug/designcraft-cli.exe",
        "IDML_API_DATA_DIR": "tmp/editorial-api",
        "IDML_FONT_DIR": "test/fonts",
        "IDML_EDITORIAL_POLICY": "corpus/editorial-rules.txt",
        "IDML_API_FINAL_DIR": "test/output/web-editorial",
    }
    for key, value in values.items():
        monkeypatch.setenv(key, value)
    settings = Settings.from_env()
    for field, variable in {
        "renderer": "IDML_RENDER_BIN",
        "cli": "DESIGNCRAFT_CLI_BIN",
        "data_dir": "IDML_API_DATA_DIR",
        "font_dir": "IDML_FONT_DIR",
        "policy_path": "IDML_EDITORIAL_POLICY",
        "final_dir": "IDML_API_FINAL_DIR",
    }.items():
        assert getattr(settings, field) == ROOT / Path(values[variable])
