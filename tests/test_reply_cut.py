"""A reply cut at the output token limit never runs its half-written last
line (public #1483): `click 640 300` cut to `click 640 3` is a valid command
the model never meant. The finished lines before the cut still run."""

import asyncio
import json

import httpx
import pytest

from fallingfast.providers import get_provider
from fallingfast.providers.base import ProviderError
from fallingfast.providers.fake import FakeProvider
from test_brain import _clicks, _live
import test_providers
from test_providers import cfg_with, collect, sse

mock = test_providers.mock  # the fixture that answers HTTP requests in memory


class CutProvider(FakeProvider):
    """Streams the first script and reports, like a real adapter, that the
    reply stopped at the token limit."""

    async def stream(self, messages, **kw):
        async for piece in super().stream(messages, **kw):
            yield piece
        if len(self.calls) == 1:
            self.timing.truncated = True


def _run(script, *, cut=True):
    brain, _, backend, _ = _live(script, max_turns=2)
    brain.provider = (CutProvider if cut else FakeProvider)(script=[script, 'done "ok"\n'])
    logged = []
    log = brain._log
    brain._log = lambda kind, **kw: (logged.append((kind, kw)), log(kind, **kw))
    asyncio.run(brain.run("click the button"))
    return brain, backend, logged


def test_the_finished_line_runs_and_the_cut_line_does_not():
    brain, backend, logged = _run("click 640 300\nclick 640 3")
    assert _clicks(backend) == 1
    assert ("reply_cut", {"turn": 1, "raw": "click 640 3"}) in logged
    told = brain.provider.calls[1]["messages"][1].content
    assert "cut off at the token limit" in told and "'click 640 3' did not run" in told
    assert "no valid command lines" not in told


def test_a_reply_cut_before_any_newline_runs_nothing():
    brain, backend, _ = _run("click 640 3")
    assert _clicks(backend) == 0
    told = brain.provider.calls[1]["messages"][1].content
    assert "cut off at the token limit" in told and "no valid command lines" not in told


def test_a_finished_reply_still_runs_its_unterminated_last_line():
    _, backend, logged = _run("click 640 300\nclick 640 3", cut=False)
    assert _clicks(backend) == 2
    assert not any(kind == "reply_cut" for kind, _ in logged)


# ------------------------------------------------- each adapter reports the cut


@pytest.mark.parametrize(
    "spec, env, events",
    [
        (
            "anthropic:claude-haiku-5-5",
            {"ANTHROPIC_API_KEY": "k"},
            [
                {"type": "content_block_delta", "delta": {"type": "text_delta", "text": "click 1 2\nclick 6"}},
                {"type": "message_delta", "delta": {"stop_reason": "{stop}"}, "usage": {"output_tokens": 9}},
                {"type": "message_stop"},
            ],
        ),
        (
            "openrouter:some/model",
            {"OPENROUTER_API_KEY": "k"},
            [
                {"choices": [{"delta": {"content": "click 1 2\nclick 6"}}]},
                {"choices": [{"delta": {}, "finish_reason": "{stop}"}]},
            ],
        ),
        (
            "gemini:gemini-3.1-flash-lite",
            {"GEMINI_API_KEY": "g"},
            [
                {"candidates": [{"content": {"parts": [{"text": "click 1 2\nclick 6"}]}}]},
                {"candidates": [{"content": {"parts": []}, "finishReason": "{stop}"}]},
            ],
        ),
    ],
)
@pytest.mark.parametrize("at_limit", [True, False])
def test_adapters_say_when_the_reply_stopped_at_the_limit(mock, monkeypatch, spec, env, events, at_limit):
    limit = {"anthropic": "max_tokens", "openrouter": "length", "gemini": "MAX_TOKENS"}[spec.split(":")[0]]
    normal = {"anthropic": "end_turn", "openrouter": "stop", "gemini": "STOP"}[spec.split(":")[0]]
    stop = limit if at_limit else normal
    filled = [_fill(e, stop) for e in events]
    mock(lambda r: sse(filled))
    p = get_provider(spec, cfg_with(monkeypatch, **env))
    assert "".join(collect(p)) == "click 1 2\nclick 6"
    assert p.timing.truncated is at_limit


def _fill(value, stop):
    if isinstance(value, dict):
        return {k: _fill(v, stop) for k, v in value.items()}
    if isinstance(value, list):
        return [_fill(v, stop) for v in value]
    return stop if value == "{stop}" else value


def openai_events(end, text="click 1 2\nclick 6", **response):
    delta = [{"type": "response.output_text.delta", "delta": text}] if text else []
    return [*delta, {"type": end, "response": {"usage": {"input_tokens": 7, "output_tokens": 9}, **response}}]


@pytest.mark.parametrize("at_limit", [True, False])
def test_openai_keeps_the_lines_before_the_cut(mock, monkeypatch, at_limit):
    """A cut reply used to end the whole task, after its first lines had run."""
    end = ("response.incomplete", {"reason": "max_output_tokens"}) if at_limit else ("response.completed", None)
    mock(lambda r: sse(openai_events(end[0], incomplete_details=end[1])))
    p = get_provider("openai:x", cfg_with(monkeypatch, OPENAI_API_KEY="k"))
    assert "".join(collect(p)) == "click 1 2\nclick 6"
    assert p.timing.truncated is at_limit and p.timing.output_tokens == 9


@pytest.mark.parametrize(
    ("reason", "text", "why"),
    [("content_filter", "click 1 2\n", "declined"), ("max_output_tokens", "", "thinking")],
)
def test_openai_still_reports_a_filtered_or_empty_reply(mock, monkeypatch, reason, text, why):
    mock(lambda r: sse(openai_events("response.incomplete", text, incomplete_details={"reason": reason})))
    p = get_provider("openai:x", cfg_with(monkeypatch, OPENAI_API_KEY="k"))
    with pytest.raises(ProviderError, match=why):
        collect(p)


def test_openai_leaves_room_for_reasoning_beside_the_reply(mock, monkeypatch):
    """Its reasoning counts against the cap, and a screen could use all of it."""
    sent = []
    mock(lambda r: sent.append(json.loads(r.content)) or sse(openai_events("response.completed")))
    collect(get_provider("openai:x", cfg_with(monkeypatch, OPENAI_API_KEY="k")))
    assert sent[0]["max_output_tokens"] > 2048 and "reasoning" not in sent[0]


def test_openai_reuses_one_connection_for_every_turn(monkeypatch):
    """A new connection per model call costs a TLS handshake each turn."""
    made = []

    class Client(httpx.AsyncClient):
        def __init__(self, **kw):
            made.append(1)
            super().__init__(
                **{**kw, "transport": httpx.MockTransport(lambda r: sse(openai_events("response.completed")))}
            )

    monkeypatch.setattr(httpx, "AsyncClient", Client)
    p = get_provider("openai:x", cfg_with(monkeypatch, OPENAI_API_KEY="k"))

    async def go():
        for _ in range(3):
            assert [c async for c in p.stream([])] == ["click 1 2\nclick 6"]

    asyncio.run(go())
    assert len(made) == 1
