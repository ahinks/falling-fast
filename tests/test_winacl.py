"""Who may replace a program we start, on Windows (the POSIX side: test_chatgpt_provider.py)."""

from __future__ import annotations

import shutil
import subprocess
import sys
from pathlib import Path
from types import SimpleNamespace

import pytest

from fallingfast import _winacl
from fallingfast.providers import chatgpt

ME, OTHER = "S-1-5-21-1-2-3-1001", "S-1-5-21-1-2-3-1002"
SYSTEM, ADMINS, USERS, EVERYONE = "S-1-5-18", "S-1-5-32-544", "S-1-5-32-545", "S-1-1-0"
FULL, MODIFY, READ = 0x1F01FF, 0x1301BF, 0x1200A9
OURS = [(0, 0, FULL, SYSTEM), (0, 0, FULL, ADMINS), (0, 0, FULL, ME)]


@pytest.mark.parametrize(
    "owner,entries,safe",
    [
        (ME, OURS, True),
        (ADMINS, OURS, True),
        (ME, [*OURS, (0, 0, READ, USERS)], True),  # others may read and run it
        (ME, [*OURS, (0, 0x0B, FULL, EVERYONE)], True),  # only for what is made inside it
        (ME, [(1, 0, FULL, EVERYONE), *OURS], True),  # a refusal gives nobody anything
        (ME, [*OURS, (0, 0, FULL, "S-1-3-4")], True),  # its owner, who is us
        (ME, [*OURS, (0, 0, FULL, "S-1-15-3-1024-1-2-3")], True),  # a sandboxed app that we run
        (ME, [*OURS, (0, 0, FULL, "S-1-15-2-1")], False),  # every sandboxed app
        (OTHER, OURS, False),
        (ME, [*OURS, (0, 0, MODIFY, USERS)], False),
        (ME, [*OURS, (0, 0, 0x2, EVERYONE)], False),  # may add a file to the folder
        (ME, [*OURS, (0, 0, 0x40000, OTHER)], False),  # may change who may change it
        (ME, [*OURS, (9, 0, MODIFY, OTHER)], False),
        (ME, [*OURS, (5, 0, READ, "")], False),  # a kind we do not read
        (ME, None, False),  # no list: open to all
    ],
)
def test_only_us_and_the_system_may_change_it(owner, entries, safe):
    assert _winacl.only_ours(owner, entries, ME) is safe


def test_an_unknown_user_trusts_nothing():
    assert not _winacl.only_ours("", OURS, "")


def test_windows_install_folders(tmp_path):
    env = {"LOCALAPPDATA": str(tmp_path / "L"), "APPDATA": str(tmp_path / "R")}
    dirs = [Path(d).relative_to(tmp_path).as_posix() for d in chatgpt._windows_dirs(tmp_path, env)]
    assert dirs[0] == "L/Programs/OpenAI/Codex/bin"
    assert (
        "R/npm/node_modules/@openai/codex/node_modules/@openai/codex-win32-x64/vendor/x86_64-pc-windows-msvc/bin"
        in dirs
    )


@pytest.mark.skipif(sys.platform != "win32", reason="Windows access lists")
@pytest.mark.parametrize("open_to_all", [None, "file", "folder"])
def test_a_program_others_can_replace_is_refused(tmp_path, monkeypatch, open_to_all):
    monkeypatch.setenv("LOCALAPPDATA", str(tmp_path))
    exe = tmp_path / "Programs/OpenAI/Codex/bin/codex.exe"
    exe.parent.mkdir(parents=True)
    shutil.copyfile(sys.executable, exe)
    if open_to_all:
        what = exe if open_to_all == "file" else exe.parent
        subprocess.run(["icacls", str(what), "/grant", "*S-1-1-0:(M)"], check=True, capture_output=True)
    found = None if open_to_all else str(exe)
    assert chatgpt.find_codex(None, env={}, home=tmp_path / "nobody") == found
    if open_to_all:
        assert str(exe) in chatgpt.why_missing(None, env={}, home=tmp_path / "nobody")
    assert chatgpt.find_codex(SimpleNamespace(codex_bin=str(exe)), env={}) == found
    # npm's codex.cmd is never picked: it would go through cmd.exe.
    (tmp_path / "npm").mkdir()
    (tmp_path / "npm/codex.cmd").write_text("@echo off\n")
    exe.unlink()
    real = Path(chatgpt._npm_dirs(tmp_path / "npm")[0]) / "codex.exe"
    real.parent.mkdir(parents=True)
    shutil.copyfile(sys.executable, real)
    assert chatgpt.find_codex(None, env={"PATH": str(tmp_path / "npm")}, home=tmp_path / "nobody") == str(real)
    real.unlink()
    assert chatgpt.find_codex(None, env={"PATH": str(tmp_path / "npm")}, home=tmp_path / "nobody") is None
