"""`fallingfast browser-host`: the bridge a browser starts for the extension.

Chrome, Edge and Firefox talk to it over stdin and stdout (native messaging:
4 bytes of length in the machine's byte order, then JSON). It holds no keys
and decides nothing: `{"t": text}` and `{"b": base64}` from the extension go
to the brain as text and binary frames, and the other way round. A text too
long for one message to the browser goes as {"part": ...} pieces first. When no brain
runs it tells the extension `{"state": "offline"}` and waits for one, which costs
less than starting this program again and again. It ends when either side does. Only our
own extension ids are let in (install.origins): the browser checks that too,
this is the second lock.
"""

from __future__ import annotations

import asyncio
import base64
import binascii
import json
import os
import struct
import sys
import threading

from ..mcp import Bridge
from ..server import socket_path
from .channel import BROWSER_OP, MAX_FRAME, pack, read
from .install import FIREFOX_ID, origins

LENGTH = struct.Struct("@I")
# A browser takes at most 1 MB from a bridge in one message, and drops it past that.
TO_BROWSER = 1_000_000
PIECE = 160_000  # characters: six bytes each at worst, so one piece always fits
LOOK_S = 1.0  # between two looks for a brain that is not running
MAX_MESSAGE = MAX_FRAME * 4 // 3 + 1024  # one binary frame as base64


def allowed(args: list[str]) -> bool:
    """Chrome and Edge name the caller's origin, Firefox its extension id."""
    ours = (*origins(), FIREFOX_ID)
    return any(a in ours for a in args)


def read_message(stream) -> dict | None:
    head = stream.read(LENGTH.size)
    if len(head) < LENGTH.size:
        return None
    (size,) = LENGTH.unpack(head)
    if size > MAX_MESSAGE:
        raise ValueError("message too long")
    body = stream.read(size)
    if len(body) < size:
        return None
    msg = json.loads(body)
    if not isinstance(msg, dict):
        raise ValueError("invalid message")
    return msg


def write_message(stream, msg: dict) -> None:
    body = json.dumps(msg).encode()
    if len(body) > TO_BROWSER and "t" in msg:  # in pieces: {"part"}..., then the last as {"t"}
        text = msg["t"]
        last = (len(text) - 1) // PIECE * PIECE
        for i in range(0, last, PIECE):
            write_message(stream, {"part": text[i : i + PIECE]})
        return write_message(stream, {"t": text[last:]})
    stream.write(LENGTH.pack(len(body)) + body)
    stream.flush()


async def attach(port: int):
    """(reader, writer) of a new browser session on the running brain, or None."""
    try:
        path = socket_path(port)
        if sys.platform == "win32":
            conn = await Bridge._open_windows(path)
            if conn is None:
                return None
            reader, writer, token = conn
        else:
            reader, writer = await asyncio.open_unix_connection(path)
            token = None
    except OSError:
        return None
    request = {"op": BROWSER_OP, **({"token": token} if token else {})}
    try:
        writer.write(json.dumps(request).encode() + b"\n")
        await writer.drain()
        async with asyncio.timeout(5):
            answer = json.loads(await reader.readline())
    except (OSError, ValueError, TimeoutError):
        answer = None
    if not isinstance(answer, dict) or answer.get("value") != "attached":
        writer.close()  # an older brain, or a stale endpoint file
        return None
    return reader, writer


def ports() -> list[int]:
    """Where a brain may be: the usual port, or one of the next ten when
    another program holds that (clients/core/src/owner.rs, MORE_PORTS)."""
    if named := os.getenv("FALLINGFAST_PORT"):
        return [int(named)]
    return list(range(8765, 8776))


async def find(places: list[int]):
    for port in places:
        if conn := await attach(port):
            return conn
    return None


async def bridge(stdin, stdout, places: list[int]) -> int:
    loop, inbox = asyncio.get_running_loop(), asyncio.Queue(maxsize=8)

    def pump() -> None:
        # A thread: Windows cannot wait on a console-less stdin with asyncio.
        msg = None
        while True:
            try:
                msg = read_message(stdin)
            except (OSError, ValueError):
                msg = None
            try:
                asyncio.run_coroutine_threadsafe(inbox.put(msg), loop).result()
            except (RuntimeError, asyncio.CancelledError):
                return  # the brain went first
            if msg is None:
                return

    threading.Thread(target=pump, daemon=True).start()

    async def closed(seconds: float) -> bool:
        """Did the browser go within that time? What it says meanwhile is for nobody."""
        try:
            async with asyncio.timeout(seconds):
                while await inbox.get() is not None:
                    pass
            return True
        except TimeoutError:
            return False

    told = False
    while (conn := await find(places)) is None:
        if not told:
            write_message(stdout, {"state": "offline"})
            told = True
        if await closed(LOOK_S):
            return 1
    reader, writer = conn
    write_message(stdout, {"state": "ready"})

    async def to_brain() -> None:
        while (msg := await inbox.get()) is not None:
            try:
                data = base64.b64decode(msg["b"], validate=True) if "b" in msg else msg["t"]
                writer.write(pack(data))
            except (KeyError, TypeError, AttributeError, binascii.Error):
                continue  # not one of ours: nothing to pass on
            await writer.drain()

    async def to_browser() -> None:
        while (data := await read(reader)) is not None:
            if isinstance(data, str):  # voice (binary) has no use here
                await asyncio.to_thread(write_message, stdout, {"t": data})

    tasks = [asyncio.create_task(to_brain()), asyncio.create_task(to_browser())]
    try:
        await asyncio.wait(tasks, return_when=asyncio.FIRST_COMPLETED)
    finally:
        for t in tasks:
            t.cancel()
        await asyncio.gather(*tasks, return_exceptions=True)
        writer.close()
    return 0


def main(args: list[str]) -> int:
    if not allowed(args):
        print("browser-host is started by the Falling Fast browser extension", file=sys.stderr)
        return 2
    stdin, stdout = sys.stdin.buffer, sys.stdout.buffer
    sys.stdout = sys.stderr  # a stray print must not break the message stream
    code = asyncio.run(bridge(stdin, stdout, ports()))
    stdout.flush()
    os._exit(code)  # the reading thread may still wait on stdin
