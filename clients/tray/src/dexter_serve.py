"""Starts dexter-server on this computer.

    python -I dexter_serve.py MODEL_REPO REVISION CACHE_DIR PORT DEVICE

The app (engines.rs) and scripts/dexter_here.py both start it with this. The
server is made for graphics cards and uses one thread; on a processor it gets
one for each core here, which halves the time of a step.
"""

import logging
import os
import sys
from pathlib import Path

# Idle threads sleep. Spinning ones make a busy computer 30 times slower.
os.environ.setdefault("OMP_WAIT_POLICY", "PASSIVE")
# PyTorch's optional kernels want a C compiler on Intel graphics. No PC has to have one.
os.environ.setdefault("TORCH_DISABLE_NATIVE_JIT", "1")


def main() -> None:
    repo, revision, cache, port, device = sys.argv[1:]
    import dexter_server.server as server
    import torch
    from huggingface_hub import snapshot_download

    if device == "cpu":
        threads, set_threads = torch.get_num_threads(), torch.set_num_threads
        torch.set_num_threads = lambda _one: set_threads(threads)
    # The server asks for the newest model; it gets the one that was checked.
    # The install leaves .gitattributes out, and newer versions of huggingface_hub
    # refuse a model that misses a file they were not told about.
    have = {"cache_dir": cache, "local_files_only": True, "ignore_patterns": [".gitattributes"]}
    model = Path(snapshot_download(repo_id=repo, revision=revision, **have))
    server.download_model_dir = lambda: model
    # The app looks whether the port is open before it talks. That is no error,
    # and it filled the log with them.
    logging.getLogger("websockets.server").setLevel(logging.CRITICAL)
    options = ["--host", "127.0.0.1", "--port", port, "--device", device, "--keep-running"]
    server.main(["serve", *options], prog_name="dexter-server")


if __name__ == "__main__":
    main()
