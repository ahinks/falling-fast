"""The wake phrase with a fake spotter: no download, no network, no sherpa."""

import array
import hashlib
import io
import math
import sys
import tarfile
import tomllib
from pathlib import Path

import httpx
import pytest

from fallingfast.audio import wake
from fallingfast.cli import main

CHUNK = 640  # 20 ms, as a microphone delivers it


def quiet(seconds, level=30):
    n = int(seconds * wake.RATE)
    return array.array("h", [level, -level] * (n // 2)).tobytes()


def tone(seconds, level=8000):
    n = int(seconds * wake.RATE)
    return array.array("h", [int(level * math.sin(i * 0.3)) for i in range(n)]).tobytes()


class Fake:
    def __init__(self, hears=False):
        self.hears, self.got, self.resets = hears, bytearray(), 0

    def accept(self, pcm):
        self.got += pcm
        return self.hears

    def reset(self):
        self.resets += 1


def run(spotter, pcm, size=CHUNK):
    pieces = iter([pcm[i : i + size] for i in range(0, len(pcm), size)])
    lines = []
    wake.listen(spotter, lambda: next(pieces, b""), lines.append)
    return lines


def test_ready_then_wake_and_end_of_input_ends_it():
    assert run(Fake(), b"") == ["ready"]
    assert run(Fake(hears=True), quiet(1) + tone(0.5)) == ["ready", "wake"]


@pytest.mark.parametrize("pcm", [bytes(20 * 32000), quiet(20), quiet(20, 300)])
def test_silence_never_reaches_the_spotter(pcm):
    spotter = Fake(hears=True)
    assert run(spotter, pcm) == ["ready"] and not spotter.got


def test_a_click_does_not_open_the_gate():
    spotter = Fake()
    run(spotter, quiet(1) + tone(0.04) + quiet(1))
    assert not spotter.got


def test_half_a_second_before_the_sound_and_a_second_after_reach_the_spotter():
    before, sound, after = quiet(2), tone(0.6), quiet(5)
    spotter = Fake()
    run(spotter, before + sound + after, size=333)  # pieces that cut samples in two
    start = (before + sound + after).find(bytes(spotter.got))
    end = start + len(spotter.got)
    second = wake.RATE * 2
    assert len(before) - second // 2 <= start <= len(before) - second * 4 // 10
    assert end == len(before) + len(sound) + second
    assert spotter.resets == 1


def test_steady_noise_closes_the_gate_again():
    spotter = Fake()
    run(spotter, quiet(1) + tone(60, 2000))
    assert len(spotter.got) < 8 * wake.RATE * 2


def test_the_phrase_is_ignored_for_two_seconds_after_a_wake():
    assert run(Fake(hears=True), quiet(1) + tone(0.5) + quiet(3)) == ["ready", "wake"]
    again = quiet(1) + (tone(0.3) + quiet(2)) * 2
    assert run(Fake(hears=True), again) == ["ready", "wake", "wake"]


# ---------------------------------------------------------------- the model


@pytest.fixture
def models(monkeypatch, tmp_path):
    monkeypatch.setenv("FALLINGFAST_MODELS_DIR", str(tmp_path / "models"))
    monkeypatch.setattr(wake, "python_supported", lambda: True)
    monkeypatch.setattr(wake, "runtime_available", lambda: True)
    data = {name: name.encode() * 3 for name in wake.FILES}
    monkeypatch.setattr(wake, "FILES", {name: len(d) for name, d in data.items()})
    return data


def archive(monkeypatch, data, extra=(), pin=True):
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode="w:bz2") as tar:
        for name, content in [(f"{wake.MODEL}/{n}", d) for n, d in data.items()] + list(extra):
            info = tarfile.TarInfo(name)
            info.size = len(content)
            tar.addfile(info, io.BytesIO(content))
    body = buffer.getvalue()
    monkeypatch.setattr(wake, "ARCHIVE_BYTES", len(body))
    monkeypatch.setattr(wake, "ARCHIVE_SHA256", hashlib.sha256(body).hexdigest() if pin else "0" * 64)
    return httpx.Client(transport=httpx.MockTransport(lambda request: httpx.Response(200, content=body)))


def test_install_keeps_only_the_four_files(models, monkeypatch):
    steps = []
    http = archive(monkeypatch, models, extra=[(f"{wake.MODEL}/bpe.model", b"x")])
    folder = wake.install(steps.append, http=http)
    assert sorted(p.name for p in folder.iterdir()) == sorted(models)
    assert wake.installed() and steps[-1] == 1.0
    wake.remove()
    wake.remove()
    assert not wake.installed()


def test_install_refuses_a_wrong_checksum(models, monkeypatch):
    with pytest.raises(wake.WakeError, match="not the expected"):
        wake.install(http=archive(monkeypatch, models, pin=False))
    assert not wake.installed() and not list(wake.model_dir().iterdir())


@pytest.mark.parametrize("bad", ["../escape", "/etc/escape", f"{wake.MODEL}/../../escape"])
def test_install_refuses_an_archive_with_a_bad_path(models, monkeypatch, tmp_path, bad):
    with pytest.raises(wake.WakeError, match="unsafe path"):
        wake.install(http=archive(monkeypatch, models, extra=[(bad, b"x")]))
    assert not wake.installed() and not list(wake.model_dir().iterdir())
    assert not list(tmp_path.rglob("escape"))


def test_install_refuses_an_archive_without_a_model_file(models, monkeypatch):
    some = dict(list(models.items())[1:])
    with pytest.raises(wake.WakeError, match="lacks a model file"):
        wake.install(http=archive(monkeypatch, some))
    assert not wake.installed()


# ---------------------------------------------------------------- the command


def test_install_check_and_remove_commands(models, monkeypatch, capsys):
    assert main(["wake", "--check"]) == 1 and capsys.readouterr().out == "missing\n"
    http = archive(monkeypatch, models)
    install = wake.install
    monkeypatch.setattr(wake, "install", lambda progress: install(progress, http=http))
    assert main(["wake", "--install"]) == 0
    lines = capsys.readouterr().out.splitlines()
    assert lines[-2:] == ["progress 1.00", "ready"]
    assert main(["wake", "--check"]) == 0 and capsys.readouterr().out == "ready\n"
    assert main(["wake", "--remove"]) == 0 and capsys.readouterr().out == "missing\n"


def test_a_missing_extra_gives_a_plain_sentence(models, monkeypatch, capsys):
    monkeypatch.setattr(wake, "runtime_available", lambda: False)
    assert main(["wake"]) == 1
    out, err = capsys.readouterr()
    assert not out and err == wake.NO_RUNTIME + "\n" and "wake extra" in err
    assert main(["wake", "--install"]) == 1
    assert capsys.readouterr().out == f"error {wake.NO_RUNTIME}\n"
    assert main(["wake", "--check"]) == 1 and capsys.readouterr().out == "needs-runtime\n"


def test_the_extra_stays_out_of_the_default_install():
    project = tomllib.loads((Path(__file__).parents[1] / "pyproject.toml").read_text(encoding="utf-8"))["project"]
    extra = {p.split("==")[0] for p in project["optional-dependencies"]["wake"]}
    assert extra == {"sherpa-onnx", "sherpa-onnx-core", "numpy"}
    assert not extra & {p.split("==")[0] for p in project["dependencies"]}


@pytest.mark.skipif(sys.platform == "win32", reason="os.nice")
def test_priority_is_lowered(monkeypatch):
    seen = []
    monkeypatch.setattr(wake.os, "nice", seen.append)
    wake.lower_priority()
    assert seen == [10]
