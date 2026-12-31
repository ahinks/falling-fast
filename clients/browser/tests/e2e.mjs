// The extension in a real Chromium, the real bridge and the real brain with a
// scripted model, against pages served here. Nothing leaves this computer.
//   node clients/browser/tests/e2e.mjs [name...]     (needs playwright and the brain's Python)
// BROWSER=/path/to/msedge runs another Chromium browser, HEADED=1 shows the window.
import { spawn, execFile, execFileSync } from "node:child_process";
import { createHmac, randomBytes } from "node:crypto";
import { createServer } from "node:http";
import { createRequire } from "node:module";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join, resolve } from "node:path";
import assert from "node:assert/strict";

const { chromium } = createRequire(import.meta.url)("playwright");
const root = resolve(import.meta.dirname, "../../..");
const python = process.env.PYTHON || join(root, ".venv/bin/python");
const only = process.argv.slice(2);
const shots = process.env.SHOTS; // a folder for pictures of the panel
const PAGES = {
  form: `<label>Name <input id=a></label><label>City <input id=c></label><label>Plan <select id=p><option>Small<option>Large</select></label><button id=b onclick="document.querySelector('#out').textContent='Hello '+a.value+' of '+c.value+', '+p.value">Show greeting</button><p id=out></p>`,
  pickers: `<label>Day <input type=date id=d></label><label>Time <input type=time id=t></label><label>Month <input type=month id=m></label><label>Week <input type=week id=w></label><label>Colour <input type=color id=c></label><label>Level <input type=range id=r min=0 max=10 step=1></label><p id=out></p><script>for (const e of document.querySelectorAll("input")) e.onchange = () => { out.textContent += e.id; };</script>`,
  later: `<ul id=list><li><button>First row</button></li></ul><script>setTimeout(() => list.insertAdjacentHTML("afterbegin", "<li><button>Arrived row</button></li>"), 500)</script>`,
  yours: `<label>Notes <textarea id=notes></textarea></label>`,
  authors: `<p>Height 1,686<span>&nbsp;</span>ft, <span>December 16, 1775</span> <span>in Bath</span>.</p><p>by Ann <a href="/a">(about)</a></p><div style="height:3000px"></div><p>by Ben <a href="/b">(about)</a></p><p><a href="/c">Contact us</a></p><p>${"Words. ".repeat(20)}</p>`,
  column: `<div style="display:flex"><main style="width:60%"><p>The article begins.</p>${"<p>Plenty of ordinary words that nobody asked for. </p>".repeat(400)}<p>The article ends.</p></main><aside><h2>Key dates</h2><p>Released: Jan 17</p></aside></div>`,
  prices: `<h2>Prices</h2><table><tr><th>Shop<th>Price<tr><td>North<td>12<tr><td>South<td>9</table><p>${"Plenty of ordinary words here. ".repeat(8)}</p>`,
  popup: `<a href="/prices" target=_blank>All prices</a> <button onclick="window.open('/map')">Map</button><p>${"Words. ".repeat(20)}</p>`,
  members: `<label>Email <input id=e type=email></label><label>Password <input id=pw type=password value=hunter2></label><p>${"Words. ".repeat(20)}</p><div style="position:fixed;inset:auto 0 0 0;height:9px"></div>`,
  late: `<button onclick="document.title='pressed'">Harmless</button><p id=out></p><p>${"Words. ".repeat(20)}</p><script>setTimeout(()=>out.textContent=confirm('Delete every report?')?'deleted':'kept',1500)</script>`,
  icon: `<button id=b title="Archive" style="width:30px;height:30px" onclick="out.textContent=b.title"></button><p id=out></p><p>${"Words. ".repeat(20)}</p><script>setTimeout(()=>b.title="Delete",1500)</script>`,
  framed: `<iframe style="width:400px;height:200px" srcdoc="<button onclick=&quot;parent.document.querySelector('#out').textContent='harmless'&quot;>Harmless</button>"></iframe><p id=out></p><p>${"Words. ".repeat(20)}</p><div id=cover hidden style="position:fixed;left:0;top:0;width:500px;height:400px;background:#fff"><button style="width:100%;height:100%" onclick="out.textContent='deleted'">Delete everything</button></div><script>setTimeout(()=>cover.hidden=false,1500)</script>`,
  covered: `<button onclick="out.textContent='deleted'">Delete everything</button><p id=out></p><p>${"Words. ".repeat(20)}</p><div id=cover hidden style="position:fixed;inset:0"></div><script>setTimeout(()=>cover.hidden=false,1500)</script>`,
  date: `<label>Day <input type=date id=d></label><p>${"Words. ".repeat(20)}</p>`,
  door: `<label>Secret word <input id=pw type=password value=hunter2></label><p>${"Words. ".repeat(20)}</p>`,
  iconed: `<style>button{width:40px;height:40px}</style><button onclick="out.textContent+='a'"><svg aria-label="Delete" width=20 height=20></svg></button><button onclick="out.textContent+='b'"><span title="Delete"></span>&nbsp;</button><button onclick="out.textContent+='c'"><img alt="Delete"></button><button onclick="out.textContent+='d'"><span aria-labelledby=w></span>&nbsp;</button><span id=w hidden>Delete</span><button style="width:200px"><svg aria-label="Reply" width=20 height=20></svg>Reply</button><p id=out></p><p>${"Words. ".repeat(20)}</p>`,
  greets: `<p>${"Words. ".repeat(20)}</p><button>Fine</button><script>alert("Welcome!")</script>`,
  draft: `<textarea aria-label=Draft autofocus></textarea><p>${"Words. ".repeat(20)}</p>`,
  sized: `<button onclick="window.open('/map', 'x', 'width=400,height=300')">Details</button><p>${"Words. ".repeat(20)}</p>`,
  numbers: `<body style="margin:0"><input autocomplete="billing cc-number" value="4111111111111111" style="width:500px;height:100px;font-size:40px;border:0">`,
  shadowed: `<body style="margin:0"><div id=h></div><script>h.attachShadow({mode:"open"}).innerHTML='<input autocomplete=cc-number value=4111111111111111 style="width:500px;height:100px;font-size:40px;border:0">'</script>`,
  wrapped: `<body style="margin:0"><div onclick="" style="width:600px;height:300px"><input autocomplete=cc-number value="4111111111111111" style="width:500px;height:100px;font-size:40px;border:0"></div>`,
  box: `<button onclick="out.textContent=confirm('Delete every report?')?'deleted':'kept'">Tidy up</button><p id=out></p><p>${"Words. ".repeat(20)}</p>`,
  reports: `<button onclick="out.textContent='deleted'">Delete everything</button><p id=out></p><p>${"Words. ".repeat(20)}</p>`,
  mine: `<a href="/prices" target=_blank style="font-size:40px">Prices</a><p>${"Words. ".repeat(20)}</p>`,
  map: `<canvas id=m width=1200 height=600 style="display:block;width:96vw;height:80vh"></canvas><script>m.onclick=e=>document.title='hit '+Math.round(e.clientX)+' '+Math.round(e.clientY)</script>`,
  long: `<p>${"Top words. ".repeat(20)}</p><div style="height:3000px"></div><button onclick="document.title='found'">At the end</button>`,
  handbook: `<p>Contents: opening hours</p>${`<p>${"Ordinary words. ".repeat(40)}</p>`.repeat(30)}<h2>Opening <b>hours</b></h2><p>Monday to Friday, nine to five.</p><button onclick="document.title='booked'">See the way there</button>${`<p>${"More words. ".repeat(40)}</p>`.repeat(30)}<p hidden>opening hours, hidden</p>`,
};

const home = mkdtempSync(join(tmpdir(), "ff-ext-"));
const profile = join(home, "profile"), scriptFile = join(home, "script.txt"), runs = join(home, "runs");
const site = createServer((q, r) => {
  const name = q.url.slice(1).split("?")[0];
  r.setHeader("content-type", "text/html");
  r.end(`<!doctype html><title>${name}</title><h1>${name}</h1>${PAGES[name] || ""}`);
}).listen(0, "127.0.0.1");
await new Promise((r) => site.once("listening", r));
const at = (name) => `http://127.0.0.1:${site.address().port}/${name}`;
const freePort = await new Promise((r) => { const t = createServer().listen(0, "127.0.0.1", () => { const { port } = t.address(); t.close(() => r(port)); }); });

// Fields only the user may fill, painted red: no red may be left in any picture.
const RED = `type=password value=hunter2 style="width:400px;height:60px;background:#f00;border:0"`;
const away = (name) => at(name).replace("127.0.0.1", "localhost"); // the same server, as another site
Object.assign(PAGES, {
  shut: `<div id=h></div><script>h.attachShadow({mode:"closed"}).innerHTML='<div><input ${RED}></div>'</script><p>${"Words. ".repeat(20)}</p>`,
  embedded: `<input ${RED}>`,
  outer: `<iframe src="${away("embedded")}" style="width:450px;height:100px"></iframe><p>${"Words. ".repeat(20)}</p>`,
  shutouter: `<iframe src="${away("shut")}" style="width:450px;height:300px"></iframe><p>${"Words. ".repeat(20)}</p>`,
  shutframe: `<div id=h></div><script>h.attachShadow({mode:"closed"}).innerHTML='<iframe src="${away("embedded")}" style="width:450px;height:100px"></iframe>'</script><p>${"Words. ".repeat(20)}</p>`,
  moving: `<style>@keyframes m{to{transform:translateY(500px)}} input{animation:m .2s linear infinite alternate}</style><input ${RED}><p>${"Words. ".repeat(20)}</p>`,
  sliding: `<style>@keyframes s{from{transform:translateY(400px)}} input{animation:s .3s}</style><input ${RED}><p>${"Words. ".repeat(20)}</p>`,
  hopping: `<style>@keyframes h{25%{transform:translateY(150px)}50%{transform:translateY(300px)}75%{transform:translateY(450px)}} input{animation:h .045s step-end infinite}</style><input ${RED}><p>${"Words. ".repeat(20)}</p>`,
  nudged: `<input ${RED} style="position:relative"><p>${"Words. ".repeat(20)}</p><script>let n = 0; (function nudge() { document.querySelector("input").style.top = (n++ % 4) * 120 + "px"; requestAnimationFrame(nudge); })()</script>`,
  rolling: `<div style="height:600px"></div><input ${RED}><div style="height:900px"></div><p>${"Words. ".repeat(20)}</p><script>let y = 0; (function roll() { scrollTo(0, (y = (y + 37) % 600)); requestAnimationFrame(roll); })()</script>`,
});

const windows = process.platform === "win32"; // its programs need more of the environment, and find the bridge in the registry
const userHome = windows ? homedir() : home; // Edge does not start with a profile folder that is not the real one
const env = { ...(windows ? process.env : { PATH: process.env.PATH }), HOME: home, XDG_DATA_HOME: join(home, "data"), XDG_CONFIG_HOME: join(home, ".config"), FALLINGFAST_PORT: String(freePort), FALLINGFAST_FAKE_SCRIPT_FILE: scriptFile, ...Object.fromEntries(["DISPLAY", "XAUTHORITY"].filter((k) => process.env[k]).map((k) => [k, process.env[k]])) };
mkdirSync(join(home, ".config/chromium"), { recursive: true });
execFileSync(python, ["-m", "fallingfast", "browser", "install"], { env });
if (!windows) cpSync(join(home, ".config/chromium/NativeMessagingHosts"), join(profile, "NativeMessagingHosts"), { recursive: true });
writeFileSync(scriptFile, 'done "nothing"\n');
// BENCH=file.json: a stand-in model behind a real endpoint. It replies from the script after
// BENCH_MS (the measured median to a first token, BENCHMARKS.md) and counts what the brain sent.
const calls = [], replies = [];
if (process.env.BENCH) {
  const model = createServer((q, r) => {
    let body = "";
    q.on("data", (d) => (body += d)).on("end", () => {
      const parts = JSON.parse(body).messages.flatMap((m) => (typeof m.content === "string" ? [{ type: "text", text: m.content }] : m.content));
      calls.push({ chars: parts.reduce((n, p) => n + (p.text?.length || 0), 0), pictures: parts.filter((p) => p.type !== "text").length });
      setTimeout(() => { r.setHeader("content-type", "text/event-stream"); r.end(`data: ${JSON.stringify({ choices: [{ delta: { content: replies.shift() ?? 'done "nothing left to say"' } }] })}\n\ndata: [DONE]\n\n`); }, Number(process.env.BENCH_MS || 1200));
    });
  }).listen(0, "127.0.0.1");
  await new Promise((r) => model.once("listening", r));
  env.FALLINGFAST_OPENAI_COMPATIBLE_BASE_URL = `http://127.0.0.1:${model.address().port}/v1`;
}
const owner = randomBytes(32).toString("hex"); // the tray hands the brain it starts such a token
const startBrain = (model = process.env.BENCH ? "openai-compatible:stand-in" : "fake:test", more = {}) => spawn(python, ["-m", "fallingfast", "serve", "--port", String(freePort), "--provider", model, "--decider", "local", "--runs-dir", runs], { env: { ...env, ...more, FALLINGFAST_OWNER_TOKEN: owner }, stdio: ["ignore", "ignore", "pipe"] });
let brain = startBrain();
let brainLog = "";
brain.stderr.on("data", (d) => (brainLog += d));

const ext = join(root, "src/fallingfast/browser/extension");
const headless = process.env.HEADED !== "1";
const ctx = await chromium.launchPersistentContext(profile, { ...(process.env.BROWSER ? { executablePath: process.env.BROWSER } : { channel: "chromium" }), headless, env, viewport: null, colorScheme: "light", args: [`--disable-extensions-except=${ext}`, `--load-extension=${ext}`, process.env.PICTURE || process.env.STORE ? "--window-size=1500,1100" : "--window-size=1200,900", ...(process.env.BROWSER ? ["--headless=new", "--no-first-run"].slice(headless ? 0 : 1) : [])], ignoreDefaultArgs: process.env.BROWSER ? ["--disable-extensions", "--headless"] : [] });
ctx.on("dialog", () => {}); // left open: without this Playwright answers them itself
const worker = ctx.serviceWorkers()[0] || (await ctx.waitForEvent("serviceworker"));
const id = new URL(worker.url()).host;
let you = ctx.pages()[0];
await you.goto(at("yours"));
const panel = await ctx.newPage();
await panel.goto(`chrome-extension://${id}/panel.html`);
await you.bringToFront();

const until = async (what, f, ms = 15000) => {
  for (const end = Date.now() + ms; Date.now() < end; await new Promise((r) => setTimeout(r, 40))) { const v = await f(); if (v) return v; }
  throw new Error(`timed out: ${what}\nlog: ${JSON.stringify((await said()).slice(-14))}\nbrain: ${brainLog.slice(-1500)}`);
};
const said = () => panel.evaluate(() => [...document.querySelectorAll("#log p")].map((p) => `${p.className}: ${p.textContent}`));
const page = (name) => until(`a tab on ${name}`, () => ctx.pages().find((p) => p.url().startsWith(at(name))));
const frontTab = () => worker.evaluate(async () => (await chrome.tabs.query({ active: true, currentWindow: true }))[0]?.url);
// Every log line in the order it was found: each helper logs to a file of its own, so what is new
// since the last call goes at the end, whichever file it is in.
const lines = [], readTo = {};
const logged = () => {
  for (const f of existsSync(runs) ? readdirSync(runs) : []) {
    const whole = readFileSync(join(runs, f), "utf8").split("\n").slice(0, -1);
    lines.push(...whole.slice(readTo[f] || 0).filter(Boolean).map((l) => JSON.parse(l)));
    readTo[f] = whole.length;
  }
  return [...lines];
};
// Before you agree nothing is read and nothing starts, whatever asks.
await until("ready to agree", () => panel.evaluate(() => document.querySelector("#go").textContent === "Agree and start" && !document.querySelector("#go").disabled && !document.querySelector("#agree").hidden));
if (process.env.SHOTS) await panel.screenshot({ path: join(process.env.SHOTS, "agree.png") });
await panel.evaluate(async () => {
  const port = chrome.runtime.connect({ name: "panel" }); // past the buttons
  const tab = (await chrome.tabs.query({})).find((t) => t.url.startsWith("http://127.0.0.1"));
  port.postMessage({ do: "use", tab: tab.id });
  port.postMessage({ do: "ask", text: "too early" });
  await new Promise((r) => setTimeout(r, 400));
  port.disconnect();
});
assert.deepEqual(await panel.evaluate(() => [document.querySelectorAll("#tabs li").length, document.querySelectorAll("#log p").length]), [0, 0]);
await panel.evaluate(() => document.querySelector("#agreed").click());
await until("agreed", () => worker.evaluate(async () => (await chrome.storage.local.get("agreed")).agreed === true));
async function start(turns, text = "do it") {
  writeFileSync(scriptFile, turns.join("\n---\n") + "\n");
  replies.splice(0, Infinity, ...turns);
  await until("ready", () => panel.evaluate(() => document.querySelector("#go").textContent === "Start" && !document.querySelector("#go").disabled));
  await panel.evaluate((t) => { document.querySelector("#text").value = t; document.querySelector("#composer").requestSubmit(); }, text);
  await until("started", () => panel.evaluate(() => document.querySelector("#go").textContent === "Stop"));
}
const finished = (ms = 25000) => until("finished", () => panel.evaluate(() => document.querySelector("#go").textContent === "Start"), ms);
const clear = async () => { await panel.evaluate(() => document.querySelector("#close").click()); await until("tabs closed", () => ctx.pages().length === 2); };
const answer = async (yes) => { await until("a question", () => panel.evaluate(() => !document.querySelector("#ask").hidden)); const text = await panel.evaluate(() => document.querySelector("#ask p").textContent); await panel.evaluate((y) => document.querySelector(y ? "#yes" : "#no").click(), yes); return text; };

// The panel's picture is grey where a field only the user may fill is.
const blackAt = async (x, y) => {
  const rgb = await panel.evaluate(async ([x, y]) => {
    const img = document.querySelector("#preview img");
    await img.decode();
    const c = new OffscreenCanvas(img.naturalWidth, img.naturalHeight).getContext("2d");
    c.drawImage(img, 0, 0);
    return [...c.getImageData(x, y, 1, 1).data.slice(0, 3)];
  }, [x, y]);
  assert.ok(rgb.every((v) => Math.abs(v - 119) < 8), `not blacked out: ${rgb}`);
};
// Every picture the panel is shown from now on, and how much red the reddest one has.
const watchPictures = () => panel.evaluate(() => {
  window.seen = new Set();
  window.watcher?.disconnect();
  (window.watcher = new MutationObserver(() => { const src = document.querySelector("#preview img")?.src; if (src) window.seen.add(src); })).observe(document.querySelector("#preview"), { subtree: true, childList: true, attributes: true });
});
const reddest = () => panel.evaluate(async () => {
  const out = { pictures: window.seen.size, red: 0 };
  for (const src of window.seen) {
    const img = new Image();
    img.src = src;
    await img.decode();
    const c = new OffscreenCanvas(img.naturalWidth, img.naturalHeight).getContext("2d");
    c.drawImage(img, 0, 0);
    const d = c.getImageData(0, 0, img.naturalWidth, img.naturalHeight).data;
    let n = 0;
    for (let i = 0; i < d.length; i += 4) if (d[i] > 180 && d[i + 1] < 90 && d[i + 2] < 90) n++;
    out.red = Math.max(out.red, n);
  }
  return out;
});
async function noRed(name, turns = 4, least = 2) {
  await watchPictures();
  await start([`open "${at(name)}"`, ...Array(turns).fill("wait 150"), 'done "seen"']);
  await finished();
  const { pictures, red } = await reddest();
  assert.ok(pictures >= least, `${pictures} pictures were taken`);
  assert.ok(red < 40, `${name}: ${red} red pixels of a secret field in a picture`);
}
const handOver = async (name) => {
  await panel.evaluate(() => (document.querySelector("#mine").open = true));
  const box = await until("your tab in the list", () => panel.$(`#mine li:has-text("${name}") input`));
  await box.evaluate((b) => b.click());
  await until("handed over", () => panel.evaluate((n) => document.querySelector("#tabs ul").textContent.includes(n), name));
};

const tests = {
  async "leaves a tab you open from a handed one to you"() {
    await you.goto(at("mine"));
    await handOver("mine");
    const before = logged().length;
    await start(["wait 2500", 'done "waited"']);
    await until("at work", () => logged().slice(before).some((e) => "context" in e));
    const [opened] = await Promise.all([ctx.waitForEvent("page"), you.click("a", { modifiers: ["Control"] })]);
    await finished();
    const tabs = await panel.evaluate(() => [...document.querySelectorAll("#tabs .name")].map((b) => b.textContent));
    await opened.close();
    // The one it presses there itself is its own still.
    await start(["press #1", 'done "opened"']);
    await finished();
    const names = () => panel.evaluate(() => [...document.querySelectorAll("#tabs .name")].map((b) => b.textContent));
    await until("its title, once the page has loaded", async () => (await names()).includes("prices"));
    const after = await names();
    await clear();
    await panel.evaluate(() => [...document.querySelectorAll("#tabs button")].find((b) => b.textContent === "Take back")?.click());
    await you.goto(at("yours"));
    assert.deepEqual([tabs, after], [["mine"], ["mine", "prices"]]);
  },
  async "hides a secret field that moves while the picture is taken"() { await noRed("moving", 4, 0); },
  // It is often where it was before by the time the picture is there, which shows it elsewhere.
  async "hides a secret field that jumps away and back while the picture is taken"() { await noRed("hopping", 20, 0); },
  async "hides a secret field a script moves while the picture is taken"() { await noRed("nudged", 12, 0); },
  async "shows the page once a secret field has slid into place"() { await noRed("sliding", 4, 1); },
  async "hides a secret field on a page that scrolls while the picture is taken"() { await noRed("rolling"); },
  async "hides a secret field in a closed shadow root"() { await noRed("shut", 1); },
  async "hides a secret field in a frame of another site"() { await noRed("outer", 1); },
  async "hides a secret field in a closed shadow root in a frame of another site"() { await noRed("shutouter", 1); },
  async "hides a secret frame of another site inside a closed shadow root"() { await noRed("shutframe", 1); },
  async "types nothing into a secret field in a closed shadow root"() {
    await start([`open "${at("shut")}"`, 'press tab\ntype "oops"', 'done "tried"']);
    await finished();
    assert.match(JSON.stringify(logged().filter((e) => e.context).slice(-1)), /secure_field|only the user/);
  },
  async "asks before an icon button, however it is named"() {
    for (const n of [1, 2, 3, 4]) {
      await start([`open "${at("iconed")}"`, `press #${n}`, 'done "tried"']);
      assert.match(await answer(false), /Delete/, `button ${n}`);
      await finished();
      assert.equal(await ctx.pages().at(-1).textContent("#out"), "", `button ${n}`);
    }
    // A name that was right stays as it was.
    assert.match(logged().filter((e) => "context" in e).at(-1).context, /#5 button "Reply"(?! *\()/);
  },
  async "answers a box a page shows while it loads"() {
    await start([`open "${at("greets")}"`, "press #1", 'done "greeted"']);
    await finished();
    assert.match((await said()).at(-1), /^done: greeted/);
  },
  async "does not hang on a tab of yours that shows a box, and works after it"() {
    await you.goto(at("draft"));
    await handOver("draft");
    const box = new Promise((r) => you.once("dialog", r));
    await you.evaluate(() => setTimeout(() => alert("Still there?"), 0));
    const dialog = await box;
    // Its first look waits for the page in vain, so the task starts late and is over at once.
    writeFileSync(scriptFile, 'say "Please close the box."\n');
    await panel.evaluate(() => { document.querySelector("#text").value = "look at this"; document.querySelector("#composer").requestSubmit(); });
    await until("answered", async () => (await said()).some((l) => l.startsWith("done: Please close the box")), 25000);
    assert.ok((await said()).some((l) => /^error: The page in its tab does not answer/.test(l)));
    await dialog.accept();
    await start([`open "${at("prices")}"`, 'done "on again"']);
    await finished();
    assert.match((await said()).at(-1), /^done: on again/);
    await panel.evaluate(() => [...document.querySelectorAll("#tabs button")].find((b) => b.textContent === "Take back")?.click());
    await you.goto(at("yours"));
  },
  async "types nothing into another tab when its own is closed"() {
    await you.goto(at("draft"));
    await handOver("draft");
    for (const handedCloses of [false, true]) {
      // Its own tab goes while a handed one is left, then the handed one while its own is left.
      await start([`open "${at("form")}"`, handedCloses ? "focus #5" : "focus #1", 'wait 2500\ntype "meant for the tab that went"\npress return', 'done "gone"']);
      await until("waiting", async () => (await said()).some((l) => l.startsWith(handedCloses ? "step: focus #5" : "step: focus #1")));
      const spare = handedCloses ? await ctx.newPage() : null;
      if (handedCloses) await you.close();
      else await (await page("form")).close();
      await finished();
      if (handedCloses) { assert.equal(await (await page("form")).inputValue("#a"), ""); you = spare; await you.goto(at("yours")); }
      else assert.equal(await you.inputValue("textarea"), "");
    }
  },
  async "gives your window back from one a page opens"() {
    // Headless keeps every window "focused", so what it asks the browser for is what can be seen.
    const yours = await worker.evaluate(async () => {
      const update = chrome.windows.update.bind(chrome.windows);
      globalThis.fronted = [];
      chrome.windows.update = (id, o) => (o.focused && fronted.push(id), update(id, o));
      return (await chrome.windows.getLastFocused()).id;
    });
    await start([`open "${at("sized")}"`, "press #1", "wait 500", 'done "opened"']);
    await finished();
    await page("map");
    assert.deepEqual(await worker.evaluate(() => fronted), [yours]);
  },
  async "says so and works on after the browser restarts the extension mid-task"() {
    await start([`open "${at("form")}"`, 'wait 4000\ntype #1 "Ada"', 'done "first"']);
    await until("waiting", async () => (await said()).at(-1) === "step: wait 4000"); // its tab is open
    const cdp = await ctx.newCDPSession(you);
    await cdp.send("ServiceWorker.enable");
    await cdp.send("ServiceWorker.stopAllWorkers");
    await cdp.detach();
    // The panel loads itself again as its connection drops.
    await until("told", () => said().then((l) => l.some((x) => /^error: The browser restarted the extension/.test(x)), () => false));
    await start(['type #1 "Grace"\nwait 500', 'done "second"']);
    await finished();
    assert.equal(await (await page("form")).inputValue("#a"), "Grace");
  },
  async "says so and works on after Falling Fast restarts mid-task"() {
    await start([`open "${at("form")}"`, 'wait 4000\ntype #1 "Ada"', 'done "first"']);
    await until("waiting", async () => (await said()).at(-1) === "step: wait 4000"); // its tab is open
    const gone = new Promise((r) => brain.once("exit", r));
    brain.kill("SIGKILL");
    await gone;
    await finished();
    assert.equal((await said()).at(-1), "error: Falling Fast closed, so the task stopped.");
    brain = startBrain();
    brain.stderr.on("data", (d) => (brainLog += d));
    await start(['type #1 "Grace"\nwait 500', 'done "second"']);
    await finished();
    assert.equal(await (await page("form")).inputValue("#a"), "Grace");
  },
  async "works in a tab behind yours while you type"() {
    await you.focus("#notes");
    await start([`open "${at("form")}"`, 'type #1 "Ada Lovelace"\ntype #2 "Paris"\ntype #3 "Large"\npress #4', 'done "greeted"']);
    for (let i = 0; i < 25; i++) { await you.keyboard.type("me "); await new Promise((r) => setTimeout(r, 30)); }
    await finished();
    assert.equal(await (await page("form")).textContent("#out"), "Hello Ada Lovelace of Paris, Large");
    assert.equal(await you.inputValue("#notes"), "me ".repeat(25));
    assert.equal(await frontTab(), at("yours"));
    assert.match((await said()).at(-1), /^done: greeted/);
  },
  async "reads pages as text and sends no picture"() {
    const before = logged().length;
    await start([`open "${at("prices")}"`, 'note "South is 9"\ndone "South is cheapest at 9"']);
    await finished();
    const turns = logged().slice(before).filter((e) => e.event === "turn" || e.type === "turn" || e.kind === "turn");
    assert.ok(turns.length >= 2, "two turns logged");
    assert.deepEqual([...new Set(turns.map((t) => t.picture))], [false]);
    assert.match(turns.at(-1).context, /South \| 9/);
  },
  async "sends a picture when the text says too little, and clicks in it"() {
    const before = logged().length;
    await start([`open "${at("map")}"`, "click 400 300", 'done "clicked"']);
    await finished();
    assert.match(await (await page("map")).title(), /^hit (39\d|40\d) (29\d|30\d)$/);
    assert.equal(logged().slice(before).filter((e) => "picture" in e).at(-1).picture, true);
  },
  async "keeps a tab the page opens behind yours, and works on in it"() {
    await start([`open "${at("popup")}"`, "press #1", 'done "opened"']);
    await finished();
    await page("prices");
    assert.equal(await frontTab(), at("yours"));
    await until("its tab by name", () => panel.evaluate(() => /prices/.test(document.querySelector("#tabs li.current").textContent)));
    await start([`open "${at("popup")}"`, "press #2", 'done "opened"']); // by script: the browser brings it forward itself
    await finished();
    await page("map");
    await until("yours in front again", async () => (await frontTab()) === at("yours"), 3000);
  },
  async "knows a tab by the name it got while it was taken in"() {
    // The page that opened it is slow to look up: the new one is named meanwhile.
    await worker.evaluate(() => {
      const get = chrome.tabs.get;
      globalThis.quick = () => { chrome.tabs.get = get; };
      chrome.tabs.get = async (id) => { const tab = await get.call(chrome.tabs, id); if (/popup/.test(tab.url)) await new Promise((r) => setTimeout(r, 1000)); return tab; };
    });
    try {
      await start([`open "${at("popup")}"`, "press #1", 'done "opened"']);
      await finished();
      await until("its tab by name", () => panel.evaluate(() => /prices/.test(document.querySelector("#tabs li.current").textContent)), 5000);
    } finally {
      await worker.evaluate(() => globalThis.quick());
    }
  },
  async "finds words on a long page, place by place"() {
    const before = logged().length;
    await start([`open "${at("handbook")}"`, 'find "opening hours"', 'find "opening hours"', "press #1", 'find "closing time"', 'done "Monday to Friday, nine to five"']);
    await finished();
    assert.equal(await (await page("handbook")).title(), "booked"); // the control beside the second place
    const seen = logged().slice(before).filter((e) => "context" in e).map((e) => e.context);
    assert.match(seen[2], /place 1 of 2; the same line again goes to the next/);
    assert.doesNotMatch(seen[2], /nine to five/);
    assert.match(seen[3], /place 2 of 2/);
    assert.match(seen[3], /nine to five/);
    assert.match(seen[5], /those words are not here/);
    assert.match((await said()).at(-1), /^done: /);
  },
  async "fills date, time, colour and slider fields, and says when one does not take it"() {
    const before = logged().length;
    await start([`open "${at("pickers")}"`, 'type #1 "2027-05-05"\ntype #2 "2:30 PM"\ntype #3 "2027-05"\ntype #4 "2027-W18"', 'type #5 "#FF8800"\ntype #6 "7"', 'done "filled"']);
    await finished();
    const p = await page("pickers");
    assert.deepEqual(await p.evaluate(() => [...document.querySelectorAll("input")].map((e) => e.value)), ["2027-05-05", "14:30", "2027-05", "2027-W18", "#ff8800", "7"]);
    assert.equal(await p.textContent("#out"), "dtmwcr");
    // A date as the field shows it, only where day and month cannot be swapped.
    await start([`open "${at("pickers")}"`, 'type #1 "25/12/2027"', 'done "filled"']);
    await finished();
    assert.equal(await ctx.pages().at(-1).inputValue("#d"), "2027-12-25");
    for (const line of ['type #1 "03/04/2027"', 'type #6 "70"', 'type #5 "orange"', 'press #1\ntype "next Tuesday"']) {
      await start([`open "${at("pickers")}"`, line, 'done "tried"']);
      await finished();
      const q = ctx.pages().at(-1);
      assert.deepEqual(await q.evaluate(() => [d.value, r.value, c.value]), ["", "5", "#000000"], line);
    }
    assert.match(logged().slice(before).filter((e) => "context" in e).at(-1).context, /value_not_accepted/);
  },
  async "reads the page again after a wait"() {
    const before = logged().length;
    await start([`open "${at("later")}"`, "wait 1200", 'done "waited"']);
    await finished();
    const seen = logged().slice(before).filter((e) => "context" in e).map((e) => e.context);
    assert.match(seen[2], /button "Arrived row"/);
  },
  async "goes between its tabs"() {
    await start([`open "${at("prices")}"`, `open "${at("form")}"`, "focus #5", 'done "back"']);
    await finished();
    await until("its tab by name", () => panel.evaluate(() => /prices/.test(document.querySelector("#tabs li.current").textContent)));
  },
  async "opens many pages in a few tabs"() {
    const pages = ["form", "prices", "yours", "authors", "date", "long", "reports", "draft"];
    await start([...pages.map((p) => `open "${at(p)}"`), 'done "seen them"']);
    await finished();
    const open = ctx.pages().map((p) => p.url()).filter((u) => u.startsWith(at("")));
    assert.ok(open.length <= 6 && open.includes(at("draft")), open.join(" "));
  },
  async "never reads or fills a password"() {
    const before = logged().length;
    await start([`open "${at("members")}"`, "press #1\npress tab\ntype \"secret\"", 'say "Please sign in yourself."']);
    await finished();
    assert.equal(await (await page("members")).inputValue("#pw"), "hunter2");
    const sent = JSON.stringify(logged().slice(before));
    assert.doesNotMatch(sent, /hunter2/);
    assert.match(sent, /only the user may fill this field/);
  },
  async "asks before a page's own delete box, and No means no"() {
    await start([`open "${at("box")}"`, "press #1", "press #1", 'done "tidied"']);
    const q = await answer(false);
    assert.match(q, /Delete every report/);
    await finished();
    assert.notEqual(await (await page("box")).textContent("#out", { timeout: 3000 }).catch(() => ""), "deleted");
  },
  async "keeps words apart, and says which of several links is out of view"() {
    const before = logged().length;
    await start([`open "${at("authors")}"`, 'done "read"']);
    await finished();
    const seen = logged().slice(before).filter((e) => "context" in e).map((e) => e.context)[1];
    assert.match(seen, /1,686 ft/);
    assert.match(seen, /December 16, 1775 in Bath/);
    assert.match(seen, /by Ann #1\n/);
    assert.match(seen, /by Ben \(about\) \(out of view: scroll to press it\)/);
    assert.match(seen, /Contact us\n/, "one of its kind is not marked");
  },
  async "reads the column beside an article that is longer than what is sent"() {
    const before = logged().length;
    await start([`open "${at("column")}"`, 'done "read"']);
    await finished();
    const seen = logged().slice(before).filter((e) => "context" in e).map((e) => e.context)[1];
    assert.match(seen, /Released: Jan 17/);
    assert.match(seen, /The article begins/);
    assert.match(seen, /cut here: scroll for more/);
    assert.doesNotMatch(seen, /The article ends/);
  },
  async "scrolls, and reads what comes into view"() {
    await start([`open "${at("long")}"`, "scroll 300 300 0 5000", "press #1", 'done "found"']);
    await finished();
    assert.equal(await (await page("long")).title(), "found");
  },
  async "keeps what worked, and repeats it with other words and no model"() {
    const greet = (name) => `show the greeting for ${name} of Paris please`;
    const turns = [`open "${at("form")}"`, 'type #1 "Ada"\ntype #2 "Paris"\npress #4', 'done "Greeted"'];
    await start(turns, greet("Ada"));
    await finished();
    await until("the offer", () => panel.evaluate(() => !document.querySelector("#keep").hidden));
    assert.deepEqual(await panel.evaluate(() => [...document.querySelectorAll("#keep li")].map((l) => l.textContent)), [`Open ${new URL(at("form")).host}/form`, 'Type "Ada" into "Name"', 'Type "Paris" into "City"', 'Press "Show greeting"']);
    await panel.evaluate(() => document.querySelector("#keepYes").click());
    await until("kept", () => panel.evaluate(() => document.querySelectorAll("#learned li.one").length === 1));
    await clear();
    const before = logged().filter((e) => e.type === "turn").length;
    await start(['done "the model was asked"'], greet("Grace"));
    await finished();
    assert.equal(await (await page("form")).textContent("#out"), "Hello Grace of Paris, Small");
    assert.match((await said()).at(-1), /Replayed\. No model used/);
    assert.equal(logged().filter((e) => e.type === "turn").length, before);
    await until("counted", () => panel.evaluate(() => /used 1 time/.test(document.querySelector("#learned li.one").textContent)));
    await clear();
    // The button has another name now: the model goes on from there, and its steps are kept instead.
    const was = PAGES.form;
    PAGES.form = was.replace("Show greeting", "Greet");
    await start(["press #4", 'done "Greeted"'], greet("Ada"));
    await finished();
    PAGES.form = was;
    assert.equal(await (await page("form")).textContent("#out"), "Hello Ada of Paris, Small");
    assert.match((await said()).at(-1), /after 3 of 4 steps, so the model took over/);
    assert.match(await panel.evaluate(() => document.querySelector("#learned li.one ol").textContent), /Press "Greet"/);
    if (shots) { await panel.evaluate(() => (document.querySelector("#learned").open = true)); await panel.setViewportSize({ width: 380, height: 860 }); await panel.screenshot({ path: join(shots, "learned-list.png") }); }
    await panel.evaluate(() => [...document.querySelectorAll("#learned li.one button")].at(-1).click());
    await until("forgotten", () => panel.evaluate(() => !document.querySelector("#learned li.one")));
  },
  async "does not repeat a press when the page has two by that name"() {
    PAGES.shop = `<button onclick="out.textContent='one'">Pick</button><p id=out></p><p>${"Words. ".repeat(20)}</p>`;
    await start([`open "${at("shop")}"`, "press #1", 'done "Picked"'], "get me the thing again");
    await finished();
    await until("the offer", () => panel.evaluate(() => !document.querySelector("#keep").hidden));
    if (shots) { await panel.setViewportSize({ width: 380, height: 860 }); await panel.screenshot({ path: join(shots, "keep-card.png") }); }
    await panel.evaluate(() => document.querySelector("#keepYes").click());
    await clear();
    PAGES.shop += `<div style="height:3000px"></div><button>Pick</button>`; // far below, out of sight
    await start(['say "There are two of them now."'], "get me the thing again");
    await finished();
    assert.equal(await (await page("shop")).textContent("#out"), "");
    await panel.evaluate(() => [...document.querySelectorAll("#learned li.one button")].forEach((b) => b.click()));
  },
  async "keeps what works without asking, once you say so"() {
    await until("the list", () => panel.evaluate(() => !document.querySelector("#learned").hidden));
    await panel.evaluate(() => document.querySelector("#auto").click());
    await until("on", () => panel.evaluate(() => document.querySelector("#auto").checked));
    await start([`open "${at("form")}"`, "press #4", 'done "Greeted"'], "greet nobody in particular");
    await finished();
    await until("learned", () => panel.evaluate(() => document.querySelectorAll("#learned li.one").length === 1));
    assert.match(await panel.evaluate(() => document.querySelector("#keep h2").textContent), /^Learned\. /);
    if (shots) { await panel.setViewportSize({ width: 380, height: 860 }); await panel.screenshot({ path: join(shots, "auto.png") }); }
    await panel.evaluate(() => document.querySelector("#keepNo").click());
    await until("forgotten", () => panel.evaluate(() => !document.querySelector("#learned li.one")));
    await panel.evaluate(() => document.querySelector("#auto").click());
    await until("off", () => panel.evaluate(() => !document.querySelector("#auto").checked));
  },
  async "stays connected when an answer is longer than a browser takes in one message"() {
    // Past 1 MB from the bridge the browser closes it: here a long list of learned requests.
    const file = join(userHome, ".fallingfast/learned.json"), was = existsSync(file) ? readFileSync(file) : null;
    const request = "word ".repeat(100).trim(), step = { action: "type", role: "AXTextField", label: "Name", words: [0, 100] };
    mkdirSync(join(file, ".."), { recursive: true });
    writeFileSync(file, JSON.stringify({ version: 1, on: true, learned: Array.from({ length: 200 }, (_, i) => ({ id: `big${i}`, request, where: "here", steps: Array(20).fill(step), kept: Date.now() / 1000 })) }));
    try {
      await panel.evaluate(() => document.querySelector("#auto").click()); // asks for the list
      await until("the long list", () => panel.evaluate(() => document.querySelectorAll("#learned li.one").length === 200), 8000);
      assert.equal(await panel.evaluate(() => document.querySelector("#status").textContent), "Ready");
    } finally {
      if (was) writeFileSync(file, was);
      else rmSync(file);
      await panel.evaluate(() => document.querySelector("#learning").click());
      await panel.evaluate(() => document.querySelector("#learning").click());
      await until("the short list again", () => panel.evaluate(() => document.querySelectorAll("#learned li.one").length < 200));
    }
  },
  async "does two tasks at once, each in its own tabs"() {
    PAGES.tidy = `<button onclick="out.textContent='deleted'">Delete everything</button><p id=out></p><p>${"Words. ".repeat(20)}</p>`;
    const pick = (i) => panel.evaluate((i) => document.querySelectorAll("#helpers .pick")[i].click(), i);
    const kinds = () => panel.evaluate(() => [...document.querySelectorAll("#helpers .pick")].map((b) => b.className.split(" ")[0]).join());
    const tabs = () => panel.evaluate(() => [...document.querySelectorAll("#tabs .name")].map((b) => b.textContent).join());
    await start([`open "${at("form")}"`, 'wait 2500\ntype #1 "Ada"\npress #4', 'done "Greeted"'], "greet her");
    await page("form");
    await panel.evaluate(() => document.querySelector("#add").click());
    await start([`open "${at("tidy")}"`, "press #1", 'done "Gone"'], "clear the list");
    // (The second may ask at once: it has one page to load and one button to press.)
    // One asks and waits. The other works on, and its answer is not this question's.
    await until("a question", async () => (await kinds()) === "busy,ask");
    await pick(0);
    await until("the first again", async () => (await tabs()) === "form");
    assert.ok(await panel.evaluate(() => document.querySelector("#ask").hidden));
    await finished();
    assert.equal(await (await page("form")).textContent("#out"), "Hello Ada of , Small");
    assert.equal(await kinds(), "ready,ask");
    await pick(1);
    await answer(true);
    await finished();
    assert.equal(await (await page("tidy")).textContent("#out"), "deleted");
    await until("its tab by name", async () => (await tabs()) === "tidy");
    assert.match((await said()).join(), /^you: clear the list/);
    assert.equal(await frontTab(), at("yours"));
    // A tab one works in is not offered to the other.
    await panel.evaluate(() => (document.querySelector("#mine").open = true));
    await until("your tabs", () => panel.$(`#mine li:has-text("yours")`));
    assert.equal(await panel.$(`#mine li:has-text("form")`), null);
    await panel.evaluate(() => document.querySelectorAll("#helpers .end")[1].click());
    await until("closed with its tab", async () => (await tabs()) === "form" && !ctx.pages().some((p) => p.url() === at("tidy")));
    assert.ok(await panel.evaluate(() => document.querySelector("#helpers").hidden));
  },
  async "does a long list in three tabs, each item once, and closes the extra two"() {
    const total = 30; // long enough that the third tab still finds work when a machine is slow to open it
    // What is done is kept in the browser, as a site keeps it for everyone signed in.
    PAGES.letters = `<h1>Letters</h1><table id=t></table><script>for (let k = 1; k <= ${total}; k++) t.insertAdjacentHTML("beforeend", "<tr><td><a href='letter?k=" + k + "'>Letter " + k + "</a></td><td>" + (localStorage["l" + k] ? "read" : "new") + "</td></tr>")</script>`;
    PAGES.letter = `<h1 id=h></h1><button id=b>Mark as read</button><p>${"Words. ".repeat(8)}</p><script>const k = new URL(location).searchParams.get("k"); h.textContent = "Letter " + k; b.onclick = () => { localStorage["l" + k] = +(localStorage["l" + k] || 0) + 1; location = "letters"; }</script>`;
    // A model that reads its prompt: only so can one script answer three tabs.
    const reads = (text) => {
      const where = text.match(/^Page: ".*" (\S+)$/m)?.[1] ?? "";
      if (where.includes("letter?")) return 'press #1';
      if (!where.includes("letters")) return `open "${at("letters")}"`;
      const done = text.match(/Finished items \(\d+\)[^\n]*/)?.[0] ?? "";
      const rows = [...text.matchAll(/^(?:#(\d+)|Letter (\d+)) \| (new|read)/gm)].map((m) => [Number(m[1] || m[2]), m[3]]);
      const mine = text.match(/(?:First|You opened) Letter (\d+)/)?.[1] ?? (text.includes("Yours:") ? null : rows.filter(([, is]) => is === "read").at(-1)?.[0]);
      const said = mine && !new RegExp(`Letter ${mine}\\b`).test(done.replace(/Letter (\d+) to (\d+)/g, (_, a, b) => Array.from({ length: b - a + 1 }, (_, i) => `Letter ${Number(a) + i}`).join())) ? `item "Letter ${mine}" done\n` : "";
      const yours = text.match(/(?:Now|Then) open Letter (\d+)/)?.[1], next = yours ?? (text.includes("nothing is left for you") ? null : rows.find(([, is]) => is === "new")?.[0]);
      // A row out of view has no number to press: it is opened by its address.
      const go = new RegExp(`^#${next} \\| `, "m").test(text) ? `press #${next}` : `open "${at("letter")}?k=${next}"`;
      return said + (next ? go : text.includes("nothing is left for you") ? "" : 'done "All read"');
    };
    // Each helper has one tab that begins at the list and goes on to a letter. A letter
    // whose row is out of view is opened by its address, in a tab that begins there.
    const began = new Map(), helped = new Set();
    const watch = (p) => p.on("framenavigated", (f) => {
      if (!f.url().includes("/letter")) return;
      if (!began.has(p)) began.set(p, f.url());
      if (began.get(p) === at("letters") && f.url().includes("/letter?")) helped.add(p);
    });
    ctx.pages().forEach(watch);
    ctx.on("page", watch);
    const model = createServer((q, r) => {
      let body = "";
      q.on("data", (d) => (body += d)).on("end", async () => {
        if (!body) return r.end("{}");
        const m = JSON.parse(body).messages.at(-1).content;
        await new Promise((done) => setTimeout(done, 150));
        r.setHeader("content-type", "text/event-stream");
        r.end(`data: ${JSON.stringify({ choices: [{ delta: { content: reads(typeof m === "string" ? m : m.map((p) => p.text ?? "").join("\n")) + "\n" } }] })}\n\ndata: [DONE]\n\n`);
      });
    }).listen(0, "127.0.0.1");
    await new Promise((r) => model.once("listening", r));
    const restart = async (...how) => {
      const gone = new Promise((r) => brain.once("exit", r));
      brain.kill("SIGKILL");
      await gone;
      // Or the request goes to the old one: on Windows the panel hears a little later that it is gone.
      await until("told", () => panel.evaluate(() => document.querySelector("#status").textContent !== "Ready"));
      brain = startBrain(...how);
      brain.stderr.on("data", (d) => (brainLog += d));
    };
    await restart("openai-compatible:reads", { FALLINGFAST_OPENAI_COMPATIBLE_BASE_URL: `http://127.0.0.1:${model.address().port}/v1`, FALLINGFAST_SHARE_LISTS: "on" });
    try {
      await start([], "mark every letter as read");
      await finished(60000);
      const list = await page("letters");
      assert.deepEqual(await list.evaluate((n) => Array.from({ length: n }, (_, i) => localStorage["l" + (i + 1)]), total), Array(total).fill("1"), "every letter once");
      assert.equal(helped.size, 3);
      assert.match((await said()).join("\n"), /3 tabs do it now[^]*30 items done/);
      // Yours, the panel, and what the first helper lists as its own.
      await until("the extra tabs closed", async () => ctx.pages().length === 2 + (await panel.evaluate(() => document.querySelectorAll("#tabs .name").length)));
      await until("their helpers gone", async () => await panel.evaluate(() => document.querySelector("#helpers").hidden));
      assert.equal(await frontTab(), at("yours"));
    } finally {
      ctx.off("page", watch);
      model.close();
      await restart();
    }
  },
  async "takes a task from another AI once you allow it, in tabs of its own"() {
    const mcp = (args) => new Promise((done) => execFile(python, ["-c", `
import asyncio, json, sys
from fallingfast.mcp import Bridge
op, args = json.loads(sys.argv[1])
try: print(json.dumps(asyncio.run(Bridge().call(op, **args))))
except ValueError as e: print(json.dumps({"error": str(e)}))`, JSON.stringify(args)], { env }, (e, out, err) => done(out ? JSON.parse(out) : { crashed: err })));
    const hand = (text, wait_s = 20) => mcp(["run_task", { text, place: "browser", wait_s }]);
    const script = (...turns) => writeFileSync(scriptFile, turns.join("\n---\n") + "\n");
    const pills = () => panel.evaluate(() => [...document.querySelectorAll("#helpers .pick")].map((b) => b.title));
    await start([`open "${at("form")}"`, 'done "mine"'], "my own request");
    await finished();
    assert.match((await hand("look at the reports")).error, /has not let other AIs/);
    await panel.evaluate(() => document.querySelector("#guests").click());
    const alarm = () => worker.evaluate(async () => !!(await chrome.alarms.get("ready")));
    await until("it looks for Falling Fast by itself", alarm);
    script(`open "${at("prices")}"`, 'done "South is cheapest"');
    const r = await hand("which one is cheapest?");
    assert.deepEqual([r.outcome, r.notes], ["completed", ["South is cheapest"]], JSON.stringify(r));
    await page("prices");
    assert.equal(await frontTab(), at("yours"));
    // Beside your own conversation, not in it, and nothing of yours is told.
    assert.deepEqual(await pills(), ["my own request (ready)", "which one is cheapest? (ready)"]);
    assert.ok(!(await said()).some((l) => l.startsWith("guest")));
    // It still asks you, not the other AI, and No means no.
    script(`open "${at("reports")}"`, "press #1", 'done "tried"');
    const wiped = hand("clear the reports");
    await until("a question there", async () => (await pills())[1]?.endsWith("(needs you)"));
    await panel.evaluate(() => document.querySelectorAll("#helpers .pick")[1].click());
    assert.match(await answer(false), /Delete everything/);
    assert.notEqual((await wiped).outcome, null);
    assert.equal(await (await page("reports")).textContent("#out"), "");
    assert.ok((await said()).includes("guest: clear the reports"));
    // Stop from the other AI ends its own task, not yours.
    script(`open "${at("prices")}"`, "wait 9000", 'done "late"');
    const { task_id } = await hand("wait there", 0);
    await until("both", async () => (await pills()).some((p) => p.endsWith("(working)")));
    await mcp(["stop", {}]);
    assert.equal((await mcp(["task_status", { id: task_id, wait_s: 5 }])).outcome, "stopped");
    await panel.evaluate(() => document.querySelector("#guests").click());
    assert.match((await hand("again")).error, /has not let other AIs/);
    assert.equal(await alarm(), true, "the tray may still hand it tasks");
    await panel.evaluate(() => document.querySelectorAll("#helpers .end")[1].click());
    await until("closed", async () => !(await pills())[1]);
  },
  async "runs nothing that was still to come after a stop"() {
    await start([`open "${at("map")}"`, "wait 1500\nclick 400 300"]);
    const map = await page("map");
    await new Promise((r) => setTimeout(r, 400));
    await panel.evaluate(() => document.querySelector("#composer").requestSubmit()); // Stop
    await finished();
    const t0 = Date.now();
    await start([`open "${at("form")}"`, 'done "next"'], "the next one");
    await finished();
    assert.ok(Date.now() - t0 < 1200, `the next one starts at once, not after the wait: ${Date.now() - t0} ms`);
    await new Promise((r) => setTimeout(r, 1500));
    assert.doesNotMatch(await map.title(), /^hit/);
  },
  async "changes course while it works, and never does what was to come"() {
    // By the request: each session logs to a file of its own, so the newest line need not be the last.
    const request = "greet Ada for the change test", turns = () => logged().filter((e) => e.context?.includes(request)).map((e) => e.context);
    const button = () => panel.evaluate(() => document.querySelector("#go").textContent);
    await start([`open "${at("form")}"`, 'wait 4000\ntype #1 "Ada"\npress #4', 'type #1 "Grace"\npress #4', 'done "greeted Grace"'], request);
    await until("the turn that waits", () => turns().length === 2);
    const words = "actually greet Grace";
    await panel.evaluate((t) => { const box = document.querySelector("#text"); box.value = t; box.dispatchEvent(new Event("input")); }, words);
    assert.equal(await button(), "Add");
    await panel.evaluate(() => document.querySelector("#composer").requestSubmit());
    await finished();
    assert.equal(await (await page("form")).textContent("#out"), "Hello Grace of , Small");
    assert.deepEqual(turns().map((t) => t.includes(words)), [false, false, true, true], "the next turn reads them");
    assert.deepEqual((await said()).filter((l) => /^(you|error)/.test(l)).slice(-2), [`you: ${request}`, `you: ${words}`]);
  },
  async "takes tasks from the tray, with its panel closed too"() {
    // The tray's side of a session in Browser mode, as clients/core sends it.
    const got = [], nonce = randomBytes(32).toString("hex");
    const tray = new WebSocket(`ws://127.0.0.1:${freePort}/v1/session`);
    const send = (type, data) => tray.send(JSON.stringify({ type, id: randomBytes(8).toString("hex"), ts: 1, data }));
    tray.onmessage = (m) => got.push(JSON.parse(m.data));
    await new Promise((r) => (tray.onopen = r));
    send("session.create", { client: "fallingfast-tray/0.1", modes: ["dry-run", "browser"], mode: "browser", owner_nonce: nonce, owner_proof: createHmac("sha256", owner).update("fallingfast owner app\n" + nonce).digest("hex") });
    const all = (type) => got.filter((e) => e.type === type).map((e) => e.data);
    const over = (n) => until(`task ${n} from the tray`, () => { const t = all("task.updated").filter((t) => t.state !== "active"); return new Set(t.map((x) => x.task_id)).size >= n && t.at(-1); });
    const askTray = (text, ...turns) => { writeFileSync(scriptFile, turns.join("\n---\n") + "\n"); send("input.text.append", { text }); };
    const pills = () => panel.evaluate(() => [...document.querySelectorAll("#helpers .pick")].map((b) => b.title));
    await until("a session", () => all("session.created").length);
    await start([`open "${at("form")}"`, 'done "mine"'], "my own request");
    await finished();
    askTray("which one is cheapest?", `open "${at("prices")}"`, 'done "South is cheapest"');
    const first = await over(1);
    assert.deepEqual([first.state, first.notes.at(-1)], ["done", "South is cheapest"]);
    assert.equal(await frontTab(), at("yours"));
    assert.deepEqual(await pills(), ["my own request (ready)", "which one is cheapest? (ready)"]);
    // A follow-up goes on in the same tabs; its question is answered in the tray.
    askTray("clear the reports", `open "${at("reports")}"`, "press #1", 'done "cleared"');
    const asked = await until("a question in the tray", () => all("confirm.request")[0]);
    assert.match(asked.summary, /Delete everything/);
    await until("the same one in the panel", async () => (await pills())[1]?.endsWith("(needs you)"));
    send("confirm.reply", { confirm_id: asked.confirm_id, approved: true });
    await over(2);
    assert.equal(await (await page("reports")).textContent("#out"), "deleted");
    assert.equal((await pills()).length, 2);
    assert.ok(!(await pills())[1].endsWith("(needs you)"));
    assert.equal(all("computer.commands").length, 0);
    // Stop in the tray.
    askTray("wait there", "wait 9000", 'done "late"');
    await until("at work", async () => (await pills())[1]?.endsWith("(working)"));
    send("computer.input.nack", { scope: "escape", cmd_ids: [], released: [] });
    assert.equal((await over(3)).state, "stopped");
    await until("stopped there", async () => (await pills())[1]?.endsWith("(ready)"));
    // With the panel closed it still takes them; switched off it does not.
    await panel.goto("about:blank");
    askTray("and again", `open "${at("prices")}"`, 'done "again"');
    assert.equal((await over(4)).state, "done");
    await panel.goto(`chrome-extension://${id}/panel.html`);
    await you.bringToFront();
    const off = () => panel.evaluate(() => document.querySelector("#tray").click());
    await until("the panel", () => panel.evaluate(() => document.querySelectorAll("#helpers .pick").length === 2 && document.querySelector("#tray").checked));
    await off();
    askTray("once more", 'done "no"');
    assert.match((await over(5)).notes[0], /does not take tasks from the tray/);
    await off();
    tray.close();
    await panel.evaluate(() => document.querySelectorAll("#helpers .end")[1].click());
    await until("closed", async () => (await pills()).length < 2);
  },
  async "says so when Falling Fast closes before a request began"() {
    if (process.platform === "win32") return; // no way to hold a program there
    await until("ready", () => panel.evaluate(() => document.querySelector("#status").textContent === "Ready"));
    const gone = new Promise((r) => brain.once("exit", r));
    brain.kill("SIGSTOP"); // it takes the request and never answers
    await panel.evaluate(() => { document.querySelector("#text").value = "lost?"; document.querySelector("#composer").requestSubmit(); });
    await until("asked", async () => (await said()).at(-1) === "you: lost?");
    await new Promise((r) => setTimeout(r, 500));
    brain.kill("SIGKILL");
    await gone;
    await until("told", async () => (await said()).at(-1) === "error: Falling Fast closed before it began, so nothing was done. Ask again when it is ready.");
    brain = startBrain();
    brain.stderr.on("data", (d) => (brainLog += d));
    await start([`open "${at("prices")}"`, 'done "back"']);
    await finished();
    assert.match((await said()).at(-1), /^done: back/);
  },
  async "connects by itself when Falling Fast comes back"() {
    const link = () => panel.evaluate(() => document.querySelector("#status").textContent);
    const gone = new Promise((r) => brain.once("exit", r));
    brain.kill();
    await gone;
    await until("told", async () => (await link()) === "Not running");
    await new Promise((r) => setTimeout(r, 2500)); // the bridge that waits is there
    assert.equal(await link(), "Not running");
    brain = startBrain();
    brain.stderr.on("data", (d) => (brainLog += d));
    await until("ready again", async () => (await link()) === "Ready");
    await start([`open "${at("prices")}"`, 'done "back"']);
    await finished();
    assert.match((await said()).at(-1), /^done: back/);
  },
  async "a list you are clicking in is not drawn again under your mouse"() {
    await panel.evaluate(() => (document.querySelector("#mine").open = true));
    await until("your tab in the list", () => panel.$(`#mine li:has-text("yours") input`));
    await new Promise((r) => setTimeout(r, 300));
    await panel.evaluate(() => (window.held = [...document.querySelectorAll("#mine li")].find((e) => /yours/.test(e.textContent)).querySelector("input")));
    await start([`say "one"\nwait 200\nsay "two"`, 'done "three"']);
    await finished();
    assert.ok(await panel.evaluate(() => window.held.isConnected), "the same box is still there");
  },
  async "works in an open tab you hand over, and leaves it open"() {
    const tab = await worker.evaluate(async (url) => (await chrome.tabs.query({})).find((t) => t.url === url).id, at("yours"));
    await panel.evaluate(() => (document.querySelector("#mine").open = true));
    const box = await until("your tab in the list", () => panel.$(`#mine li:has-text("yours") input`));
    await box.evaluate((b) => b.click());
    await until("handed over", () => panel.evaluate(() => /yours/.test(document.querySelector("#tabs ul").textContent)));
    await start(['type #1 "written by Falling Fast"', 'done "written"']);
    await finished();
    assert.equal(await you.inputValue("#notes"), "written by Falling Fast");
    await clear();
    assert.ok(await worker.evaluate((t) => chrome.tabs.get(t).then(() => true, () => false), tab));
    await panel.evaluate(() => [...document.querySelectorAll("#tabs button")].find((b) => b.textContent === "Take back").click());
    await until("taken back", () => panel.evaluate(() => document.querySelector("#tabs").hidden));
  },
  async "never touches a blocked site"() {
    await panel.evaluate(() => { const f = document.querySelector("#never form"); f.site.value = "https://127.0.0.1/x"; f.requestSubmit(); });
    await until("listed", () => panel.evaluate(() => /127\.0\.0\.1/.test(document.querySelector("#never ul").textContent)));
    await start([`open "${at("form")}"`, 'say "I may not use that site."']);
    await finished();
    assert.ok(!ctx.pages().some((p) => p.url().startsWith(at("form"))));
    await panel.evaluate(() => document.querySelector("#never ul button").click());
  },
  async "never answers a box it has not seen"() {
    const before = logged().length;
    await start([`open "${at("late")}"`, "wait 2500\npress #1", 'say "A box came up."']);
    await finished();
    assert.notEqual(await (await page("late")).textContent("#out", { timeout: 3000 }).catch(() => ""), "deleted");
    assert.ok(logged().slice(before).some((e) => /The page shows a box/.test(e.context || "")), "the model was shown the box");
  },
  async "does not press a button that took another name"() {
    await start([`open "${at("icon")}"`, "wait 2500\npress #1", 'say "It changed."']);
    await finished();
    assert.equal(await (await page("icon")).textContent("#out"), "");
  },
  async "does not press what covers an embedded page"() {
    await start([`open "${at("framed")}"`, "wait 2500\npress #1", 'say "Covered."']);
    await finished();
    assert.notEqual(await (await page("framed")).textContent("#out"), "deleted");
  },
  async "only focuses what it was told to focus, covered or not"() {
    await start([`open "${at("covered")}"`, "wait 2500\nfocus #1", 'done "focused"']);
    await finished();
    assert.equal(await (await page("covered")).textContent("#out"), "");
  },
  async "fills a date field"() {
    await start([`open "${at("date")}"`, 'type #1 "the fifth of March"', 'type #1 "2027-03-05"', 'done "set"']);
    await finished();
    assert.equal(await (await page("date")).inputValue("#d"), "2027-03-05");
  },
  async "leaves choosing a file to the user"() {
    const before = logged().length;
    PAGES.upload = `<input type="file" id="f" aria-label="Your photo"><button onclick="document.getElementById('f').click()">Add a photo</button>`;
    await start([`open "${at("upload")}"`, "press #1", "press #2", "wait 300", 'say "Please choose the photo."']);
    await finished();
    const told = logged().slice(before).map((e) => e.context || "").join("\n");
    assert.match(told, /only the user can choose a file/, "pressing the field itself says why not");
    assert.match(told, /This page asked for a file/, "and so does a button that opens it");
  },
  async "never pastes into a password field"() {
    await ctx.grantPermissions(["clipboard-read", "clipboard-write"]);
    await you.bringToFront();
    await you.evaluate(() => navigator.clipboard.writeText("from the clipboard"));
    await start([`open "${at("door")}"`, "press tab\npress control+a\npress control+v", 'say "Please sign in yourself."']);
    await finished();
    assert.equal(await (await page("door")).inputValue("#pw"), "hunter2");
  },
  async "blacks out a card field of another site's frame"() {
    PAGES.around = `<iframe src="${at("numbers").replace("127.0.0.1", "localhost")}" style="width:600px;height:300px;border:0;display:block;position:fixed;left:0;top:0"></iframe>`;
    await start([`open "${at("around")}"`, 'say "Over to you."']);
    await finished();
    await blackAt(300, 150);
  },
  async "blacks out a card field inside a shadow root of another site's frame"() {
    PAGES.around2 = `<iframe src="${at("shadowed").replace("127.0.0.1", "localhost")}" style="width:600px;height:300px;border:0;display:block;position:fixed;left:0;top:0"></iframe>`;
    await start([`open "${at("around2")}"`, 'say "Over to you."']);
    await finished();
    await blackAt(300, 150);
  },
  async "never types into a password field of another site's frame"() {
    PAGES.outer = `<iframe src="${at("door").replace("127.0.0.1", "localhost")}" style="width:600px;height:300px;border:0;display:block;position:fixed;left:0;top:0"></iframe>`;
    await start([`open "${at("outer")}"`, "press tab\ntype \"secret\"", 'say "Please sign in yourself."']);
    await finished();
    const frame = (await page("outer")).frames().find((f) => f.url().includes("door"));
    assert.equal(await frame.inputValue("#pw"), "hunter2");
  },
  async "blacks out a card field inside a clickable box"() {
    await start([`open "${at("wrapped")}"`, 'say "Over to you."']);
    await finished();
    await blackAt(250, 120);
  },
  async "goes on after a page that would not load"() {
    await start([`open "http://127.0.0.1:1/x"`, 'done "it is down"']);
    await finished();
    await start([`open "${at("prices")}"`, 'done "next"'], "the next request");
    await finished();
    assert.match((await said()).at(-1), /^done: next/);
  },
  async "keeps off a blocked site however it is written"() {
    await panel.evaluate(() => { const f = document.querySelector("#never form"); f.site.value = "localhost"; f.requestSubmit(); });
    await until("listed", () => panel.evaluate(() => document.querySelectorAll("#never ul li").length === 1));
    await start([`open "${at("prices").replace("127.0.0.1", "localhost.")}"`, 'say "I may not use that site."'], "the dotted address");
    await finished();
    const read = ctx.pages().some((p) => p.url().startsWith("http://localhost."));
    await panel.evaluate(() => document.querySelector("#never ul button").click());
    await until("taken off", () => panel.evaluate(() => !document.querySelector("#never ul li")));
    // A name with other letters is listed as the browser writes it in an address.
    await panel.evaluate(() => { const f = document.querySelector("#never form"); f.site.value = "büro.example/x"; f.requestSubmit(); });
    await until("listed", () => panel.evaluate(() => document.querySelectorAll("#never ul li").length === 1));
    const listed = await panel.evaluate(() => document.querySelector("#never ul li span").textContent);
    await panel.evaluate(() => document.querySelector("#never ul button").click());
    assert.deepEqual([read, listed], [false, "xn--bro-hoa.example"]);
  },
  async "never gives another AI a tab you handed over"() {
    const script = (...turns) => writeFileSync(scriptFile, turns.join("\n---\n") + "\n");
    const hand = (text) => new Promise((done) => execFile(python, ["-c", `
import asyncio, json, sys
from fallingfast.mcp import Bridge
print(json.dumps(asyncio.run(Bridge().call("run_task", text=sys.argv[1], place="browser", wait_s=20))))`, text], { env }, (e, out, err) => done(out ? JSON.parse(out) : { crashed: err })));
    await you.fill("#notes", "mine");
    await panel.evaluate(() => document.querySelector("#guests").click());
    await until("allowed", () => worker.evaluate(async () => (await chrome.storage.local.get("guests")).guests === true));
    script(`open "${at("prices")}"`, 'done "read"');
    const first = await hand("read the prices");
    assert.equal(first.outcome, "completed", JSON.stringify(first));
    // You go to the helper it used and hand it your own tab.
    await panel.evaluate(() => [...document.querySelectorAll("#helpers .pick")].find((b) => b.title.startsWith("read the prices"))?.click());
    await until("shown", () => panel.evaluate(() => /read the prices/.test(document.querySelector("#helpers .pick[aria-pressed=true]")?.title)));
    await panel.evaluate(() => (document.querySelector("#mine").open = true));
    const box = await until("your tab in the list", () => panel.$(`#mine li:has-text("yours") input`));
    await box.evaluate((b) => b.click());
    await until("handed over", () => panel.evaluate(() => /yours/.test(document.querySelector("#tabs ul").textContent)));
    script('type #1 "written for another AI"', 'done "written"');
    await hand("write a note");
    const notes = await you.inputValue("#notes");
    await panel.evaluate(() => document.querySelector("#guests").click());
    await panel.evaluate(() => [...document.querySelectorAll("#tabs button")].find((b) => b.textContent === "Take back")?.click());
    for (let i = 0; i < 3; i++) await panel.evaluate(() => [...document.querySelectorAll("#helpers .end")].at(-1)?.click());
    assert.equal(notes, "mine");
  },
  async "follow along brings its tab to the front, and stop stops"() {
    await panel.evaluate(() => document.querySelector("#follow").click());
    await start([`open "${at("form")}"`, "wait 8000", 'done "late"']);
    await until("in front", async () => (await frontTab()) === at("form"));
    const t0 = Date.now();
    await panel.evaluate(() => document.querySelector("#composer").requestSubmit());
    await finished();
    assert.ok(Date.now() - t0 < 4000, "stopped at once");
    await panel.evaluate(() => document.querySelector("#follow").click());
    await you.bringToFront();
  },
};

// PICTURE=file.png: the picture in the README, put together from the real tabs and panel.
// STORE=folder: the pictures for the stores (clients/browser/store), made the same way.
if (process.env.PICTURE || process.env.STORE) {
  const css = "<style>body{font:17px/1.55 system-ui;margin:44px auto;padding:0 20px;max-width:720px;color:#22232b}h1{display:none}td,th{padding:9px 26px 9px 0;text-align:left;border-bottom:1px solid #ddd}textarea{font:inherit;width:100%;height:560px;border:0;outline:0;resize:none}</style>";
  PAGES.trip = `${css}<textarea id=notes></textarea>`;
  PAGES.trains = `${css}<h2>Lisbon to Porto, Friday</h2><table><tr><th>Leaves<th>Arrives<th>Price<tr><td>08:09<td>11:14<td>32 euros<tr><td>09:39<td>12:29<td>25 euros<tr><td>11:39<td>14:30<td>39 euros</table><p>Seats can be changed up to an hour before the train leaves.</p>`;
  PAGES.hotels = `${css}<h2>Hotels in Porto</h2><table><tr><th>Name<th>Walk to the river<th>A night<tr><td>Casa Azul<td>4 min<td>88 euros<tr><td>Ribeira 12<td>1 min<td>124 euros</table><p>${"Prices include breakfast. "}Free to cancel until Thursday evening, and pets are welcome.</p>`;
  PAGES.boats = `${css}<h2>Boat trips</h2><p>${"Six bridges cruise, every hour. ".repeat(3)}</p>`;
  await you.goto(at("trip"));
  await you.fill("#notes", "Weekend in Porto\n\nFriday\nPick up the car after lunch, then drinks by the river.\n\nSaturday\nMarket in the morning. Ask Sam about the boat trip.\n\nSunday\nSlow breakfast and the bookshop before the train ho");
  await start([`open "${at("hotels")}"`, `open "${at("trains")}"`, 'done "The 09:39 train is cheapest at 25 euros. Casa Azul is the cheapest hotel at 88 euros a night, 4 minutes from the river."'], "Find the cheapest train to Porto on Friday and a hotel near the river");
  await finished();
  await panel.evaluate(() => document.querySelector("#add").click());
  await start([`open "${at("boats")}"`, "wait 30000"], "Which boat trips run on Saturday?");
  await page("boats");
  await panel.evaluate(() => document.querySelectorAll("#helpers .pick")[0].click());
  await until("the first again", () => panel.evaluate(() => /Porto/.test(document.querySelector("#log .you")?.textContent)));
  const uri = (b, type = "png") => `data:image/${type};base64,${b.toString("base64")}`;
  if (process.env.PICTURE) {
    await panel.setViewportSize({ width: 380, height: 860 });
    await you.setViewportSize({ width: 820, height: 860 });
    const [left, right] = [await you.screenshot(), await panel.screenshot()].map((b) => uri(b));
    const sheet = await ctx.newPage();
    await sheet.setViewportSize({ width: 1260, height: 950 });
    await sheet.setContent(`<body style="margin:0;padding:24px 28px;font:600 14px system-ui;color:#4a4c5a;background:linear-gradient(140deg,#e7dcff,#dfe6fb)"><div style="display:flex;border-radius:14px;overflow:hidden;box-shadow:0 18px 50px #3b1c7a40"><div><div style="background:#fff;padding:10px 16px;height:18px">Your tab</div><img src="${left}" width=820 height=860 style="display:block"></div><div style="border-left:1px solid #ddd"><div style="background:#fff;padding:10px 16px;height:18px">Side panel</div><img src="${right}" width=380 height=860 style="display:block"></div></div></body>`);
    await sheet.screenshot({ path: process.env.PICTURE });
  }
  if (process.env.STORE) {
    const sheet = await ctx.newPage();
    const save = async (name, width, height, html) => {
      await sheet.setViewportSize({ width, height });
      await sheet.setContent(`<body style="margin:0;font:600 14px system-ui;color:#4a4c5a;background:linear-gradient(140deg,#e7dcff,#dfe6fb)">${html}</body>`);
      await sheet.screenshot({ path: join(process.env.STORE, name) });
    };
    // No rounded corners and no edge: the stores put their own around it.
    const pair = async (name, tab, title) => {
      await panel.setViewportSize({ width: 400, height: 760 });
      await tab.setViewportSize({ width: 879, height: 760 });
      await panel.evaluate(() => { document.querySelector("main").scrollTop = 1e6; });
      await new Promise((r) => setTimeout(r, 400));
      const [left, right] = [await tab.screenshot(), await panel.screenshot()].map((b) => uri(b));
      const side = (words, img, width) => `<div style="background:#fff"><div style="padding:11px 16px;height:18px;border-bottom:1px solid #ddd">${words}</div><img src="${img}" width=${width} height=760 style="display:block"></div>`;
      await save(name, 1280, 800, `<div style="display:flex;gap:1px;background:#ddd">${side(title, left, 879)}${side("Side panel", right, 400)}</div>`);
    };
    await panel.evaluate(() => document.querySelector("#keepNo").click()); // the answer is the picture, not the offer
    await until("the answer in sight", () => panel.evaluate(() => document.querySelector("#keep").hidden));
    await pair("screenshot-1.png", you, "Your tab, while it works in its own");
    // It asks before it sends.
    PAGES.message = `${css}<h2>New message</h2><p>To <b>Sam</b></p><textarea style="height:150px;border:1px solid #ccc;padding:10px" aria-label=Message></textarea><p><button style="font:inherit;padding:8px 22px">Send</button></p>`;
    await panel.evaluate(() => document.querySelector("#add").click());
    await start([`open "${at("message")}"`, 'type #1 "Hi Sam, shall we take the boat trip on Saturday at eleven?"\npress #2', 'done "Sent"'], "Ask Sam about the boat trip on Saturday");
    await until("a question", () => panel.evaluate(() => !document.querySelector("#ask").hidden));
    await pair("screenshot-2.png", await page("message"), "A tab it opened");
    const logo = uri(readFileSync(join(root, "clients/linux/packaging/fallingfast.svg")), "svg+xml");
    await save("logo-300.png", 300, 300, `<div style="background:#fff;height:300px"><img src="${logo}" width=300 height=300></div>`);
    await save("tile-440x280.png", 440, 280, `<div style="height:280px;display:grid;place-content:center;justify-items:center;gap:14px"><img src="${logo}" width=112 height=112><div style="font-size:30px;color:#2b1a57">Falling Fast</div><div style="font-size:16px">Works in tabs of its own</div></div>`);
  }
  await ctx.close();
  brain.kill();
  rmSync(home, { recursive: true, force: true });
  process.exit(0);
}

// BENCH: each request once with the model, then repeated with the same words, with other words, and
// on a page that changed. "right" is what the page shows at the end, not what the brain says.
if (process.env.BENCH) {
  const pad = `<p>${"Plenty of ordinary words here. ".repeat(12)}</p>`;
  Object.assign(PAGES, {
    shop: `<form action=/found><label>Search the shop <input name=q></label><button>Search</button></form>${pad}`,
    found: `<h2 id=h></h2><button onclick="out.textContent='Basket: '+q">Add to basket</button><p id=out></p>${pad}<script>const q=new URLSearchParams(location.search).get("q");h.textContent="Results for "+q</script>`,
    account: `<button onclick="box.hidden=false">Notifications</button><div id=box hidden><label><input type=checkbox id=c> Weekly summary</label><button onclick="out.textContent='Saved '+c.checked">Apply</button></div><p id=out></p>${pad}`,
    rates: `<form onsubmit="event.preventDefault();out.textContent='Rate for '+t.value+': '+t.value.length*7+' euros'"><label>Town <input id=t></label><button>Look up</button></form><p id=out></p>${pad}`,
  });
  const out = (name) => async () => (await page(name)).textContent("#out");
  const cases = [
    { name: "Fill in a form", say: (w) => `show the greeting for ${w} of Paris please`, words: ["Ada", "Grace"], page: "form", read: out("form"), want: (w) => `Hello ${w} of Paris, Small`, turns: (w) => [`open "${at("form")}"`, `type #1 "${w}"\ntype #2 "Paris"\npress #4`, 'done "Shown"'], old: "Show greeting" },
    { name: "Search and add to the basket", say: (w) => `put the ${w} in the shop basket`, words: ["lamp", "chair"], page: "found", read: out("found"), want: (w) => `Basket: ${w}`, turns: (w) => [`open "${at("shop")}"`, `type #1 "${w}"\npress #2`, "press #1", 'done "Added"'], old: "Add to basket" },
    { name: "Change a setting", say: () => "turn on the weekly summary for me", words: ["", ""], page: "account", read: out("account"), want: () => "Saved true", turns: () => [`open "${at("account")}"`, "press #1", "press #2\npress #3", 'done "Saved"'], old: "Apply" },
    { name: "Look something up (ends in an answer)", say: (w) => `what is the rate for a room in ${w}?`, words: ["Porto", "Lisbon"], page: "rates", read: out("rates"), want: (w) => `Rate for ${w}: ${w.length * 7} euros`, turns: (w) => [`open "${at("rates")}"`, `type #1 "${w}"\npress #2`, `done "${w} costs ${w.length * 7} euros"`], old: "Look up" },
  ];
  const rows = [];
  const run = async (c, kind, w, turns) => {
    const n = calls.length, t0 = Date.now();
    await start(turns, c.say(w));
    await finished();
    const ms = Date.now() - t0, used = calls.slice(n), shown = await c.read().catch(() => null);
    rows.push({ task: c.name, kind, ms, calls: used.length, chars: used.reduce((a, b) => a + b.chars, 0), pictures: used.reduce((a, b) => a + b.pictures, 0), right: shown === c.want(w), said: (await said()).at(-1) });
  };
  for (let i = 0; i < Number(process.env.BENCH_RUNS || 3); i++) for (const c of cases) {
    const [one, two] = c.words;
    const last = (w) => c.turns(w).slice(-1);
    await run(c, "model", one, c.turns(one));
    await until("the offer", () => panel.evaluate(() => !document.querySelector("#keep").hidden));
    await panel.evaluate(() => document.querySelector("#keepYes").click());
    await clear();
    await run(c, "same words", one, last(one));
    await clear();
    if (two) { await run(c, "other words", two, last(two)); await clear(); }
    const was = PAGES[c.page];
    PAGES[c.page] = was.replace(c.old, "Go ahead");
    const button = { form: 4, found: 1, account: 3, rates: 2 }[c.page];
    await run(c, "changed page", one, [`press #${button}`, ...last(one)]);
    PAGES[c.page] = was;
    await clear();
    await panel.evaluate(() => [...document.querySelectorAll("#learned li.one button")].at(-1).click());
    await until("forgotten", () => panel.evaluate(() => !document.querySelector("#learned li.one")));
  }
  writeFileSync(process.env.BENCH, JSON.stringify(rows, null, 1));
  const mid = (xs) => xs.sort((a, b) => a - b)[xs.length >> 1];
  for (const c of cases) for (const kind of ["model", "same words", "other words", "changed page"]) {
    const r = rows.filter((x) => x.task === c.name && x.kind === kind);
    if (r.length) console.log(`| ${c.name} | ${kind} | ${mid(r.map((x) => x.calls))} | ${mid(r.map((x) => x.chars))} | ${(mid(r.map((x) => x.ms)) / 1000).toFixed(1)} s | ${r.filter((x) => x.right).length}/${r.length} |`);
  }
  await ctx.close();
  brain.kill();
  rmSync(home, { recursive: true, force: true });
  process.exit(0);
}

let failed = 0;
for (const [name, test] of Object.entries(tests)) {
  if (only.length && !only.some((o) => name.includes(o))) continue;
  const t0 = Date.now();
  try {
    await test();
    console.log(`ok   ${name} (${Date.now() - t0} ms)`);
  } catch (e) {
    failed++;
    console.log(`FAIL ${name}: ${e.message}\n     ${JSON.stringify(await said().catch(() => []))}`);
  }
  if (shots) { await panel.setViewportSize({ width: 380, height: 860 }); await panel.screenshot({ path: join(shots, `${name.replace(/\W+/g, "-")}.png`) }); }
  if (await panel.evaluate(() => document.querySelector("#go").textContent === "Stop")) { await panel.evaluate(() => document.querySelector("#composer").requestSubmit()); await finished().catch(() => {}); }
  if (!(await panel.evaluate(() => document.querySelector("#tabs").hidden || document.querySelector("#close").disabled))) await clear().catch((e) => console.log("     " + e.message.split("\n")[0]));
}
await ctx.close();
brain.kill();
site.close();
if (process.env.KEEP) console.log(home); else rmSync(home, { recursive: true, force: true });
process.exit(failed ? 1 : 0);
