"""Talk to an installed `fallingfast mcp` the way another AI does.

  python mcp_hello.py COMMAND [ARGS...]

It lists the tools and calls one with no app running, which must come back as
a sentence for the user, not as a stack or a hang.
"""

import asyncio
import sys

from mcp import ClientSession, StdioServerParameters
from mcp.client.stdio import stdio_client


async def main() -> None:
    server = StdioServerParameters(command=sys.argv[1], args=sys.argv[2:])
    async with asyncio.timeout(60), stdio_client(server) as pipes, ClientSession(*pipes) as ai:
        await ai.initialize()
        names = {t.name for t in (await ai.list_tools()).tools}
        assert {"fallingfast_run_task", "fallingfast_observe", "fallingfast_act"} <= names, names
        answer = await ai.call_tool("fallingfast_observe", {"picture": False})
        text = answer.content[0].text
        assert "Falling Fast is not running" in text, text
        print(f"ok: {len(names)} tools; without the app: {text}")


asyncio.run(main())
