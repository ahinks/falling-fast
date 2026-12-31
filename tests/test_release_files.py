"""scripts/ci/release_files.py: only installers, the cask, the SBOM and
SHA256SUMS reach a release, and release.yml checks dist/ before uploading it."""

from __future__ import annotations

import hashlib
import importlib.util
import re
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("release_files", ROOT / "scripts" / "ci" / "release_files.py")
release_files = importlib.util.module_from_spec(spec)
spec.loader.exec_module(release_files)


def make(dist: Path, names: list[str], sums: dict[str, str] | None = None) -> Path:
    dist.mkdir()
    for name in names:
        (dist / name).write_bytes(name.encode())
    if sums is None:
        sums = {n: hashlib.sha256(n.encode()).hexdigest() for n in names}
    (dist / "SHA256SUMS").write_text("".join(f"{d}  {n}\n" for n, d in sums.items()))
    return dist


RELEASE = [
    "FallingFast-linux-x86_64.AppImage",
    "FallingFast-windows-x64.msi",
    "fallingfast-sbom.spdx.json",
    "falling-fast-firefox.xpi",
    "firefox-updates.json",
]


def test_the_expected_release_passes(tmp_path, capsys):
    dist = make(tmp_path / "dist", RELEASE)
    assert release_files.problems(dist) == []
    assert release_files.main(["x", str(dist)]) == 0
    assert "release files: ok" in capsys.readouterr().out


def test_one_installer_is_enough(tmp_path):
    assert release_files.problems(make(tmp_path / "dist", ["FallingFast-linux-x86_64.AppImage"])) == []


@pytest.mark.parametrize("extra", ["falling-fast-logo-light.png", "demo.gif", "build.log", "FallingFast.dmg"])
def test_any_other_file_fails(tmp_path, extra):
    dist = make(tmp_path / "dist", RELEASE + [extra])
    assert f"not a release file: {extra}" in release_files.problems(dist)
    assert release_files.main(["x", str(dist)]) == 1


def test_a_subfolder_fails(tmp_path):
    dist = make(tmp_path / "dist", RELEASE)
    (dist / "assets").mkdir()
    assert "not a release file: assets" in release_files.problems(dist)


def test_no_installer_fails(tmp_path):
    assert "no installer in the release" in release_files.problems(
        make(tmp_path / "dist", ["fallingfast-sbom.spdx.json"])
    )


def test_sha256sums_must_match_the_files_exactly(tmp_path):
    good = {n: hashlib.sha256(n.encode()).hexdigest() for n in RELEASE}
    missing = dict(good)
    del missing["FallingFast-windows-x64.msi"]
    assert "SHA256SUMS does not list FallingFast-windows-x64.msi" in release_files.problems(
        make(tmp_path / "a", RELEASE, missing)
    )
    wrong = dict(good, **{"FallingFast-linux-x86_64.AppImage": "0" * 64})
    assert "SHA256SUMS has the wrong SHA-256 for FallingFast-linux-x86_64.AppImage" in release_files.problems(
        make(tmp_path / "b", RELEASE, wrong)
    )
    ghost = dict(good, **{"extra.bin": "0" * 64})
    assert "SHA256SUMS lists extra.bin, which is not in the release" in release_files.problems(
        make(tmp_path / "c", RELEASE, ghost)
    )
    dist = make(tmp_path / "d", RELEASE)
    (dist / "SHA256SUMS").unlink()
    assert "SHA256SUMS is missing" in release_files.problems(dist)


def test_binary_mode_lines_are_read(tmp_path):
    dist = make(tmp_path / "dist", RELEASE)
    text = (dist / "SHA256SUMS").read_text().replace("  ", " *")
    (dist / "SHA256SUMS").write_text(text)
    assert release_files.problems(dist) == []


def test_release_yml_releases_dist_only_after_the_check():
    job = (ROOT / ".github" / "workflows" / "release.yml").read_text().split("\n  release:\n", 1)[1]
    assert not re.search(r"(?<![\w/.-])assets/", job.replace("assets/ folder", "")), (
        "the release job must not use assets/"
    )
    check = job.index("python3 scripts/ci/release_files.py dist")
    for use in ("subject-path: dist/*", 'gh release upload "$TAG" dist/*', 'gh release create "$TAG" dist/*'):
        assert check < job.index(use), use
    assert "path: dist" in job
    assert re.search(r'gh release upload "\$TAG" dist/\* --clobber && break', job), "tried again, not left empty"


def test_release_yml_drafts_by_hand_without_a_public_tag():
    text = (ROOT / ".github" / "workflows" / "release.yml").read_text()
    assert "workflow_dispatch:" in text and "!= refs/heads/main" in text
    # The build must take the version from the version job: by hand, the ref is main.
    assert "TAG: ${{ github.ref_name }}" not in text
    create = next(line for line in text.splitlines() if "gh release create" in line)
    assert "--draft" in create and "--verify-tag" not in create and '--target "$GITHUB_SHA"' in create
    assert "--draft=false" not in text
    # Publishing makes the tag, which starts this again: no job may build then.
    assert text.count("needs.version.outputs.build == 'true'") == 5


def test_no_key_leaves_the_release_as_it_was():
    """Signing and the stores run only with their secrets, and a secret is never written to a file or the log."""
    folder = ROOT / ".github" / "workflows"

    def jobs(name):
        text = (folder / name).read_text().split("\njobs:\n", 1)[1]
        parts = re.split(r"(?m)^  ([\w-]+):\n", text)
        return dict(zip(parts[1::2], parts[2::2], strict=True))

    release, stores = jobs("release.yml"), jobs("stores.yml")
    assert "&& needs.version.outputs.signing != 'none'\n" in release["msi-sign"]
    assert "&& needs.version.outputs.firefox == 'true'\n" in release["firefox"]
    assert "needs: [version, appimage, msi, msi-sign, firefox]" in release["release"]
    # The job that builds, with everything it downloads, can ask nobody for a signature.
    assert "id-token" not in release["msi"] and "secrets." not in release["msi"]
    for job in ("chrome", "edge"):
        assert f"    if: needs.ready.outputs.{job} == 'true'\n" in stores[job]
    for text in (*release.values(), *stores.values()):
        for line in text.splitlines():  # only as a setting of a step, never inside a command
            if "secrets." in line:
                assert re.fullmatch(r" +[\w-]+: \$\{\{ secrets\.[^}]+ \}\}", line), line
