"""A session over the brain's private control channel (server/__init__.py).

The bridge sends `{"op": "browser"}` like any control request; after the
answer both sides speak the session protocol in frames: 4 bytes of length, 1
byte of kind (0 text, 1 binary), then the payload.
"""

from __future__ import annotations

import asyncio
import struct

from websockets.exceptions import ConnectionClosedError, ConnectionClosedOK

BROWSER_OP = "browser"
FRAME = struct.Struct(">IB")
MAX_FRAME = 8 << 20  # as the WebSocket's max_size
TEXT, BINARY = 0, 1


def pack(data: str | bytes) -> bytes:
    kind, body = (TEXT, data.encode()) if isinstance(data, str) else (BINARY, bytes(data))
    return FRAME.pack(len(body), kind) + body


async def read(reader: asyncio.StreamReader) -> str | bytes | None:
    """The next frame, or None when the other side closed."""
    try:
        size, kind = FRAME.unpack(await reader.readexactly(FRAME.size))
        if size > MAX_FRAME or kind not in (TEXT, BINARY):
            raise ValueError("invalid frame")
        body = await reader.readexactly(size)
    except (asyncio.IncompleteReadError, ConnectionError):
        return None
    return body.decode() if kind == TEXT else body


class Channel:
    """What Hub.session and Session use of a WebSocket, over a stream."""

    def __init__(self, reader: asyncio.StreamReader, writer: asyncio.StreamWriter):
        self.reader, self.writer = reader, writer

    async def send(self, data: str | bytes) -> None:
        if self.writer.is_closing():
            raise ConnectionClosedError(None, None)
        try:
            self.writer.write(pack(data))
            await self.writer.drain()
        except ConnectionError as exc:
            raise ConnectionClosedError(None, None) from exc

    async def recv(self) -> str | bytes:
        msg = await read(self.reader)
        if msg is None:
            raise ConnectionClosedOK(None, None)
        return msg

    async def close(self, code: int = 1000, reason: str = "") -> None:
        self.writer.close()

    def __aiter__(self):
        return self

    async def __anext__(self) -> str | bytes:
        msg = await read(self.reader)
        if msg is None:
            raise StopAsyncIteration
        return msg
