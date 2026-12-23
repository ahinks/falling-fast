"""Anthropic Messages API (streaming SSE) over httpx."""

from __future__ import annotations

import re
from typing import AsyncIterator, Sequence

from ._http import sse_json
from ..usage import cache_written_tokens, cached_tokens
from .base import Frame, Message, ProviderError, StreamTiming, ToolSpec, stream_status

API_VERSION = "2023-06-01"

# The planner writes a few command lines and waits on nothing else, so
# thinking only adds seconds and tokens, and `max_tokens` counts it. These
# models think unless told not to, and accept `disabled` at the default effort:
# https://platform.claude.com/docs/en/build-with-claude/thinking/reference/configuration
THINKING_CAN_BE_OFF = re.compile(r"claude-(haiku-5-5|sonnet-5|opus-5)(-\d{8})?")
# These always think and answer `disabled` with HTTP 400: the lowest effort,
# with room for the thinking on top of the turn's own max_tokens (billed only
# when used), like OpenRouter's mandatory reasoning.
ALWAYS_THINKS = re.compile(r"claude-(opus-5-[56]|sonnet-5-[56]|(fable|mythos)-5(-[12])?)(-\d{8})?")
THINKING_HEADROOM = 2048

# The rules prompt is the same on every turn and every task: read from the
# cache it costs a fraction of its price and starts sooner. A model whose
# minimum it does not reach ignores the mark and bills nothing for it.
CACHE_MARK = {"type": "ephemeral"}


def cached_text(text: str) -> list[dict]:
    """`text` as one content block, the end of the cached prefix."""
    return [{"type": "text", "text": text, "cache_control": dict(CACHE_MARK)}]


def build_payload(model: str, messages: list[Message], images: Sequence[Frame], max_tokens: int) -> dict:
    system = "\n\n".join(m.content for m in messages if m.role == "system")
    convo: list[dict] = []
    for m in messages:
        if m.role == "system":
            continue
        convo.append({"role": m.role, "content": [{"type": "text", "text": m.content}]})
    if images:
        if not convo or convo[-1]["role"] != "user":
            convo.append({"role": "user", "content": []})
        blocks = [
            {"type": "image", "source": {"type": "base64", "media_type": f.mime, "data": f.b64()}} for f in images
        ]
        # Images before the text of the last user turn, as Anthropic recommends.
        convo[-1]["content"] = blocks + convo[-1]["content"]
    payload = {"model": model, "max_tokens": max_tokens, "messages": convo, "stream": True}
    if system:
        payload["system"] = cached_text(system)
    if THINKING_CAN_BE_OFF.fullmatch(model):
        payload["thinking"] = {"type": "disabled"}
    elif ALWAYS_THINKS.fullmatch(model):
        payload["output_config"] = {"effort": "low"}
        payload["max_tokens"] = max_tokens + THINKING_HEADROOM
    return payload


class AnthropicProvider:
    supports_images = True
    supports_audio_in = False

    def __init__(self, model: str, api_key: str | None, base_url: str):
        self.model = model
        self.name = f"anthropic:{model}"
        self._key = api_key
        self.base_url = base_url
        self.timing = StreamTiming()

    async def stream(
        self,
        messages: list[Message],
        *,
        images: Sequence[Frame] = (),
        tools: Sequence[ToolSpec] = (),
        max_tokens: int = 800,
    ) -> AsyncIterator[str]:
        if not self._key:
            raise ProviderError("no Anthropic API key (set ANTHROPIC_API_KEY)")
        self.timing = StreamTiming()
        headers = {"x-api-key": self._key, "anthropic-version": API_VERSION, "content-type": "application/json"}
        payload = build_payload(self.model, messages, images, max_tokens)
        async for ev in sse_json(
            f"{self.base_url}/messages",
            headers=headers,
            payload=payload,
            timing=self.timing,
            base_url=self.base_url,
            model_spec=self.name,
        ):
            kind = ev.get("type")
            if kind == "content_block_delta":
                delta = ev.get("delta")
                if not isinstance(delta, dict):
                    raise ProviderError("Anthropic sent an invalid content block delta")
                if delta.get("type") != "text_delta":
                    continue
                text = delta.get("text")
                if not isinstance(text, str):
                    raise ProviderError("Anthropic sent an invalid content block delta")
                if text:
                    self.timing.mark_token()
                    yield text
            elif kind == "message_start":
                usage = ev.get("message", {}).get("usage", {})
                # Anthropic's input_tokens leaves out what was read from or written to
                # the cache: report the whole prompt, cache reads and writes as parts of it.
                parts = [
                    usage.get(k) for k in ("input_tokens", "cache_read_input_tokens", "cache_creation_input_tokens")
                ]
                counted = [v for v in parts if isinstance(v, int) and not isinstance(v, bool)]
                self.timing.input_tokens = sum(counted) if isinstance(parts[0], int) else None
                self.timing.cached_input_tokens = cached_tokens(usage)
                self.timing.cache_write_input_tokens = cache_written_tokens(usage)
            elif kind == "message_delta":
                self.timing.output_tokens = ev.get("usage", {}).get("output_tokens")
                self.timing.finish = (ev.get("delta") or {}).get("stop_reason") or self.timing.finish
                if self.timing.finish == "max_tokens":
                    self.timing.truncated = True
            elif kind == "error":
                err = ev.get("error") or {}
                raise ProviderError(f"Anthropic error: {err.get('type', 'unknown')}", status=stream_status(err))
            elif kind == "message_stop":
                self.timing.mark_done()
                return
        raise ProviderError("Anthropic stream ended before message_stop")


def create(model: str, config) -> AnthropicProvider:
    return AnthropicProvider(model, config.api_key("anthropic"), config.base_url("anthropic"))
