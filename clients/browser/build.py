#!/usr/bin/env python3
"""Pack the extension: dist/chrome (also for Edge) and dist/firefox, as folders to load and as zip files."""

import shutil
import sys
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent


def build(out: Path) -> list[Path]:
    made = []
    for browser in ("chrome", "firefox"):
        folder = out / browser
        shutil.rmtree(folder, ignore_errors=True)
        shutil.copytree(HERE / "extension", folder)
        firefox = folder / "manifest.firefox.json"
        if browser == "firefox":
            firefox.replace(folder / "manifest.json")
        else:
            firefox.unlink()
        made.append(out / f"falling-fast-{browser}.zip")
        with zipfile.ZipFile(made[-1], "w", zipfile.ZIP_DEFLATED) as z:
            for f in sorted(folder.rglob("*")):
                if f.is_file():
                    info = zipfile.ZipInfo(f.relative_to(folder).as_posix())  # no dates: same files, same zip
                    info.external_attr = 0o644 << 16
                    z.writestr(info, f.read_bytes(), zipfile.ZIP_DEFLATED)
    return made


if __name__ == "__main__":
    for path in build(Path(sys.argv[1]) if len(sys.argv) > 1 else HERE / "dist"):
        print(path)
