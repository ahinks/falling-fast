"""The long job of BENCHMARKS.md: an order desk with N orders to book and close.
    python order_desk.py PORT N STATE.json
The names are made up. STATE.json and /state hold the score; no page links there."""

import html
import json
import random
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

port, N, out = int(sys.argv[1]), int(sys.argv[2]), Path(sys.argv[3])
R = random.Random(77)
FIRST = (
    "Rosa Emil Tuva Omar Lina Jonas Petra Sami Vera Hugo Ines Karl Maja Theo Nadia Otto Elsa Ravi Clara Bruno".split()
)
LAST = "Lindqvist Okafor Brandt Moreau Haddad Nowak Silva Berg Castell Dorsey Iversen Kowal Marsh Petrov Quist Romero Stahl Tanaka Ueland Voss".split()
ITEMS, COLOURS = ["Mug", "Plate", "Bowl", "Vase", "Jug"], ["Blue", "Green", "White", "Red", "Grey"]
MONTHS = "January February March April May June".split()
WORD = {2: "two", 3: "three", 4: "four", 5: "five", 6: "six", 8: "eight", 10: "ten", 12: "a dozen"}
SAY = [
    "Hi, {n} here. Could I get {q} {c} {i}s, delivered on {d}? If {c} is sold out, {c2} is fine too.",
    "Hello! My sister loved hers, so please send me {q} {i}s in {c}. {c2} if you have run out. We are away until {d}, so bring them that day. Best, {n}",
    "Order for {n}: {i}s, {q} of them. I would like {c} (second choice {c2}). Delivery {d}. Last time it was 7 plates, ignore that one.",
    "Good morning, it is {n}. On {d} we have guests and need {q} {i}s. {c} would be best, otherwise {c2}.",
]
orders = []
for k in range(1, N + 1):
    c, c2 = R.sample(COLOURS, 2)
    q = R.choice(list(WORD))
    m, day = R.randrange(6), R.randint(1, 28)
    o = dict(
        k=k,
        name=f"{R.choice(FIRST)} {R.choice(LAST)}",
        item=R.choice(ITEMS),
        qty=q,
        date=f"2027-{m + 1:02}-{day:02}",
        c=c,
        c2=c2,
        out=R.random() < 0.3,
    )
    o["text"] = R.choice(SAY).format(
        n=o["name"], q=WORD[q], c=c.lower(), c2=c2.lower(), i=o["item"].lower(), d=f"{day} {MONTHS[m]}"
    )
    o["code"] = "".join(R.choice("ABCDEFGHJKMNPQRSTUVWXYZ23456789") for _ in range(5))
    orders.append(o)
day_code = "".join(R.choice("ABCDEFGHJKMNPQRSTUVWXYZ") for _ in range(6))
state = {o["k"]: dict(booked=None, closed=False, tries=0) for o in orders}
hits = 0


def save():
    out.write_text(json.dumps(score()))


def score():
    good = [o["k"] for o in orders if state[o["k"]]["closed"] and state[o["k"]]["booked"] == want(o)]
    return dict(
        n=N,
        right=len(good),
        closed=sum(s["closed"] for s in state.values()),
        wrong=[o["k"] for o in orders if state[o["k"]]["closed"] and o["k"] not in good],
        day_code=day_code,
        requests=hits,
    )


def want(o):
    return dict(
        name=o["name"], item=o["item"], colour=o["c2"] if o["out"] else o["c"], qty=str(o["qty"]), date=o["date"]
    )


def page(t, b):
    return f"<!doctype html><html lang=en><meta charset=utf-8><title>{t}</title><style>body{{font:16px sans-serif;margin:24px;max-width:900px}}label{{display:block;margin:8px 0}}td,th{{padding:3px 12px;text-align:left}}</style><h1>{t}</h1>{b}"


def home():
    left = [o for o in orders if not state[o["k"]]["closed"]]
    rows = "".join(
        f"<tr><td><a href=/order/{o['k']}>Order {o['k']}</a><td>{'open' if not state[o['k']]['closed'] else 'closed'}"
        for o in orders
    )
    top = (
        f"<p>{len(left)} of {N} orders are open.</p>"
        if left
        else f"<p>All {N} orders are closed. Day code: <b>{day_code}</b></p>"
    )
    return page("Order desk", top + f"<table><tr><th>Order<th>Status{rows}</table>")


def order(o, msg=""):
    s = state[o["k"]]

    def sel(name, label, values):
        options = "".join(f"<option>{x}</option>" for x in values)
        return f"<label>{label} <select name={name}><option value=''>Choose</option>{options}</select></label>"

    b = f"<p><a href=/>All orders</a></p><h2>Message</h2><p>{html.escape(o['text'])}</p>"
    if msg:
        b += f"<p role=alert><b>{html.escape(msg)}</b></p>"
    if s["closed"]:
        b += "<p>This order is closed.</p>"
    elif s["booked"]:
        b += f"<h2>Close the order</h2><p>Booked. Confirmation code: {o['code']}</p><form method=post action=/order/{o['k']}/close><label>Confirmation code <input name=code></label><button>Close order</button></form>"
    else:
        b += f"<h2>Book it</h2><form method=post action=/order/{o['k']}><label>Customer <input name=name></label>{sel('item', 'Item', ITEMS)}{sel('colour', 'Colour', COLOURS)}<label>Quantity <input name=qty></label><label>Delivery date (YYYY-MM-DD) <input name=date></label><button>Book</button></form>"
    return page(f"Order {o['k']}", b)


class H(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def send(self, b, code=200, to=None):
        self.send_response(code)
        if to:
            self.send_header("Location", to)
        b = b.encode()
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(b)))
        self.end_headers()
        self.wfile.write(b)

    def find(self):
        p = urlsplit(self.path).path.strip("/").split("/")
        return p, next((o for o in orders if len(p) > 1 and p[0] == "order" and p[1] == str(o["k"])), None)

    def do_GET(self):
        global hits
        hits += 1
        p, o = self.find()
        if p == ["state"]:
            return self.send(json.dumps(score()))
        self.send(home() if p == [""] else order(o) if o else page("Not found", ""), 200 if p == [""] or o else 404)

    def do_POST(self):
        global hits
        hits += 1
        p, o = self.find()
        f = {
            k: v[0].strip() for k, v in parse_qs(self.rfile.read(int(self.headers["Content-Length"])).decode()).items()
        }
        s = state[o["k"]]
        if p[-1] == "close":
            if s["booked"] and f.get("code") == o["code"]:
                s["closed"] = True
                save()
                return self.send("", 303, "/")
            return self.send(order(o, "That is not the confirmation code."))
        s["tries"] += 1
        if any(not f.get(k) for k in ("name", "item", "colour", "qty", "date")):
            return self.send(order(o, "Fill in every field."))
        if o["out"] and f["colour"] == o["c"]:
            return self.send(order(o, f"{o['item']}s in {o['c'].lower()} are sold out. Choose another colour."))
        s["booked"] = {k: f[k] for k in ("name", "item", "colour", "qty", "date")}
        save()
        self.send("", 303, f"/order/{o['k']}")


save()
ThreadingHTTPServer(("127.0.0.1", port), H).serve_forever()
