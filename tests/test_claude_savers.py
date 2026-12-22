"""Claude requests: the rules prompt is marked for the prompt cache, and
thinking is off (or as low as the model allows). No network."""

import pytest

from fallingfast.brain.prompt import system_prompt
from fallingfast.providers.anthropic import THINKING_HEADROOM, build_payload
from fallingfast.providers.base import Message
from fallingfast.providers.openrouter import OpenRouterProvider

MARK = {"type": "ephemeral"}


def messages(task):
    return [
        Message("system", system_prompt("pixels", platform="linux", app_client=True, elements=True)),
        Message("user", task),
    ]


def openrouter(model):
    return OpenRouterProvider(model, "k", "https://openrouter.ai/api/v1")


def test_cache_markers_keep_the_prefix_stable():
    a = build_payload("claude-haiku-5-5", messages("open the mail"), (), 600)
    b = build_payload("claude-haiku-5-5", messages("zoom in"), (), 600)
    assert a["system"] == b["system"] and a["messages"] != b["messages"]
    assert [p["cache_control"] for p in a["system"]] == [MARK]
    a = openrouter("anthropic/claude-haiku-5.5").payload(messages("open the mail"), (), 600)
    b = openrouter("anthropic/claude-haiku-5.5").payload(messages("zoom in"), (), 600)
    assert a["messages"][0] == b["messages"][0]
    (part,) = a["messages"][0]["content"]
    assert part["type"] == "text" and part["cache_control"] == MARK
    assert "cache_control" not in str(a["messages"][1:])


def test_openrouter_marks_only_claude_models():
    for model in ("google/gemini-3.1-flash-lite", "openai/gpt-6-luna"):
        p = openrouter(model).payload(messages("x"), (), 600)
        assert isinstance(p["messages"][0]["content"], str) and "cache_control" not in str(p)


def test_no_system_message_means_no_marker():
    p = build_payload("claude-haiku-5-5", [Message("user", "hi")], (), 600)
    assert "system" not in p and "cache_control" not in str(p)


@pytest.mark.parametrize("model", ["claude-haiku-5-5", "claude-haiku-5-5-20261001", "claude-sonnet-5", "claude-opus-5"])
def test_thinking_is_off_where_the_model_can_turn_it_off(model):
    p = build_payload(model, messages("x"), (), 600)
    assert p["thinking"] == {"type": "disabled"} and p["max_tokens"] == 600 and "output_config" not in p


@pytest.mark.parametrize("model", ["claude-opus-5-6", "claude-sonnet-5-6", "claude-sonnet-5-5", "claude-fable-5-2"])
def test_models_that_always_think_get_low_effort_and_room_for_it(model):
    p = build_payload(model, messages("x"), (), 600)
    assert "thinking" not in p and p["output_config"] == {"effort": "low"}
    assert p["max_tokens"] == 600 + THINKING_HEADROOM


@pytest.mark.parametrize("model", ["claude-haiku-4-5", "claude-sonnet-4-6", "claude-opus-4-8", "some-new-model"])
def test_other_models_are_sent_as_before(model):
    p = build_payload(model, messages("x"), (), 600)
    assert "thinking" not in p and "output_config" not in p and p["max_tokens"] == 600


def test_openrouter_cache_writes_are_counted():
    provider = openrouter("anthropic/claude-haiku-5.5")
    details = {"cached_tokens": 0, "cache_write_tokens": 1300}
    provider.read_usage({"prompt_tokens": 2500, "completion_tokens": 9, "prompt_tokens_details": details})
    assert provider.timing.cache_write_input_tokens == 1300 and provider.timing.cached_input_tokens == 0
