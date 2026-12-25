"""`fallingfast check --json`: is Falling Fast ready? For the tray's Settings.

Three things only a try can tell: does the model answer, is a browser
connected, can it hear speech. One JSON object on stdout:

    {"model":   {"ok": true, "ms": 840, "text": ""} or null (not asked for),
     "browser": 1 (0: none is connected, -1: the brain did not say),
     "voice":   {"ok": true, "text": ""}}

`text` is for the user and never holds a key. The model is asked for one word,
and only with --model: that call is billed like any other.
"""

from __future__ import annotations

import asyncio
import json
import time

from .config import Config, split_spec
from .providers.base import Declined, Message, ProviderError

MODEL_WAIT_S = 45  # a local model may have to load first
LOCAL = ("ollama", "lmstudio", "vllm", "openai-compatible")


async def model(cfg: Config, make=None) -> dict:
    """One word from the model that plans."""
    from .providers import get_provider

    begun = time.perf_counter()

    def no(text: str) -> dict:
        return {"ok": False, "ms": 0, "text": text}

    try:
        provider = (make or get_provider)(cfg.provider, cfg)
        async with asyncio.timeout(MODEL_WAIT_S):
            # Any piece of an answer will do: a model that thinks first may use
            # the few tokens up before it writes a word.
            async for _ in provider.stream([Message("user", "Reply with the single word: ok")], max_tokens=20):
                break
    except TimeoutError:
        return no(f"It did not answer within {MODEL_WAIT_S} seconds.")
    except Declined:
        pass  # it answered
    except Exception as exc:
        if not (isinstance(exc, ProviderError) and "wrote no text" in str(exc)):  # it thought: it is there
            return no(why(exc, split_spec(cfg.provider)[0]))
    return {"ok": True, "ms": round((time.perf_counter() - begun) * 1000), "text": ""}


def why(exc: Exception, vendor: str) -> str:
    """What to do about it, for the user. A library's own words are not shown."""
    status = getattr(exc, "status", None) or getattr(exc, "status_code", None)
    if status in (401, 403):
        return "The key was refused. Paste it again."
    if status == 402:
        return "The account has no credit left."
    if status == 404:
        return "There is no model of that name. Check the name under Models."
    if status == 429:
        return "It is over its limit right now. Try again later."
    if isinstance(status, int):
        return f"The service answered with an error ({status})."
    if vendor in LOCAL:
        return "The server on your computer did not answer. Start it, and load the model."
    if vendor in ("chatgpt", "codex") and isinstance(exc, ProviderError):
        return str(exc)[:200]  # says how to install Codex or sign in
    return "It could not be reached. Check the key and the internet connection."


async def browsers(places: list[int] | None = None) -> int:
    """How many browsers are connected to the brain that a browser finds first."""
    from .browser.host import ports
    from .mcp import Bridge

    for port in places or ports():
        try:
            async with asyncio.timeout(5):
                reply = await Bridge(port).ask("browsers")
        except (OSError, ValueError, TimeoutError):
            continue  # an older brain, or something else on that port
        if isinstance(reply.get("value"), int):
            return reply["value"]
    return -1


def voice(cfg: Config) -> dict:
    from .cli import _key_vendor, voice_check

    if split_spec(cfg.stt)[0] == "off":
        return {"ok": False, "text": "Off. Typing works."}
    _, fix = voice_check(cfg)
    if fix is None:
        return {"ok": True, "text": ""}
    if _key_vendor(cfg.stt):
        return {"ok": False, "text": "Speaking needs an OpenAI key. Typing works."}
    return {"ok": False, "text": "The speech model on your computer is not ready. Typing works."}


async def check(cfg: Config, ask_model: bool) -> dict:
    asked = model(cfg) if ask_model else asyncio.sleep(0, None)
    answer, connected = await asyncio.gather(asked, browsers())
    return {"model": answer, "browser": connected}


def main(cfg: Config, ask_model: bool) -> int:
    found = asyncio.run(check(cfg, ask_model))
    print(json.dumps({**found, "voice": voice(cfg)}))  # voice_check has a loop of its own
    return 0
