"""`fallingfast check`: what the tray's Settings shows as ready or missing."""

import asyncio
import json

import pytest

import fallingfast.browser.host as host
from fallingfast import cli, mcp, setup_check
from fallingfast.config import Config
from fallingfast.providers.base import Declined, ProviderError
from fallingfast.server import Hub

CFG = Config(provider="openrouter:any", decider="local")


def asked(*words, error=None, cfg=CFG):
    class Model:
        async def stream(self, messages, **kwargs):
            for word in words:
                yield word
            if error:
                raise error

    return asyncio.run(setup_check.model(cfg, lambda spec, cfg: Model()))


def failure(status):
    error = ProviderError("the vendor's own words, sk-fixture")
    error.status = status
    return error


@pytest.mark.parametrize("words, error", [
    (["ok"], None),
    ([], Declined("no")),
    ([], ProviderError("the model thought and wrote no text")),
])  # fmt: skip
def test_any_answer_means_the_model_is_there(words, error):
    found = asked(*words, error=error)
    assert found["ok"] and found["ms"] >= 0 and found["text"] == ""


@pytest.mark.parametrize("status, says", [
    (401, "key was refused"), (402, "no credit"), (404, "no model of that name"), (429, "over its limit"), (500, "(500)"),
])  # fmt: skip
def test_a_refusal_says_what_to_do_and_never_the_vendors_words(status, says):
    found = asked(error=failure(status))
    assert not found["ok"] and says in found["text"] and "sk-fixture" not in found["text"]


def test_no_answer_depends_on_where_the_model_is():
    assert "internet connection" in asked(error=OSError("refused"))["text"]
    assert "your computer" in asked(error=OSError("refused"), cfg=Config(provider="ollama:any"))["text"]


def test_a_model_that_hangs_is_given_up_on(monkeypatch):
    monkeypatch.setattr(setup_check, "MODEL_WAIT_S", 0.01)

    class Hangs:
        async def stream(self, messages, **kwargs):
            await asyncio.Event().wait()
            yield ""

    assert "did not answer" in asyncio.run(setup_check.model(CFG, lambda spec, cfg: Hangs()))["text"]


def test_the_first_brain_that_answers_says_how_many_browsers(monkeypatch):
    replies = {1: OSError(), 2: ValueError("unknown op"), 3: {}, 4: {"value": 2}, 5: {"value": 9}}

    class Bridge:
        def __init__(self, port):
            self.port = port

        async def ask(self, op):
            assert op == "browsers"
            reply = replies[self.port]
            if isinstance(reply, Exception):
                raise reply
            return reply

    monkeypatch.setattr(mcp, "Bridge", Bridge)
    monkeypatch.setattr(host, "ports", lambda: list(replies))
    assert asyncio.run(setup_check.browsers()) == 2
    assert asyncio.run(setup_check.browsers([1, 2, 3])) == -1


def test_the_brain_counts_its_browsers(monkeypatch):
    hub = Hub(Config(provider="fake:scripted", decider="local"))
    monkeypatch.setattr(hub, "helpers", lambda: ["one", "two"])
    assert asyncio.run(hub.route("browsers")) == {"value": 2}


def test_voice_says_what_is_missing(monkeypatch):
    assert setup_check.voice(Config(stt="off")) == {"ok": False, "text": "Off. Typing works."}
    monkeypatch.setattr(cli, "voice_check", lambda cfg: ("ready", None))
    assert setup_check.voice(Config(stt="whisper-local"))["ok"]
    monkeypatch.setattr(cli, "voice_check", lambda cfg: ("no", "do this"))
    assert "OpenAI key" in setup_check.voice(Config(stt="openai:any"))["text"]
    assert "on your computer" in setup_check.voice(Config(stt="whisper-local"))["text"]


def test_the_command_prints_one_object_and_asks_no_model_unless_told(monkeypatch, capsys):
    async def model(cfg):
        return {"ok": True, "ms": 5, "text": ""}

    async def browsers():
        return 1

    monkeypatch.setattr(setup_check, "model", model)
    monkeypatch.setattr(setup_check, "browsers", browsers)
    monkeypatch.setattr(setup_check, "voice", lambda cfg: {"ok": True, "text": ""})
    monkeypatch.setattr(cli, "_config_from_args", lambda args: CFG)
    assert cli.main(["check"]) == 0
    assert json.loads(capsys.readouterr().out)["model"] is None
    assert cli.main(["check", "--model"]) == 0
    assert json.loads(capsys.readouterr().out) == {
        "model": {"ok": True, "ms": 5, "text": ""}, "browser": 1, "voice": {"ok": True, "text": ""},
    }  # fmt: skip
