"""An advisory the dependency check ignores (Makefile, AUDIT_IGNORE) stays harmless."""

import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def test_the_only_ignored_advisory_is_pillows_imagemath_and_nothing_uses_it():
    ignored = re.search(r"^AUDIT_IGNORE := (.*)$", (ROOT / "Makefile").read_text(encoding="utf-8"), re.M).group(1)
    assert ignored.split() == ["--ignore-vuln", "CVE-2026-137940"]
    users = [p for p in (ROOT / "src").rglob("*.py") if "ImageMath" in p.read_text(encoding="utf-8")]
    assert users == []
