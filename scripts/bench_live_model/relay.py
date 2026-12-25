"""A model server whose answers a live agent writes, for bench_tasks.py and bench_screenshots.py.
    python relay.py PORT DIR TOKENIZER.json     (needs tokenizers<0.23)

It is for an agent that has no API key to give, such as a Claude Code subagent
following protocol.txt. Each request goes to DIR/N.txt (only what is new in it),
and turn.sh brings the reply back. DIR/log.jsonl keeps every turn. Tokens are
counted here, not billed: text with the tokenizer you name, pictures by
Anthropic's published rule. The time an agent takes is not an API's time."""

import base64
import json
import sys
import time
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from tokenizers import Tokenizer

port, d, tok = int(sys.argv[1]), Path(sys.argv[2]), Tokenizer.from_file(sys.argv[3])
d.mkdir(parents=True, exist_ok=True)
lock, last, n = threading.Lock(), [], 0


def parts(m):
    c = m["content"]
    return [{"type": "text", "text": c}] if isinstance(c, str) else c


def picture_tokens(p):
    b = base64.b64decode(p["image_url"]["url"].split(",", 1)[1])
    if b[:4] == b"\x89PNG":
        w, h = int.from_bytes(b[16:20]), int.from_bytes(b[20:24])
    else:
        i = 2
        while not (0xC0 <= b[i + 1] <= 0xC3):
            i += 2 + int.from_bytes(b[i + 2 : i + 4])
        h, w = int.from_bytes(b[i + 5 : i + 7]), int.from_bytes(b[i + 7 : i + 9])
    return -(-w // 28) * -(-h // 28)


class H(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def do_GET(self):
        self.send_response(404)
        self.end_headers()

    def do_POST(self):
        global last, n
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        ms = body["messages"]
        with lock:
            n += 1
            k = n
            i = 0
            while i < len(ms) and i < len(last) and ms[i] == last[i]:
                i += 1
            new = ms[i:] if i else ms
            last = ms
        text, pics = [], 0
        for m in new:
            text.append(f"=== {m['role']} ===")
            for p in parts(m):
                if p.get("type") == "text":
                    text.append(p["text"])
                else:
                    pics += 1
                    f = d / f"{k}-{pics}.jpg"
                    f.write_bytes(base64.b64decode(p["image_url"]["url"].split(",", 1)[1]))
                    text.append(f"[picture: {f}]")
        tokens = sum(len(tok.encode(p["text"]).ids) for m in ms for p in parts(m) if p.get("type") == "text")
        ims = [p for m in ms for p in parts(m) if p.get("type") != "text"]
        allpics = len(ims)
        ptok = sum(map(picture_tokens, ims))
        tokens += ptok
        t = time.time()
        (d / f"{k}.tmp").write_text("\n".join(text))
        (d / f"{k}.tmp").rename(d / f"{k}.txt")
        r = d / f"{k}.reply"
        try:
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.end_headers()
            while not r.exists():
                time.sleep(0.05)
                if time.time() - t > 240:
                    return
                if int((time.time() - t) * 20) % 100 == 0:
                    self.wfile.write(b": wait\n\n")
                    self.wfile.flush()
            time.sleep(0.05)
            out = r.read_text()
            o = len(tok.encode(out).ids)
            with lock, open(d / "log.jsonl", "a") as f:
                f.write(
                    json.dumps(
                        {
                            "n": k,
                            "at": t,
                            "wait_s": round(time.time() - t, 2),
                            "input_tokens": tokens,
                            "pictures": allpics,
                            "picture_tokens": ptok,
                            "output_tokens": o,
                            "new": text,
                            "reply": out,
                        }
                    )
                    + "\n"
                )
            self.wfile.write(
                ("data: " + json.dumps({"choices": [{"delta": {"content": out.rstrip() + "\n"}}]}) + "\n\n").encode()
            )
            self.wfile.write(
                (
                    "data: "
                    + json.dumps({"choices": [], "usage": {"prompt_tokens": tokens, "completion_tokens": o}})
                    + "\n\ndata: [DONE]\n\n"
                ).encode()
            )
        except BrokenPipeError:
            pass


ThreadingHTTPServer(("127.0.0.1", port), H).serve_forever()
