"""The reply grammar for model servers on this computer (brain/grammar.py).

The test reads the GBNF itself: a tiny sampler writes random replies from it,
which parse_line must take, and the same tree turned into a regular
expression answers whether a line the prompt offers is allowed.
"""

import asyncio
import json
import random
import re
import unicodedata

import httpx
import pytest

from fallingfast.brain.grammar import MAX_BROWSER_LINES, MAX_LINES, number_range, planner_grammar
from fallingfast.brain.prompt import system_prompt
from fallingfast.commands import Command, LineParser, Rejected, parse_line
from fallingfast.elements import parse_table, typed_nowhere
from fallingfast.providers import _http, openai_compatible
from fallingfast.providers.base import Message
from fallingfast.providers.fake import FakeProvider

W, H = 1280, 800

_TOKEN = re.compile(
    r"""\s*(?:(?P<lit>"(?:\\.|[^"\\])*")|(?P<cls>\[(?:\\.|[^\]\\])*\])|(?P<name>[a-zA-Z0-9-]+)"""
    r"""|(?P<rep>\{\d+(?:,\d*)?\}|[?*+])|(?P<op>[()|]))"""
)
_ESCAPE = re.compile(r"\\(x[0-9a-fA-F]{2}|u[0-9a-fA-F]{4}|U[0-9a-fA-F]{8}|.)")


def _char(m: re.Match) -> str:
    e = m.group(1)
    return chr(int(e[1:], 16)) if e[0] in "xuU" and len(e) > 1 else {"n": "\n", "t": "\t", "r": "\r"}.get(e, e)


def _class(text: str) -> tuple[bool, list[tuple[int, int]]]:
    body = text[1:-1]
    negated = body.startswith("^")
    body = body[1:] if negated else body
    chars = [m.group(0) for m in re.finditer(rf"{_ESCAPE.pattern}|.", body, re.S)]
    ranges, i = [], 0
    while i < len(chars):
        low = _ESCAPE.sub(_char, chars[i])
        if i + 2 < len(chars) and chars[i + 1] == "-":
            ranges.append((ord(low), ord(_ESCAPE.sub(_char, chars[i + 2]))))
            i += 3
        else:
            ranges.append((ord(low), ord(low)))
            i += 1
    return negated, ranges


def read(gbnf: str) -> dict:
    """name -> ("alt", [("seq", [(node, low, high)])])."""
    rules = {}
    for line in gbnf.splitlines():
        name, body = line.split(" ::= ", 1)
        tokens, at = [], 0
        while at < len(body.rstrip()):
            m = _TOKEN.match(body, at)
            assert m, (name, body[at : at + 40])
            tokens.append((m.lastgroup, m.group(m.lastgroup)))
            at = m.end()

        def alternatives(i, tokens=tokens):
            alts, seq = [], []
            while i < len(tokens):
                kind, text = tokens[i]
                i += 1
                if text == ")" and kind == "op":
                    break
                if kind == "op" and text == "|":
                    alts.append(("seq", seq))
                    seq = []
                elif kind == "rep":
                    node = seq.pop()[0]
                    if text[0] == "{":
                        low, _, high = text[1:-1].partition(",")
                        seq.append((node, int(low), int(high or low)))
                    else:
                        seq.append((node, 1 if text == "+" else 0, 1 if text == "?" else 10_000))
                elif kind == "op":
                    node, i = alternatives(i)
                    seq.append((node, 1, 1))
                elif kind == "lit":
                    seq.append((("lit", _ESCAPE.sub(_char, text[1:-1])), 1, 1))
                elif kind == "cls":
                    seq.append((("cls", _class(text)), 1, 1))
                else:
                    seq.append((("ref", text), 1, 1))
            alts.append(("seq", seq))
            return ("alt", alts), i

        rules[name] = alternatives(0)[0]
    return rules


# Code points with no character yet are left to the parser (see the module).
_POOL = [chr(c) for c in range(0x20, 0x7F)] * 3 + list("éßñ北€–…\U0001f600\u00a0\u200b\u2028\ufeff“”")
_POOL += [c for c in map(chr, range(0, 0x3400, 7)) if unicodedata.category(c) != "Cn"]


def sample(rules: dict, rng: random.Random, name: str = "root", lines: int = 4) -> str:
    def walk(node) -> str:
        kind, value = node
        if kind == "lit":
            return value
        if kind == "ref":
            return walk(rules[value])
        if kind == "cls":
            negated, ranges = value
            if not negated:
                low, high = rng.choice(ranges)
                return chr(rng.randint(low, high))
            while True:
                c = rng.choice(_POOL)
                if not any(low <= ord(c) <= high for low, high in ranges):
                    return c
        if kind == "alt":
            return walk(rng.choice(value))
        out = []
        for child, low, high in value:
            # Mostly few repeats, now and then the longest allowed.
            few = min(high, low + (lines if name == "root" else 4))
            count = high if high > low and rng.random() < 0.002 else rng.randint(low, few)
            out += [walk(child) for _ in range(count)]
        return "".join(out)

    return walk(rules[name])


def pattern(rules: dict, name: str = "root") -> re.Pattern:
    def build(node) -> str:
        kind, value = node
        if kind == "lit":
            return re.escape(value)
        if kind == "ref":
            return build(rules[value])
        if kind == "cls":
            negated, ranges = value
            body = "".join(f"\\U{low:08x}-\\U{high:08x}" for low, high in ranges)
            return f"[{'^' if negated else ''}{body}]"
        if kind == "alt":
            return "(?:" + "|".join(build(a) for a in value) + ")"
        return "".join(
            build(child) if (low, high) == (1, 1) else f"(?:{build(child)}){{{low},{high}}}"
            for child, low, high in value
        )

    return re.compile(build(rules[name]))


def table(w: int = W, h: int = H, *more):
    els = [
        dict(n=1, role="field", placeholder="Search", x=4, y=10, w=80, h=16),
        dict(n=2, role="button", title="Send", x=90, y=10, w=30, h=16),
        dict(n=7, role="button", title="Redo", x=4, y=60, w=30, h=16, enabled=False),
        dict(n=143, role="link", title="Help", x=4, y=90, w=30, h=16),
    ]
    return parse_table(dict(table="t", frame_seq=1, frame=[w, h], elements=[*els, *more]))


SESSIONS = {
    "plain": {},
    "linux": {"platform": "linux", "app_client": True, "elements": True},
    "mac app": {"platform": "macos", "app_client": True, "elements": True, "pointer": True},
    "own desktop": {"platform": "linux", "own_desktop": True, "find": True, "elements": True},
    "no drawing": {"platform": "windows", "draw": False},
    "grid": {"space": "norm1000", "elements": True},
    "browser": {"browser": True, "find": True, "elements": True},
    "guide": {"guide": True, "elements": True, "platform": "linux"},
    "old guide": {"guide": True, "draw": False, "elements": True, "platform": "macos"},
}


def one_line(rules: dict) -> dict:
    """The rules with `line` as every line on its own, whatever may follow it."""
    parts = [rules[k] for k in ("nowhere", "firm", "loose") if k in rules]
    return {**rules, "line": ("alt", [a for _, alts in parts for a in alts])} if parts else rules


def build(kw: dict, w: int = W, h: int = H):
    kw = dict(kw)
    elements = table(w, h) if kw.pop("elements", False) else None
    return read(planner_grammar(width=w, height=h, elements=elements, **kw)), elements, kw


# The sums a grammar cannot do; everything else it writes must parse.
BEYOND = re.compile(r"runs outside|two different points|path longer|asks for a password|^open needs")


@pytest.mark.parametrize("kind", SESSIONS)
def test_every_sampled_reply_parses(kind):
    rng = random.Random(kind)
    for w, h in [(W, H), (128, 96), (3840, 2160), (999, 10)]:
        rules, elements, kw = build(SESSIONS[kind], w, h)
        limit = MAX_BROWSER_LINES if kw.get("browser") else MAX_LINES
        for _ in range(300):
            reply = sample(rules, rng)
            parser = LineParser(
                width=w,
                height=h,
                space=kw.get("space", "pixels"),
                elements=elements,
                find=kw.get("find", False),
            )
            lines = reply.removesuffix("\n").split("\n")
            # A `type` that names no field comes on top of the line before it.
            assert len(lines) - sum(x.startswith('type "') for x in lines) <= limit
            out = parser.feed(reply) + parser.flush()
            assert not parser.prose, (reply, parser.prose)
            assert len(out) == len(lines), reply
            for p in out:
                assert isinstance(p, Command) or BEYOND.search(p.reason), (p.raw, p.reason)


def test_every_line_rule_is_reached():
    """The sampler test means little unless each alternative is written."""
    for kind, kw in SESSIONS.items():
        rules = one_line(build(kw)[0])
        rng = random.Random(1)
        for alternative in rules["line"][1]:
            only = {**rules, "one": ("alt", [alternative])}
            for _ in range(40):
                line = sample(only, rng, "one")
                p = parse_line(line, width=1001, height=1001, elements=table(1001, 1001) if "elements" in kw else None)
                if not kw.get("space"):
                    p = parse_line(line, width=W, height=H, elements=table() if "elements" in kw else None)
                assert isinstance(p, Command) or BEYOND.search(p.reason), (kind, line, p)


DRAWN = ['box 1 2 30 40 "Send"', "arrow 1 2 30 40", 'step 1 5 5 "here"', 'label 5 5 "x"', "erase @a", "clear"]
ELEMENT = ["press #2", "click #2", 'type #1 "a\\nb"', "focus #7", 'box #2 "go"', "circle #7", 'answer #1 "ok"']
ACT = [
    "move 0 0",
    "click 1279 799",
    "click 10 20 right x2",
    "double 5 5",
    "drag 1 2 3 4",
    "scroll 640 400 0 -600",
    'type "He said \\"hi\\" \\\\ bye\\n"',
    'type "it’s 北京"',
    "press ctrl+l",
    "press cmd+shift+t",
    "press return",
    "press cmd+,",
    "press win",
    "hold shift",
    "release shift",
    "hold mouse left",
    "release mouse",
    "wait 10000",
    'until "Saved" 30',
    'until gone "Loading" 600',
    "until change 5",
    "inspect 0 0 1280 800",
    'say "Done."',
    'note "price is 4 €"',
    'task add "buy milk"',
    "task activate 3",
    "task done 3",
    'done "all set"',
    'answer "## Title\\n1. one"',
]


@pytest.mark.parametrize(
    "kind, allowed, refused",
    [
        ("linux", ACT + DRAWN + ELEMENT, ['open "Files"', "press #7", 'type #7 "x"', "press #3", 'find "x"']),
        (
            "mac app",
            [*ACT, 'point "Click the \\"Apply\\" button"', 'open "Safari"', "copy 0 0 8 8"]
            + ['open "https://example.com/a%20b?q=1#x"', 'open "http://localhost:11434"']
            + ['open "mailto:a@example.com?subject=Hi%20you&body=x"'],
            ['open "file:///etc/passwd"', 'open "https://exa mple.com"', "copy 0 0 7 8", "click 1280 5"],
        ),
        ("own desktop", ['open "LibreOffice Calc"'], ['open "https://example.com"', 'point "x"']),
        ("plain", ["click 5 5"], ["press #1", 'open "Files"', 'point "x"', "Sure, I will click.", "```"]),
        ("no drawing", ["click 5 5"], ["clear", 'answer "x"', "box 1 1 5 5"]),
        ("grid", ["click 1000 1000"], ["click 1001 5"]),
        (
            "browser",
            ['open "https://duckduckgo.com/?q=a+b"', "press #2", 'type #1 "x"', "focus #143", 'find "Total"']
            + ["press alt+left", "scroll 10 10 0 500", 'done "x"', "hold mouse"],
            ["hold shift", 'task add "x"', "clear", 'open "Safari"', "move 5"],
        ),
        (
            "guide",
            ['point 5 5 "Here"', 'point #7 "Redo"', 'box 1 1 9 9 "a" @one color=red keep width=3']
            + ['card 5 5 "a\\nb"', "stroke 1 1 2 2 3 3 speed=slow", "pen 5 5 1 1 -1 2", "line 1 1 9 9"]
            + ["highlight 1 1 5 5", 'answer "x"', "inspect 0 0 10 10", "erase @one"],
            ["click 5 5", 'type "x"', "press return", "press #2", 'done "x"', 'open "Files"'],
        ),
        (
            "old guide",
            ['say "hi"', 'point 5 5 "x"', "circle 5 5 9", "arrow 1 1 9 9", "highlight 1 1 5 5", "clear"],
            ['answer "x"', "box 1 1 5 5", "click 5 5"],
        ),
    ],
)
def test_offered_lines_are_allowed_and_others_are_not(kind, allowed, refused):
    rules = one_line(build(SESSIONS[kind])[0])
    line = pattern(rules, "line")
    done = pattern(rules, "done") if "done" in rules else None
    for text in allowed:
        assert line.fullmatch(text) or done and done.fullmatch(text), (kind, text)
    for text in refused:
        assert not (line.fullmatch(text) or done and done.fullmatch(text)), (kind, text)


def test_done_ends_a_reply():
    reply = pattern(build({})[0])
    assert reply.fullmatch('click 1 2\ndone "x"\n') and reply.fullmatch('done "x"\n')
    assert not reply.fullmatch('done "x"\nclick 1 2\n')
    # The last line needs no newline: that is where a model ends.
    assert reply.fullmatch("click 1 2") and reply.fullmatch('click 1 2\ndone "x"')
    assert not reply.fullmatch("") and not reply.fullmatch("click 1 2click 3 4")


def test_after_a_tick_typing_names_its_field():
    """elements.typed_nowhere refuses the line; here it cannot be written."""
    yes = dict(n=9, role="radio", title="Yes", x=4, y=70, w=30, h=8)
    form = table(W, H, yes)
    rules = read(planner_grammar(width=W, height=H, elements=form, browser=True))
    reply = pattern(rules)
    for good in (
        'press #9\ntype #1 "2"\npress #2\ntype "x"',
        'type "x"\npress #9\nclick 1 2\ntype "x"\ndone "x"',
        'focus #1\ntype "x"\npress #9\ndone "x"\n',
        "press #9\npress #9",
        'type "x"\ndone "x"',
        "focus #143\npress return",
    ):
        assert reply.fullmatch(good), good
    for bad in (
        'type #143 "Help"',
        'focus #143\ntype "Help"',
        'press #9\ntype "2"',
        'click #9\ntype "2"\ndone "x"',
        'type #9 "2"',
    ):
        assert not reply.fullmatch(bad), bad
    # A page of links and buttons: nothing on it takes text.
    parts = [dict(n=1, role="AXLink", title="Next", x=4, y=70, w=30, h=8)]
    parts += [dict(n=2, role="AXButton", title="Buy", x=40, y=70, w=30, h=8)]
    page = dict(table="t", frame_seq=1, frame=[W, H], elements=parts)
    for form_, takes in (
        (parse_table({**page, "page": {"url": "https://a.example"}}), False),
        (parse_table(page), True),
    ):
        shop = pattern(read(planner_grammar(width=W, height=H, elements=form_, browser=True)))
        assert shop.fullmatch('press #2\nfocus #1\npress return\ntype "x"')
        for line in ('type #2 "x"', 'focus #2\ntype "x"'):
            assert bool(shop.fullmatch(line)) == takes, line
    rng = random.Random(5)
    for _ in range(300):
        parser = LineParser(width=W, height=H, elements=form)
        out = parser.feed(sample(rules, rng)) + parser.flush()
        assert not parser.prose
        for before, p in zip([None, *out], out):
            if isinstance(p, Rejected):
                break  # and so ends the reply
            assert not typed_nowhere(before, p, form), (before, p)


def test_every_command_the_prompts_list_has_a_rule():
    """A verb added to a prompt and not here would be one the model cannot write."""
    for kind, kw in SESSIONS.items():
        flags = {k: v for k, v in kw.items() if k != "elements"}
        prompt = system_prompt(elements=bool(kw.get("elements")), **flags)
        listed = re.split(r"\nHow (?:to work|to answer)", prompt)[0]
        verbs = {m.group(1) for m in re.finditer(r"^([a-z]+)(?=  | [A-Z\"#@|(]| [a-z]+ (?:[\"A-Z]|add))", listed, re.M)}
        text = planner_grammar(width=W, height=H, elements=table() if kw.get("elements") else None, **flags)
        missing = {v for v in verbs if not re.search(rf'"{v}[ "]', text)}
        assert verbs and not missing, (kind, missing)


@pytest.mark.parametrize("low, high", [(0, 0), (0, 799), (1, 1280), (8, 1001), (1, 65535), (0, 10000), (95, 205)])
def test_number_range(low, high):
    exact = pattern(read(f"root ::= {number_range(low, high)}"))
    assert [n for n in range(0, 70000) if exact.fullmatch(str(n))] == list(range(low, high + 1))
    assert not exact.fullmatch(f"0{high}")


# ------------------------------------------------------------- which servers
def serve(owner, template="{{ messages }}", reject=None, seen=None, shown=None):
    """A model server's replies; `reject`: the status for a request with a grammar;
    `shown`: how llama.cpp writes a request with thinking off (None: it cannot)."""

    def handle(request):
        seen.append(request)
        path = request.url.path
        if path == "/v1/models":
            return httpx.Response(200, json={"data": [{"id": "m", "owned_by": owner}]})
        if path == "/props":
            return httpx.Response(200, json={"chat_template": template})
        body = json.loads(request.content)
        if path == "/apply-template":
            assert body["chat_template_kwargs"] == {"enable_thinking": False}
            return httpx.Response(200 if shown else 404, json={"prompt": shown} if shown else {})
        if reject and ("grammar" in body or "structured_outputs" in body):
            return httpx.Response(reject, json={"error": {"message": "Failed to parse grammar"}})
        sse = 'data: {"choices":[{"delta":{"content":"click 1 2\\n"}}]}\n\ndata: [DONE]\n\n'
        return httpx.Response(200, text=sse, headers={"content-type": "text/event-stream"})

    return httpx.AsyncClient(transport=httpx.MockTransport(handle))


def ask(monkeypatch, client, *, turns=1, model="qwen2.5vl:7b", base="http://127.0.0.1:8080/v1", **kw):
    monkeypatch.setattr(openai_compatible, "_grammar_kinds", {})
    monkeypatch.setattr(openai_compatible, "client", lambda *a: client)
    monkeypatch.setattr(_http, "client", lambda *a: client)
    provider = openai_compatible.OpenAICompatibleProvider(model, None, base, **kw)

    async def run():
        out = []
        for _ in range(turns):
            text = [t async for t in provider.stream([Message("user", "x")], grammar=lambda: 'root ::= "a"\n')]
            out.append("".join(text))
        return out

    assert asyncio.run(run()) == ["click 1 2\n"] * turns


def bodies(seen):
    return [json.loads(r.content) for r in seen if r.url.path.endswith("/chat/completions")]


@pytest.mark.parametrize(
    "owner, field", [("llamacpp", "grammar"), ("vllm", "structured_outputs"), ("organization_owner", None)]
)
def test_only_a_server_that_takes_a_grammar_gets_one(monkeypatch, owner, field):
    seen = []
    ask(monkeypatch, serve(owner, seen=seen), turns=2)
    assert [r.url.path for r in seen].count("/v1/models") == 1  # asked once
    for body in bodies(seen):
        assert ({"grammar", "structured_outputs"} & set(body)) == ({field} if field else set())


@pytest.mark.parametrize(
    "how",
    [
        {"template": "{% if enable_thinking %}<think>{% endif %}"},
        {"template": "<|channel|>analysis"},
        {"owner": "vllm", "model": "Qwen/Qwen3.5-9B"},
        {"owner": "vllm", "model": "some-new-model"},
        {"reasoning_effort": "high"},
        {"base": "https://api.example.com/v1"},
        {"vendor": "lmstudio"},
        {"vendor": "ollama"},
    ],
    ids=str,
)
def test_thinking_models_and_other_servers_are_left_alone(monkeypatch, how):
    seen = []
    client = serve(how.pop("owner", "llamacpp"), how.pop("template", "{{ messages }}"), seen=seen)
    ask(monkeypatch, client, **how)
    assert not {"grammar", "structured_outputs"} & set(bodies(seen)[0])


@pytest.mark.parametrize(
    "shown, held",
    [
        ("user hi assistant <think>\n\n</think>\n\n", True),
        ("user hi assistant <think>\n", False),  # it would still think
        ("user hi assistant", False),
        ("<think></think> user hi assistant", False),
    ],
)
def test_a_model_whose_thinking_llamacpp_can_switch_off_gets_the_grammar(monkeypatch, shown, held):
    seen = []
    ask(monkeypatch, serve("llamacpp", "{% if enable_thinking %}<think>", seen=seen, shown=shown), turns=2)
    for body in bodies(seen):
        assert ("grammar" in body) == ("chat_template_kwargs" in body) == held


def test_a_server_that_refuses_the_grammar_is_asked_without_it_from_then_on(monkeypatch):
    seen = []
    ask(monkeypatch, serve("llamacpp", reject=400, seen=seen), turns=2)
    assert ["grammar" in b for b in bodies(seen)] == [True, False, False]


def test_the_brain_holds_a_reply_to_this_turns_commands(monkeypatch):
    from test_brain import make

    class Local(FakeProvider):
        takes_grammar = True

        async def stream(self, messages, *, grammar=None, **kw):
            seen.append(grammar())
            async for text in super().stream(messages, **kw):
                yield text

    seen = []
    brain, *_ = make([])
    brain.provider = Local(script=['done "ok"\n'])
    asyncio.run(brain.run("say hello"))
    assert seen and seen[0].startswith('root ::= done "\\n"? | line')
