"""The wake phrase "hey falling fast", heard on this computer.

`fallingfast wake` reads 16 kHz mono 16-bit little-endian PCM from stdin and
writes `ready`, then `wake` each time the phrase is heard. The caller keeps the
microphone: nothing here opens it, writes audio anywhere or opens a socket.

It runs all day beside the user's other work, so silence never reaches the
model: a cheap energy gate passes only sound, with half a second from before
it (the start of the phrase) and one second after it.

Needs the `wake` extra (sherpa-onnx, numpy) on Python 3.12 or newer. The model
is fetched once with `fallingfast wake --install`, checked against the SHA-256
below; only the four files the spotter reads are kept.

The tray app runs this one file by itself, in an environment of its own that
holds only what it needs: `python wake.py FOLDER` listens, with the model in
FOLDER; `--install` downloads it there.
"""

from __future__ import annotations

import array
import hashlib
import importlib.metadata
import math
import os
import shutil
import sys
import tarfile
import tempfile
from collections import deque
from operator import mul
from pathlib import Path, PurePosixPath
from typing import Callable, Protocol

import httpx

RATE = 16_000
FRAME = RATE // 50  # 20 ms, the gate's step

MODEL = "sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01"
URL = f"https://github.com/k2-fsa/sherpa-onnx/releases/download/kws-models/{MODEL}.tar.bz2"
ARCHIVE_BYTES = 17_626_723
ARCHIVE_SHA256 = "f170013b4716e41b62b9bfd809687c207cef798ef9bc6534d524e17af9b6561a"
ENCODER = "encoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx"
DECODER = "decoder-epoch-12-avg-2-chunk-16-left-64.onnx"  # the int8 one is not used
JOINER = "joiner-epoch-12-avg-2-chunk-16-left-64.int8.onnx"
FILES = {ENCODER: 4_807_159, DECODER: 1_063_189, JOINER: 163_380, "tokens.txt": 5_006}

# "HEY FALLING FAST" in the model's word pieces (its bpe.model), written out so
# sentencepiece is not needed. Score and threshold were measured on synthetic voices.
KEYWORD = "▁HE Y ▁FA LL ING ▁FA S T :3.0 #0.1 @hey_falling_fast"

PRE_ROLL = 25  # frames: 0.5 s
HANG = 50  # frames: 1 s
START = 3  # loud frames in a row that open the gate; a key click is shorter
MIN_DB = -55.0  # quieter than this is never sound
MARGIN_DB = 8.0  # above the noise floor
FLOOR_BLOCK = 25  # the floor is the quietest frame of the last 5 s, in 0.5 s blocks
FLOOR_BLOCKS = 10
REFRACTORY = 2 * RATE  # samples the phrase is ignored for after a wake

UNSUPPORTED = f"The wake phrase needs Python 3.12 or newer and this is {sys.version_info[0]}.{sys.version_info[1]}."
NO_RUNTIME = (
    "The wake phrase is not part of this brain (the wake extra); in a source install, run "
    ".venv/bin/python -m pip install -e '.[wake]' in the Falling Fast folder."
)
NOT_INSTALLED = "The wake phrase model is not downloaded; run: fallingfast wake --install"


class WakeError(RuntimeError):
    """The wake phrase cannot run. The message is one sentence for the user."""


class Spotter(Protocol):
    def accept(self, pcm: bytes) -> bool:
        """Take more sound; True when the phrase is in it."""

    def reset(self) -> None:
        """Silence follows: forget what was heard."""


def level_db(frame: bytes) -> float:
    """Loudness in dBFS, without the microphone's constant offset."""
    samples = array.array("h", frame)
    if sys.byteorder == "big":
        samples.byteswap()
    n = len(samples)
    mean = sum(samples) / n
    power = sum(map(mul, samples, samples)) / n - mean * mean
    return 10 * math.log10(power / 32768.0**2) if power > 0 else -120.0


class Gate:
    """Which frames the model gets. The noise floor follows the quietest recent
    frame, so a fan closes the gate after a few seconds and speech, which has
    gaps, does not raise it."""

    def __init__(self) -> None:
        self.open = False
        self._pre: deque[bytes] = deque(maxlen=PRE_ROLL)
        self._mins: deque[float] = deque(maxlen=FLOOR_BLOCKS)
        self._low = math.inf
        self._count = self._loud = self._quiet = 0

    def feed(self, frame: bytes) -> list[bytes]:
        db = level_db(frame)
        self._low = min(self._low, db)
        floor = min(self._low, min(self._mins, default=math.inf))
        self._count += 1
        if self._count == FLOOR_BLOCK:
            self._mins.append(self._low)
            self._low, self._count = math.inf, 0
        loud = db > max(MIN_DB, floor + MARGIN_DB)
        if self.open:
            self._quiet = 0 if loud else self._quiet + 1
            if self._quiet > HANG:
                self.open = False
                self._loud = 0
                self._pre.append(frame)
                return []
            return [frame]
        self._pre.append(frame)
        self._loud = self._loud + 1 if loud else 0
        if self._loud < START:
            return []
        self.open, self._quiet = True, 0
        out = list(self._pre)
        self._pre.clear()
        return out


class Listener:
    """Audio in pieces of any size, `wake` out through `emit`."""

    def __init__(self, spotter: Spotter, emit: Callable[[str], None]):
        self.spotter, self.emit = spotter, emit
        self.gate = Gate()
        self._rest = b""
        self._samples = 0  # all audio so far, silence too: the clock
        self._deaf_until = 0

    def feed(self, pcm: bytes) -> None:
        data = self._rest + pcm
        size = FRAME * 2
        end = len(data) - len(data) % size
        self._rest = data[end:]
        for at in range(0, end, size):
            self._samples += FRAME
            was_open = self.gate.open
            frames = self.gate.feed(data[at : at + size])
            if frames:
                if self.spotter.accept(b"".join(frames)) and self._samples >= self._deaf_until:
                    self._deaf_until = self._samples + REFRACTORY
                    self.emit("wake")
            elif was_open:
                self.spotter.reset()


def listen(spotter: Spotter, read: Callable[[], bytes], emit: Callable[[str], None]) -> None:
    """`ready`, then events until `read` returns nothing (end of input)."""
    emit("ready")
    listener = Listener(spotter, emit)
    while data := read():
        listener.feed(data)


# ---------------------------------------------------------------- the engine


class SherpaSpotter:
    def __init__(self, folder: Path):
        # numpy's BLAS would start a thread per core.
        os.environ.setdefault("OPENBLAS_NUM_THREADS", "1")
        os.environ.setdefault("OMP_NUM_THREADS", "1")
        import numpy
        import sherpa_onnx

        self._np = numpy
        fd, keywords = tempfile.mkstemp(suffix=".txt")
        try:
            with os.fdopen(fd, "w", encoding="utf-8") as f:
                f.write(KEYWORD + "\n")
            self._kws = sherpa_onnx.KeywordSpotter(
                tokens=str(folder / "tokens.txt"),
                encoder=str(folder / ENCODER),
                decoder=str(folder / DECODER),
                joiner=str(folder / JOINER),
                keywords_file=keywords,
                num_threads=1,
                provider="cpu",
            )
        finally:
            Path(keywords).unlink(missing_ok=True)
        self._stream = None

    def accept(self, pcm: bytes) -> bool:
        np, kws = self._np, self._kws
        if self._stream is None:
            self._stream = kws.create_stream()
        stream = self._stream
        stream.accept_waveform(RATE, np.frombuffer(pcm, "<i2").astype(np.float32) / 32768)
        heard = False
        while kws.is_ready(stream):
            kws.decode_stream(stream)
            if kws.get_result(stream):
                heard = True
                kws.reset_stream(stream)
        return heard

    def reset(self) -> None:
        self._stream = None


def lower_priority() -> None:
    """Below the user's own programs. Not being able to is no reason to stop."""
    try:
        if sys.platform == "win32":
            import ctypes

            kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
            kernel32.GetCurrentProcess.restype = ctypes.c_void_p
            kernel32.SetPriorityClass.argtypes = [ctypes.c_void_p, ctypes.c_uint32]
            kernel32.SetPriorityClass(kernel32.GetCurrentProcess(), 0x4000)  # BELOW_NORMAL_PRIORITY_CLASS
        else:
            os.nice(10)
    except OSError:
        pass


def run() -> None:
    """The listening command: stdin to stdout until stdin closes."""
    if why := problem():
        raise WakeError(why)
    # The protocol keeps the real stdout to itself; anything a native library
    # prints there goes to stderr instead.
    out = os.fdopen(os.dup(1), "wb")
    os.dup2(2, 1)
    lower_priority()
    try:
        spotter = SherpaSpotter(model_dir())
    except Exception as exc:  # the native library raises whatever it likes
        reason = str(exc).strip().splitlines()
        raise WakeError(
            f"The wake phrase could not start ({reason[0].rstrip('.') if reason else type(exc).__name__}); "
            "run fallingfast wake --remove, then fallingfast wake --install."
        ) from exc

    def emit(line: str) -> None:
        out.write(line.encode() + b"\n")
        out.flush()

    listen(spotter, lambda: sys.stdin.buffer.read1(65536), emit)


# ---------------------------------------------------------------- the model


_folder: Path | None = None  # the tray app's, when it runs this file


def model_dir() -> Path:
    if _folder is not None:
        return _folder
    from .local_speech import models_root

    return models_root() / MODEL


def installed() -> bool:
    """Sizes only: the archive's hash was checked when the files were written."""
    folder = model_dir()
    return all((folder / n).is_file() and (folder / n).stat().st_size == size for n, size in FILES.items())


def runtime_available() -> bool:
    """Whether the `wake` extra is installed (as local_speech.runtime_available)."""
    try:
        return all(
            importlib.metadata.distribution(d).read_text("INSTALLER")
            for d in ("sherpa-onnx", "sherpa-onnx-core", "numpy")
        )
    except importlib.metadata.PackageNotFoundError:
        return False


def python_supported() -> bool:
    return sys.version_info[:2] >= (3, 12)


def problem() -> str | None:
    if not python_supported():
        return UNSUPPORTED
    if not runtime_available():
        return NO_RUNTIME
    if not installed():
        return NOT_INSTALLED
    return None


def install(progress: Callable[[float], None] = lambda _: None, *, http: httpx.Client | None = None) -> Path:
    """Download the archive, check it, keep the four files. A file appears
    under its name only after everything was checked."""
    folder = model_dir()
    if installed():
        return folder
    client = http or httpx.Client(follow_redirects=True, timeout=httpx.Timeout(30.0))
    try:
        folder.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(prefix="part-", dir=folder) as work:
            archive = Path(work) / "model.tar.bz2"
            _download(client, archive, progress)
            _extract(archive, Path(work))
            for name in FILES:
                (Path(work) / name).replace(folder / name)
    except httpx.HTTPError as exc:
        raise WakeError(f"Download failed ({type(exc).__name__}); check your connection and try again.") from exc
    except (tarfile.TarError, EOFError) as exc:
        raise WakeError("The downloaded archive cannot be read; try again.") from exc
    except OSError as exc:
        raise WakeError(f"Cannot save the wake phrase model: {exc.strerror or exc}") from exc
    finally:
        if http is None:
            client.close()
    return folder


def _download(client: httpx.Client, target: Path, progress: Callable[[float], None]) -> None:
    digest, got = hashlib.sha256(), 0
    with client.stream("GET", URL) as resp, target.open("wb") as f:
        resp.raise_for_status()
        for chunk in resp.iter_bytes(1 << 16):
            got += len(chunk)
            if got > ARCHIVE_BYTES:
                break
            f.write(chunk)
            digest.update(chunk)
            progress(got / ARCHIVE_BYTES)
    if got != ARCHIVE_BYTES or digest.hexdigest() != ARCHIVE_SHA256:
        raise WakeError("The downloaded file is not the expected one; try again.")


def _extract(archive: Path, work: Path) -> None:
    """Only the named files, written under our own names: no path from the
    archive is used."""
    wanted = {f"{MODEL}/{name}": name for name in FILES}
    found = set()
    with tarfile.open(archive, "r:bz2") as tar:
        for member in tar:
            path = PurePosixPath(member.name)
            if path.is_absolute() or ".." in path.parts or "\\" in member.name:
                raise WakeError("The downloaded archive holds an unsafe path, so nothing was installed.")
            name = wanted.get(member.name)
            if name is None:
                continue
            source = tar.extractfile(member) if member.isfile() else None
            if source is None or member.size != FILES[name]:
                raise WakeError(f"The downloaded archive has an unexpected {name}, so nothing was installed.")
            with source, (work / name).open("wb") as f:
                shutil.copyfileobj(source, f)
            found.add(name)
    if found != set(FILES):
        raise WakeError("The downloaded archive lacks a model file, so nothing was installed.")


def remove() -> None:
    folder = model_dir()
    try:
        shutil.rmtree(folder)
    except OSError as exc:
        if isinstance(exc, FileNotFoundError) and not folder.exists():
            return
        raise WakeError(f"Cannot remove the wake phrase model: {exc.strerror or exc}") from exc


def main(folder: str, *options: str) -> int:
    global _folder
    _folder = Path(folder)
    try:
        install() if options == ("--install",) else run()
    except WakeError as exc:
        print(exc, file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(*sys.argv[1:]))
