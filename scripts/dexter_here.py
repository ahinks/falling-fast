"""Test Dexter-1 on this computer: one command, one short result to paste back.

    uv run --no-project scripts/dexter_here.py                 # the processor
    uv run --no-project scripts/dexter_here.py --on intel      # Intel graphics
    uv run --no-project scripts/dexter_here.py --on nvidia     # or amd (Linux)

It downloads about 5 GB once (the model is 4.4 GB, the rest is PyTorch) into
.scratch/dexter here, starts Dexter on this computer only, shows it our own test
pictures (benchmarks/pointer) and stops it. It never looks at your screen and
never moves your mouse. Delete .scratch/dexter to remove all of it.

The versions are the ones the app installs (clients/tray/src/engines.rs).
"""

import argparse
import json
import os
import re
import socket
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
HOME = ROOT / ".scratch" / "dexter"
PINS = dict(
    re.findall(r'const (\w+): &str = "([^"]+)"', (ROOT / "clients/tray/src/engines.rs").read_text(encoding="utf-8"))
)
# How the app calls it, PyTorch's index, and the device name in PyTorch.
KINDS = {"cpu": ("cpu", "cpu"), "intel": ("xpu", "xpu"), "nvidia": ("cu128", "cuda:0"), "amd": ("rocm7.1", "cuda:0")}
FETCH = (
    "import sys; from huggingface_hub import snapshot_download as get; "
    "get(repo_id=sys.argv[1], revision=sys.argv[2], ignore_patterns=['.gitattributes'])"
)
SERVE = ROOT / "clients/tray/src/dexter_serve.py"  # as the app starts it


def python(venv: Path) -> str:
    return str(venv / ("Scripts/python.exe" if os.name == "nt" else "bin/python"))


def run(*command: str, **env: str) -> None:
    subprocess.run(command, check=True, cwd=ROOT, env={**os.environ, **env})


def install(venv: Path, index: str, done: Path) -> None:
    if done.exists():
        return
    source = f"{PINS['DEXTER_REPO']}/archive/{PINS['DEXTER_COMMIT']}.tar.gz"
    pip = ("uv", "pip", "install", "--python", python(venv))
    run("uv", "venv", "--clear", "--python", PINS["PYTHON"], str(venv))
    run(*pip, "--index-url", f"https://download.pytorch.org/whl/{index}", PINS["TORCH"], PINS["TORCHVISION"])
    parts = [f"dexter-{p} @ {source}#subdirectory=src/{p}" for p in ("interfaces", "server")]
    run(*pip, "--no-sources", *parts)
    done.touch()


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def main() -> None:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--on", choices=KINDS, default="cpu", help="what runs the model")
    p.add_argument(
        "--only", help="one picture only, for a quick look: settings, mail, toolbar, table, calendar, dialog"
    )
    args = p.parse_args()
    index, device = KINDS[args.on]
    HOME.mkdir(parents=True, exist_ok=True)
    server, brain = HOME / f"server-{args.on}", HOME / "brain"
    hub = {"HF_HOME": str(HOME / "hf"), "HF_HUB_DISABLE_TELEMETRY": "1"}
    install(server, index, HOME / f"server-{args.on}.done")
    if not (HOME / "brain.done").exists():
        run("uv", "venv", "--clear", "--python", PINS["PYTHON"], str(brain))
        run("uv", "pip", "install", "--python", python(brain), "-e", ".")
        (HOME / "brain.done").touch()
    model = (PINS["WEIGHTS_REPO"], PINS["WEIGHTS_REVISION"])
    run(python(server), "-c", FETCH, *model, **hub)

    port, log = free_port(), HOME / "server.log"
    print(f"Starting Dexter on {args.on} (this may take a few minutes) ...", flush=True)
    with log.open("w") as out:
        dexter = subprocess.Popen(
            [python(server), "-I", str(SERVE), *model, str(HOME / "hf" / "hub"), str(port), device],
            stdout=out,
            stderr=out,
            env={**os.environ, **hub, "HF_HUB_OFFLINE": "1"},
        )
    try:
        for _ in range(600):
            if dexter.poll() is not None:
                sys.exit(
                    f"Dexter stopped while starting. The end of its log:\n{log.read_text(errors='replace')[-1500:]}"
                )
            try:
                socket.create_connection(("127.0.0.1", port), 1).close()
                break
            except OSError:
                time.sleep(1)
        results = []
        for mode in (["--no-hurry"], []):
            out = HOME / f"result-{args.on}{'-no-hurry' if mode else ''}.json"
            print("\nHow well it points:" if mode else "\nAs in the app (at most 20 s each):", flush=True)
            only = ["--only", args.only] if args.only else []
            bench = [python(brain), "scripts/bench_pointer.py", f"dexter:ws://127.0.0.1:{port}/ws"]
            run(*bench, *mode, *only, "--note", args.on, "--out", str(out))
            results.append(json.loads(out.read_text(encoding="utf-8")))
    finally:
        dexter.terminate()
        dexter.wait(30)
    exact, live = results
    print("\n----- paste this back -----")
    print(f"Dexter on {args.on}, {exact['cpu']}, {sys.platform}")
    print(f"step {exact['median_step_ms']} ms; points right {exact['hits']} of {exact['of']} without hurry")
    print(f"in the app's time: {live['hits']} of {live['of']}, median {live['median_seconds']} s")


if __name__ == "__main__":
    main()
