import json

from render_api.app import create_app
from render_api.config import ROOT


def test_frontend_openapi_contract_matches_running_server():
    contract = json.loads((ROOT / "backend/docs/openapi.json").read_text(encoding="utf-8"))
    assert create_app().openapi() == contract, (
        "Regenerate backend/docs/openapi.json before generating frontend types"
    )
