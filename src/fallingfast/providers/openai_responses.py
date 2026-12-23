"""Stream text commands from the OpenAI Responses SSE endpoint."""

import base64
import json
import os
from dataclasses import asdict

import httpx

from ..usage import cached_tokens
from . import _http
from ._http import _safe_error_text
from .base import Frame, Message, ProviderError, StreamTiming, no_text, parse_retry_after, stream_status

# Reasoning tokens count against max_output_tokens, and the current models
# reason unless told not to: without room for it a harder screen ends with no
# text at all. Unused room costs nothing.
REASONING_HEADROOM = 2048


def image_part(frame: Frame):
    data = base64.b64encode(frame.jpeg).decode("ascii")
    return {"type": "input_image", "image_url": "data:image/jpeg;base64," + data}


def inputs(messages, images):
    items = [{"role": m.role, "content": m.content} for m in messages]
    if images:
        if not items or items[-1]["role"] != "user":
            items.append({"role": "user", "content": ""})
        text = items[-1]["content"]
        parts = [{"type": "input_text", "text": text}] if text else []
        items[-1]["content"] = parts + [image_part(f) for f in images]
    return items


class OpenAIResponses:
    supports_images = True
    supports_audio_in = False

    def __init__(
        self, model="gpt-6-luna", *, api_key=None, base_url="https://api.openai.com/v1", reasoning_effort: str = ""
    ):
        self.model = model
        self.name = f"openai:{model}"
        self.api_key = api_key
        self.base_url = base_url.rstrip("/")
        self.reasoning_effort = reasoning_effort.strip()  # "": the model's own default

    async def stream(self, messages: list[Message], *, images=(), tools=(), max_tokens=800):
        self.timing = StreamTiming()
        body = {
            "model": self.model,
            "input": inputs(messages, images),
            "stream": True,
            "store": False,
            "max_output_tokens": max_tokens + REASONING_HEADROOM,
        }
        if self.reasoning_effort:
            body["reasoning"] = {"effort": self.reasoning_effort}
        if tools:
            body["tools"] = [{"type": "function", **asdict(t)} for t in tools]
        key = self.api_key or os.environ.get("OPENAI_API_KEY")
        if not key:
            raise ProviderError("no OpenAI API key (set OPENAI_API_KEY)")
        async with _http.client(self.base_url).stream(
            "POST",
            f"{self.base_url}/responses",
            headers={"Authorization": f"Bearer {key}"},
            json=body,
            timeout=60,
        ) as response:
            self.timing.mark_headers()
            host = httpx.URL(self.base_url).host
            if not response.is_success:
                # The body says why (invalid_api_key, model_not_found,
                # rate_limit_exceeded); keys are scrubbed from it.
                reason = _safe_error_text(await response.aread())
                raise ProviderError(
                    f"HTTP {response.status_code} from {host}" + (f": {reason}" if reason else ""),
                    status=response.status_code,
                    retry_after=parse_retry_after(response.headers.get("retry-after")),
                )
            saw_event = False
            async for line in response.aiter_lines():
                if not line.startswith("data:"):
                    continue
                data = line[5:].strip()
                if data == "[DONE]":
                    self.timing.mark_done()
                    return
                try:
                    event = json.loads(data)
                except json.JSONDecodeError:
                    raise ProviderError(f"{host} sent a reply that is not valid JSON") from None
                saw_event = True
                kind = event.get("type") if isinstance(event, dict) else None
                if kind == "response.output_text.delta":
                    self.timing.mark_token()
                    yield event["delta"]
                elif kind == "response.completed" or (_at_limit(event) and self.timing.first_token_at is not None):
                    self.timing.mark_done()
                    # Cut at the token limit: the finished lines ran, the brain drops the half one.
                    self.timing.truncated = kind == "response.incomplete"
                    usage = event["response"].get("usage") or {}
                    self.timing.input_tokens = usage.get("input_tokens")
                    self.timing.output_tokens = usage.get("output_tokens")
                    self.timing.cached_input_tokens = cached_tokens(usage)
                    return
                elif kind == "response.refusal.done":
                    raise no_text("refusal")
                elif kind == "response.incomplete" and (why := _incomplete(event)):
                    raise no_text(why)
                elif kind in ("error", "response.failed", "response.incomplete"):
                    raise ProviderError(
                        f"OpenAI Responses: {kind}" + _event_reason(event), status=stream_status(_event_error(event))
                    )
            if not saw_event:
                kind = response.headers.get("content-type", "").split(";")[0] or "no content type"
                raise ProviderError(f"{host} sent no stream events (reply type {kind})")
            raise ProviderError("Responses stream ended prematurely")


def _incomplete(event) -> str | None:
    """Why a reply ended early ("max_output_tokens", "content_filter")."""
    if not isinstance(event, dict) or event.get("type") != "response.incomplete":
        return None
    return ((event.get("response") or {}).get("incomplete_details") or {}).get("reason")


def _at_limit(event) -> bool:
    return _incomplete(event) == "max_output_tokens"


def _event_error(event: dict) -> dict | None:
    err = event.get("error")
    if not isinstance(err, dict):
        response = event.get("response")
        err = response.get("error") or response.get("incomplete_details") if isinstance(response, dict) else None
    return err if isinstance(err, dict) else None


def _event_reason(event: dict) -> str:
    """ ": <code>: <message>" of an error event, scrubbed, or ""."""
    err = _event_error(event)
    if err is None:
        return ""
    text = _safe_error_text(json.dumps({"error": err}).encode(), limit=200)
    return f": {text}" if text else ""


def create(model, config):
    return OpenAIResponses(
        model,
        api_key=config.api_key("openai"),
        base_url=config.base_url("openai") or "https://api.openai.com/v1",
        reasoning_effort=config.reasoning_effort,
    )
