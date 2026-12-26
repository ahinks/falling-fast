#!/usr/bin/env python3
"""Pack the extension: dist/chrome (also for Edge) and dist/firefox, as folders
to load, and one zip file each for the stores.

    python3 clients/browser/build.py [OUT] [--update-url URL] [--build N]

--update-url: where Firefox looks for a newer one. Only for the file we hand out
ourselves (scripts/ci/stores.py firefox): Mozilla's store refuses it.
--build: a fourth number for the Firefox version. Mozilla signs a version once,
so a release that is built again needs another.
"""

import argparse
import json
import sys
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[1] / "src"))

from fallingfast.browser.install import unpack  # noqa: E402


def for_store(browser: str, manifest: dict, update_url: str = "", number: str = "") -> dict:
    """The manifest as the store takes it."""
    if browser != "firefox":
        # It only fixes the id of the folder loaded by hand. The Chrome store
        # refuses a first upload with it and gives an id of its own.
        return {k: v for k, v in manifest.items() if k != "key"}
    if update_url:
        manifest["browser_specific_settings"]["gecko"]["update_url"] = update_url
    if number:
        manifest["version"] += f".{number}"
    return manifest


def build(out: Path, update_url: str = "", number: str = "") -> list[Path]:
    made = []
    for browser, folder in unpack(out).items():
        made.append(out / f"falling-fast-{browser}.zip")
        with zipfile.ZipFile(made[-1], "w", zipfile.ZIP_DEFLATED) as z:
            for f in sorted(folder.rglob("*")):
                if f.is_file():
                    data = f.read_bytes()
                    if f == folder / "manifest.json":
                        manifest = for_store(browser, json.loads(data), update_url, number)
                        data = (json.dumps(manifest, indent=2) + "\n").encode()
                    info = zipfile.ZipInfo(f.relative_to(folder).as_posix())  # no dates: same files, same zip
                    info.external_attr = 0o644 << 16
                    z.writestr(info, data, zipfile.ZIP_DEFLATED)
    return made


if __name__ == "__main__":
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("out", nargs="?", type=Path, default=HERE / "dist")
    ap.add_argument("--update-url", default="")
    ap.add_argument("--build", default="", dest="number")
    args = ap.parse_args()
    for path in build(args.out, args.update_url, args.number):
        print(path)
