"""One version for a release: every copy matches pyproject.toml, and the Release
workflow refuses a tag that does not. A copy that lags makes a release that
reports the wrong version (fallingfast --version, the MSI)."""

from __future__ import annotations

import json
import re
import tomllib
from pathlib import Path

import fallingfast

ROOT = Path(__file__).resolve().parents[1]
VERSION = tomllib.loads((ROOT / "pyproject.toml").read_text(encoding="utf-8"))["project"]["version"]


def test_the_version_is_a_release_version():
    assert re.fullmatch(r"\d+\.\d+\.\d+", VERSION), VERSION


def test_the_package_reports_it():
    assert fallingfast.__version__ == VERSION


def test_the_client_crates_and_their_lock_entries_carry_it():
    cargo = tomllib.loads((ROOT / "clients" / "Cargo.toml").read_text(encoding="utf-8"))
    assert cargo["workspace"]["package"]["version"] == VERSION
    lock = tomllib.loads((ROOT / "clients" / "Cargo.lock").read_text(encoding="utf-8"))
    ours = {
        p["name"]: p["version"] for p in lock["package"] if p["name"].startswith("fallingfast-") and "source" not in p
    }
    assert ours, "no workspace crates in Cargo.lock"
    assert {name: VERSION for name in ours} == ours


def test_the_browser_extension_carries_it():
    folder = ROOT / "src" / "fallingfast" / "browser" / "extension"
    for name in ("manifest.json", "manifest.firefox.json"):
        assert json.loads((folder / name).read_text(encoding="utf-8"))["version"] == VERSION


def test_the_msi_build_defaults_to_it():
    script = (ROOT / "clients" / "windows" / "packaging" / "build-msi.ps1").read_text(encoding="utf-8")
    m = re.search(r'\[string\] \$Version = "([^"]+)"', script)
    assert m and m.group(1) == VERSION


def test_the_msi_check_example_names_it():
    script = (ROOT / "clients" / "windows" / "packaging" / "check-msi.ps1").read_text(encoding="utf-8")
    assert re.findall(r"out/FallingFast-(\d+\.\d+\.\d+)-x64\.msi", script) == [VERSION]


def test_the_release_workflow_refuses_a_tag_for_another_version():
    text = (ROOT / ".github" / "workflows" / "release.yml").read_text(encoding="utf-8")
    job = re.search(r"(?ms)^  version:\n(.*?)(?=^  [\w-]+:\n)", text)
    assert job, "no version job in release.yml"
    assert "pyproject.toml" in job.group(1) and "GITHUB_REF_NAME" in job.group(1)
    for build in ("appimage", "msi"):
        m = re.search(rf"(?ms)^  {build}:\n(.*?)(?=^  [\w-]+:\n)", text)
        assert m and re.search(r"^    needs: \[?version\]?$", m.group(1), re.M), f"{build} must need version"
