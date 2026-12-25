"""OpenAI-compatible Chat Completions streaming: Ollama, LM Studio, vLLM, any
server that speaks /v1/chat/completions. OpenRouter subclasses this."""

from __future__ import annotations

import ipaddress
import re
from typing import AsyncIterator, Callable, Sequence
from urllib.parse import urlsplit

import httpx

from ..commands import model_space
from ..config import _is_loopback
from ..redact import redact_provider_text
from ._http import client, sse_json
from ..usage import cache_written_tokens, cached_tokens
from .base import Frame, Message, ProviderError, StreamTiming, ToolSpec, stream_status

OLLAMA_PORT = 11434
# Thinking off on Ollama. /v1/chat/completions reads `reasoning_effort`
# ("none" turns thinking off; GPT-OSS maps it to "low"); the native /api/chat
# reads `think`. Ollama ignores fields it does not know, so both are sent and
# whichever this Ollama version reads takes effect.
OLLAMA_THINK_OFF = {"reasoning_effort": "none", "think": False}

# Holding a reply to the command grammar (brain/grammar.py). llama.cpp's server
# takes `grammar`, vLLM `structured_outputs.grammar`; LM Studio and Ollama
# take only a JSON schema and get nothing. A model that thinks would be held to
# the commands while it thinks, so it is left alone whenever that may be so.
# llama.cpp can switch it off for one request (Qwen3.5 and others take
# `enable_thinking`), and shows that the reply then starts after an empty,
# closed thought: "llamacpp-quiet".
QUIET = {"chat_template_kwargs": {"enable_thinking": False}}
GRAMMAR_FIELDS = {
    "llamacpp": lambda g: {"grammar": g},
    "llamacpp-quiet": lambda g: {"grammar": g, **QUIET},
    "vllm": lambda g: {"structured_outputs": {"grammar": g}},
}
# A llama.cpp chat template with any of these can think.
_THINKS_TEMPLATE = re.compile(r"think|reason|<\|channel", re.I)
_CLOSED_THOUGHT = re.compile(r"<think>\s*</think>\s*\Z")
# vLLM does not show its template: only model families that do not think.
_PLAIN_MODEL = re.compile(
    r"llama-?[23]|qwen2|qwen3-vl|gemma-?[23](?!\d)|mistral|mixtral|ministral|pixtral|phi-?[34]|smol|internvl", re.I
)
_THINKS_MODEL = re.compile(r"think|reason|magistral|(?:^|-)r1(?!\d)", re.I)
# (base URL, model) -> the kind of server, or None for one that gets no grammar.
_grammar_kinds: dict[tuple[str, str], str | None] = {}


def _near(base_url: str) -> bool:
    """A server on this computer or its network."""
    try:
        host = urlsplit(base_url).hostname
        return _is_loopback(host) or ipaddress.ip_address(host or "").is_private
    except ValueError:
        return False


async def grammar_kind(vendor: str, base_url: str, model: str, headers: dict[str, str]) -> str | None:
    """ "llamacpp", "llamacpp-quiet", "vllm" or None, asked of the server once (`owned_by` in its
    model list). No grammar is sent to a server that does not say which it is."""
    key = (base_url, model)
    if key in _grammar_kinds:
        return _grammar_kinds[key]
    if vendor not in ("openai-compatible", "vllm") or is_ollama(vendor, base_url):
        return None
    if vendor != "vllm" and not _near(base_url):
        return None
    kind = None
    try:
        http = client(base_url)
        listed = await http.get(f"{base_url}/models", headers=headers, timeout=2.0)
        owner = next((m.get("owned_by") for m in listed.json()["data"]), None) if listed.status_code == 200 else None
        if owner == "vllm" and _PLAIN_MODEL.search(model) and not _THINKS_MODEL.search(model):
            kind = "vllm"
        elif owner == "llamacpp":
            root = base_url.rstrip("/").removesuffix("/v1")
            props = await http.get(f"{root}/props", params={"model": model}, headers=headers, timeout=2.0)
            template = props.json().get("chat_template") if props.status_code == 200 else None
            if template and not _THINKS_TEMPLATE.search(template):
                kind = "llamacpp"
            elif template:
                body = {"model": model, "messages": [{"role": "user", "content": "hi"}], **QUIET}
                shown = await http.post(f"{root}/apply-template", json=body, headers=headers, timeout=2.0)
                if shown.status_code == 200 and _CLOSED_THOUGHT.search(shown.json()["prompt"]):
                    kind = "llamacpp-quiet"
    except (httpx.TransportError, httpx.InvalidURL):
        return None  # not reachable now: ask again next time
    except (ValueError, KeyError, TypeError, AttributeError):
        pass  # not a model list we know
    _grammar_kinds[key] = kind
    return kind


def build_payload(model: str, messages: list[Message], images: Sequence[Frame], max_tokens: int) -> dict:
    out: list[dict] = [{"role": m.role, "content": m.content} for m in messages]
    if images:
        if not out or out[-1]["role"] != "user":
            out.append({"role": "user", "content": ""})
        text = out[-1]["content"]
        parts: list[dict] = [{"type": "image_url", "image_url": {"url": f.data_url()}} for f in images]
        if text:
            parts.append({"type": "text", "text": text})
        out[-1]["content"] = parts
    return {
        "model": model,
        "messages": out,
        "stream": True,
        "max_tokens": max_tokens,
        "temperature": 0.2,
        "stream_options": {"include_usage": True},
    }


class OpenAICompatibleProvider:
    supports_images = True
    supports_audio_in = False
    vendor = "openai-compatible"

    def __init__(
        self,
        model: str,
        api_key: str | None,
        base_url: str,
        vendor: str | None = None,
        think_off: bool = False,
        reasoning_effort: str = "",
    ):
        if vendor:
            self.vendor = vendor
        # Ollama thinking models spend seconds thinking before the first
        # command line; off unless config keeps it on (is_ollama, create).
        self.think_off = think_off
        # Config reasoning_effort, only from create() below: the OpenRouter,
        # DeepSeek and Vercel subclasses build their own and never send it.
        self.reasoning_effort = reasoning_effort.strip()
        self.model = model
        self.name = f"{self.vendor}:{model}"
        self._key = api_key
        self.base_url = base_url
        self.timing = StreamTiming()
        self.coordinate_space = model_space(model)

    @property
    def takes_grammar(self) -> bool:
        """stream(grammar=...). Not the hosted subclasses, which stream their own way."""
        return type(self) is OpenAICompatibleProvider

    def headers(self) -> dict[str, str]:
        h = {"content-type": "application/json"}
        if self._key:
            h["authorization"] = f"Bearer {self._key}"
        return h

    def payload(self, messages: list[Message], images: Sequence[Frame], max_tokens: int) -> dict:
        p = build_payload(self.model, messages, images, max_tokens)
        if self.think_off:
            p.update(OLLAMA_THINK_OFF)
        elif self.reasoning_effort:
            p["reasoning_effort"] = self.reasoning_effort
        return p

    async def stream(
        self,
        messages: list[Message],
        *,
        images: Sequence[Frame] = (),
        tools: Sequence[ToolSpec] = (),
        max_tokens: int = 800,
        grammar: Callable[[], str] | None = None,
    ) -> AsyncIterator[str]:
        if not self.base_url:
            raise ProviderError(f"no base URL for {self.vendor}")
        payload = self.payload(messages, images, max_tokens)
        kind = None
        # Asking for thinking (reasoning_effort) leaves the reply free.
        if grammar is not None and self.reasoning_effort in ("", "none"):
            kind = await grammar_kind(self.vendor, self.base_url, self.model, self.headers())
        self.timing = StreamTiming()
        if kind:
            held = {**payload, **GRAMMAR_FIELDS[kind](grammar())}
            started = False
            try:
                async for text in self._reply(held):
                    started = True
                    yield text
                return
            except ProviderError as exc:
                if started or not (exc.status in (400, 422) or "grammar" in str(exc).lower()):
                    raise
            async for text in self._reply(payload):
                _grammar_kinds[self.base_url, self.model] = None  # it was the grammar: not again
                yield text
            return
        async for text in self._reply(payload):
            yield text

    async def _reply(self, payload: dict) -> AsyncIterator[str]:
        async for ev in sse_json(
            f"{self.base_url}/chat/completions",
            headers=self.headers(),
            payload=payload,
            timing=self.timing,
            base_url=self.base_url,
            model_spec=self.name,
        ):
            if "error" in ev:
                err = ev["error"]
                msg = err.get("message", "") if isinstance(err, dict) else str(err)
                raise ProviderError(
                    f"{self.vendor} error: {redact_provider_text(msg)[:200]}", status=stream_status(err)
                )
            for choice in ev.get("choices") or []:
                text = (choice.get("delta") or {}).get("content")
                if text:
                    self.timing.mark_token()
                    yield text
                self.timing.finish = choice.get("finish_reason") or self.timing.finish
                if self.timing.finish == "length":
                    self.timing.truncated = True
            usage = ev.get("usage")
            if usage:
                self.read_usage(usage)
        self.timing.mark_done()

    def read_usage(self, usage: dict) -> None:
        """Copy the stream's `usage` object into `self.timing`."""
        self.timing.input_tokens = usage.get("prompt_tokens")
        self.timing.output_tokens = usage.get("completion_tokens")
        self.timing.cached_input_tokens = cached_tokens(usage)
        self.timing.cache_write_input_tokens = cache_written_tokens(usage)


def is_ollama(vendor: str, base_url: str) -> bool:
    """The `ollama:` spec, or any compatible spec at Ollama's port on this Mac."""
    if vendor == "ollama":
        return True
    try:
        parts = urlsplit(base_url)
        return parts.port == OLLAMA_PORT and _is_loopback(parts.hostname)
    except ValueError:
        return False


def create(model: str, config, vendor: str = "openai-compatible") -> OpenAICompatibleProvider:
    key_vendor = vendor if vendor in config.key_envs else "openai-compatible"
    base_url = config.base_url(vendor)
    think_off = is_ollama(vendor, base_url) and not config.ollama_think(model)
    return OpenAICompatibleProvider(
        model,
        config.api_key(key_vendor),
        base_url,
        vendor=vendor,
        think_off=think_off,
        reasoning_effort=config.reasoning_effort,
    )
