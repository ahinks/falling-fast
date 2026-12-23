"""The starter the tray hands to Dexter-1's own Python (clients/tray/src/dexter_serve.py)."""

import runpy
import sys
import types
from pathlib import Path

import pytest

SERVE = Path(__file__).resolve().parents[1] / "clients/tray/src/dexter_serve.py"


def test_a_model_without_gitattributes_starts(monkeypatch):
    """The install leaves that file out, and huggingface_hub 1.33 then refused the whole model."""
    asked = {}

    class Asked(Exception):
        pass

    def snapshot_download(**kw):
        asked.update(kw)
        raise Asked

    for name in ("dexter_server", "dexter_server.server", "huggingface_hub", "uvicorn", "torch"):
        monkeypatch.setitem(sys.modules, name, types.ModuleType(name))
    sys.modules["dexter_server"].server = sys.modules["dexter_server.server"]
    sys.modules["huggingface_hub"].snapshot_download = snapshot_download
    monkeypatch.setattr(sys, "argv", [str(SERVE), "some/model", "rev", "/cache", "1", "cuda"])
    with pytest.raises(Asked):
        runpy.run_path(str(SERVE), run_name="__main__")
    assert asked["local_files_only"] and ".gitattributes" in asked["ignore_patterns"]
