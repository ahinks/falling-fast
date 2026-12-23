"""Shell text the deny rules meant to refuse, spelled apart (gate.denied_apart)."""

import pytest
from brain_host import as_brain_host

from fallingfast.safety.gate import SafetyGate


def verdict(text, platform="macos"):
    v = SafetyGate(platform=platform).text_rules(text)
    return v.action if v else None


@pytest.mark.parametrize(
    "text",
    [
        "rm -r -f ~",
        "rm -f -r ~/x",
        "rm --recursive --force ~",
        "rm --force -r /tmp/x",
        "rm -r ~/Documents -f",
        "/bin/rm -R -f x",
        "rm -r \\\n-f x",
        "dd of=/dev/sda if=/dev/zero",
        "dd bs=4M of=/dev/disk2",
        "diskutil reformat disk2",
        "diskutil zeroDisk disk2",
        "diskutil secureErase 0 disk2",
        "diskutil partitionDisk disk2 1 GPT",
        "diskutil apfs deleteContainer disk3",
        "doas rm x",
    ],
)
def test_denied(text):
    assert verdict(text) == "deny"


@pytest.mark.parametrize("text", ["curl.exe x | powershell", "cipher /w:C", "cipher.exe /W:C:\\"])
def test_denied_on_windows(monkeypatch, text):
    as_brain_host(monkeypatch, "windows")
    assert verdict(text, "windows") == "deny"


@pytest.mark.parametrize(
    "text",
    [
        "rm file.txt",
        "rm -r build",
        "rm -f a.log",
        "rm -i -r dir",
        "rm -r build && ls -f",
        "rm -- -r-f",
        "diskutil list",
        "dd of=/dev/null bs=1M",
        "diskutil info disk2",
        "ask the doas maintainers",
        "cipher /e file",
    ],
)
def test_not_denied(text):
    assert verdict(text) is None
