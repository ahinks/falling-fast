// The extension in a real Firefox, driven over Marionette (built into Firefox,
// so nothing to install), with the real bridge and brain and a scripted model.
//   node clients/browser/tests/firefox.mjs     (FIREFOX=/path/to/firefox, PYTHON=...)
import { spawn, execFileSync } from "node:child_process";
import { createServer } from "node:http";
import { createHmac, randomBytes } from "node:crypto";
import { connect } from "node:net";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import assert from "node:assert/strict";

const root = resolve(import.meta.dirname, "../../..");
const python = process.env.PYTHON || join(root, ".venv/bin/python");
const home = mkdtempSync(join(tmpdir(), "ff-fox-")), profile = join(home, "profile"), scriptFile = join(home, "script.txt");
const UUID = "5d1cf1a6-7b8f-4c52-9d54-0a4f7f3f8f10", ID = "{c0b88fe3-0dc1-4ce8-81df-15c9c6d3f976}";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const freePort = () => new Promise((r) => { const t = createServer().listen(0, "127.0.0.1", () => { const { port } = t.address(); t.close(() => r(port)); }); });
const PAGES = {
  form: `<label>Name <input id=a></label><label>City <input id=c></label><label>Plan <select id=p><option>Small<option>Large</select></label><button onclick="out.textContent='Hello '+a.value+' of '+c.value+', '+p.value">Show greeting</button><p id=out></p><p>${"Words. ".repeat(20)}</p>`,
  yours: `<label>Notes <textarea id=notes></textarea></label>`,
  map: `<canvas id=m width=1200 height=600 style="display:block;width:96vw;height:80vh"></canvas><script>m.onclick=e=>document.title='hit '+Math.round(e.clientX)+' '+Math.round(e.clientY)</script>`,
  iconed: `<button style="width:40px;height:40px" onclick="out.textContent='deleted'"><svg aria-label="Delete" width=20 height=20></svg></button><p id=out></p><p>${"Words. ".repeat(20)}</p>`,
  closing: `<p>${"Words. ".repeat(20)}</p>`,
  links: `<a href="/more">More</a><p>${"Words. ".repeat(20)}</p>`,
  more: `<a href="/map" target=_blank><b>Map</b></a><p>${"Words. ".repeat(20)}</p>`,
  shut: `<div id=h></div><script>const r = h.attachShadow({mode:"closed"}); r.innerHTML='<input type=password value=hunter2 style="width:400px;height:60px;background:#f00;border:0">'; r.firstChild.oninput = () => (document.title = "typed")</script><p>${"Words. ".repeat(20)}</p>`,
  members: `<label>Email <input></label><label>Password <input id=pw type=password value=hunter2></label><p>${"Words. ".repeat(20)}</p>`,
};
const site = createServer((q, r) => { const n = q.url.slice(1); r.setHeader("content-type", "text/html"); r.end(`<!doctype html><title>${n}</title><h1>${n}</h1>${PAGES[n] || ""}`); }).listen(0, "127.0.0.1");
await new Promise((r) => site.once("listening", r));
const at = (n) => `http://127.0.0.1:${site.address().port}/${n}`;

const port = await freePort(), wire = await freePort();
const env = { PATH: process.env.PATH, HOME: home, XDG_DATA_HOME: join(home, "data"), XDG_CONFIG_HOME: join(home, ".config"), FALLINGFAST_PORT: String(port), FALLINGFAST_FAKE_SCRIPT_FILE: scriptFile, MOZ_HEADLESS: "1", MOZ_REMOTE_ALLOW_SYSTEM_ACCESS: "1" };
mkdirSync(profile, { recursive: true });
mkdirSync(join(home, ".mozilla"));
execFileSync(python, ["-m", "fallingfast", "browser", "install"], { env });
execFileSync(python, [join(root, "clients/browser/build.py"), join(home, "dist")]);
writeFileSync(scriptFile, 'done "nothing"\n');
const prefs = { "marionette.port": wire, "extensions.webextensions.uuids": JSON.stringify({ [ID]: UUID }), "extensions.background.idle.timeout": 1500, "browser.shell.checkDefaultBrowser": false, "datareporting.policy.dataSubmissionEnabled": false, "app.update.disabledForTesting": true, "browser.startup.page": 0, "network.captive-portal-service.enabled": false, "network.connectivity-service.enabled": false };
writeFileSync(join(profile, "user.js"), Object.entries(prefs).map(([k, v]) => `user_pref(${JSON.stringify(k)}, ${JSON.stringify(v)});`).join("\n"));
const owner = randomBytes(32).toString("hex"); // the tray hands the brain it starts such a token
const startBrain = () => spawn(python, ["-m", "fallingfast", "serve", "--port", String(port), "--provider", "fake:test", "--decider", "local", "--runs-dir", join(home, "runs")], { env: { ...env, FALLINGFAST_OWNER_TOKEN: owner }, stdio: "ignore" });
let brain = startBrain();
const fox = spawn(process.env.FIREFOX || "firefox", ["--marionette", "--profile", profile, "--no-remote", "about:blank"], { env, stdio: "ignore" });

// ---- Marionette: `length:[0, id, command, args]` and back
let socket, buffer = Buffer.alloc(0), n = 0;
const waiting = new Map();
for (let i = 0; !socket; i++) {
  socket = await new Promise((r) => { const c = connect(wire, "127.0.0.1", () => r(c)); c.on("error", () => r(null)); });
  if (!socket) { if (i > 200) throw new Error("Firefox did not start"); await sleep(100); }
}
socket.on("data", (d) => {
  buffer = Buffer.concat([buffer, d]);
  for (let c; (c = buffer.indexOf(58)) > 0;) {
    const size = Number(buffer.subarray(0, c));
    if (buffer.length < c + 1 + size) return;
    const m = JSON.parse(buffer.subarray(c + 1, c + 1 + size));
    buffer = buffer.subarray(c + 1 + size);
    if (Array.isArray(m)) { const [ok, bad] = waiting.get(m[1]); m[2] ? bad(new Error(`${m[2].error}: ${m[2].message}`)) : ok(m[3]); }
  }
});
const call = (name, args = {}) => new Promise((ok, bad) => { const m = JSON.stringify([0, ++n, name, args]); waiting.set(n, [ok, bad]); socket.write(`${Buffer.byteLength(m)}:${m}`); });
await call("WebDriver:NewSession", { capabilities: {} });
await call("Addon:Install", { path: join(home, "dist/firefox"), temporary: true });
const js = async (script, ...args) => (await call("WebDriver:ExecuteScript", { script, args })).value;
const go = (h) => call("WebDriver:SwitchToWindow", { handle: h, focus: false });
const you = (await call("WebDriver:GetWindowHandle")).value;
await call("WebDriver:Navigate", { url: at("yours") });
// Only the browser itself may open an extension's page.
const before = (await call("WebDriver:GetWindowHandles"));
await call("Marionette:SetContext", { value: "chrome" });
await js(`const { gBrowser } = Services.wm.getMostRecentWindow("navigator:browser"); gBrowser.addTab(arguments[0], { inBackground: true, triggeringPrincipal: Services.scriptSecurityManager.getSystemPrincipal() })`, `moz-extension://${UUID}/panel.html`);
await call("Marionette:SetContext", { value: "content" });
let panel;
while (!(panel = (await call("WebDriver:GetWindowHandles")).find((h) => !before.includes(h)))) await sleep(50);
await go(panel);
while (!(await js(`return location.href.endsWith("panel.html") && document.readyState === "complete"`).catch(() => false))) await sleep(50);

const said = () => js(`return [...document.querySelectorAll("#log p")].map((p) => p.className + ": " + p.textContent)`);
async function until(what, script, ...args) {
  for (const end = Date.now() + 15000; Date.now() < end; await sleep(50)) { const v = await js(script, ...args); if (v) return v; }
  throw new Error(`timed out: ${what} ${JSON.stringify(await said())} ${await js(`return document.querySelector("#status").textContent + " / " + document.querySelector("#help").textContent`)}`);
}
const state = (t) => `return document.querySelector("#go").textContent === "${t}" && !document.querySelector("#go").disabled`;
async function start(turns) {
  writeFileSync(scriptFile, turns.join("\n---\n") + "\n");
  await go(panel);
  await until("ready", state("Start"));
  await js(`document.querySelector("#text").value = "do it"; document.querySelector("#composer").requestSubmit()`);
  await until("started", state("Stop"));
}
async function inTab(name, script) {
  for (const h of await call("WebDriver:GetWindowHandles")) {
    await go(h);
    if ((await js("return location.href")) === at(name)) { const v = await js(script); await go(panel); return v; }
  }
  await go(panel);
  throw new Error(`no tab on ${name}`);
}
const front = async () => {
  await call("Marionette:SetContext", { value: "chrome" });
  const url = await js("return Services.wm.getMostRecentWindow('navigator:browser').gBrowser.selectedBrowser.currentURI.spec");
  await call("Marionette:SetContext", { value: "content" });
  return url;
};

const tests = {
  async "fills in a form in a tab behind yours"() {
    const before = await front();
    await start([`open "${at("form")}"`, 'type #1 "Ada Lovelace"\ntype #2 "Paris"\ntype #3 "Large"\npress #4', 'done "greeted"']);
    await until("finished", state("Start"));
    assert.match((await said()).at(-1), /^done: greeted/);
    assert.equal(await inTab("form", "return document.querySelector('#out').textContent"), "Hello Ada Lovelace of Paris, Large");
    assert.equal(await front(), before);
  },
  async "clicks in a picture"() {
    await start([`open "${at("map")}"`, "click 400 300", 'done "clicked"']);
    await until("finished", state("Start"));
    const [x, y, width] = await inTab("map", "return [...document.title.split(' ').slice(1).map(Number), innerWidth]");
    const scale = Math.min(1, 1280 / width); // the picture it clicked in is at most 1280 wide
    assert.ok(Math.abs(x * scale - 400) < 2 && Math.abs(y * scale - 300) < 2, `hit ${x} ${y}`);
    assert.ok((await js(`return document.querySelector("#preview img").src`)).length > 1000);
  },
  async "never fills a password"() {
    await start([`open "${at("members")}"`, 'press #1\npress tab\ntype "secret"', 'say "Please sign in yourself."']);
    await until("finished", state("Start"));
    assert.equal(await inTab("members", "return document.querySelector('#pw').value"), "hunter2");
  },
  async "keeps off a password in a closed shadow root"() {
    await start([`open "${at("shut")}"`, 'press tab\ntype "secret"', 'done "tried"']);
    await until("finished", state("Start"));
    assert.equal(await inTab("shut", "return document.title"), "shut");
    const red = await js(`const i = document.querySelector("#preview img"), c = new OffscreenCanvas(i.naturalWidth, i.naturalHeight).getContext("2d"); c.drawImage(i, 0, 0);
      const d = c.getImageData(0, 0, i.naturalWidth, i.naturalHeight).data; let n = 0;
      for (let j = 0; j < d.length; j += 4) if (d[j] > 180 && d[j + 1] < 90 && d[j + 2] < 90) n++; return [n, i.naturalWidth]`);
    assert.ok(red[0] < 40 && red[1] > 100, `${red}`);
  },
  async "asks before a button named only by its icon"() {
    await start([`open "${at("iconed")}"`, "press #1", 'done "tried"']);
    await until("asked", `return !document.querySelector("#ask").hidden && document.querySelector("#ask p").textContent.includes("Delete")`);
    await js(`document.querySelector("#no").click()`);
    await until("finished", state("Start"));
    assert.equal(await inTab("iconed", "return document.querySelector('#out').textContent"), "");
  },
  async "types nothing into another tab when its own is closed"() {
    await start([`open "${at("closing")}"`, 'wait 3000\ntype "oops"', 'done "gone"']);
    await until("waiting", `return [...document.querySelectorAll("#log p")].some((p) => p.textContent.startsWith("open") && p.textContent.includes("closing"))`);
    for (const h of await call("WebDriver:GetWindowHandles")) {
      await go(h);
      if ((await js("return location.href")) === at("closing")) { await call("WebDriver:CloseWindow"); break; }
    }
    await go(panel);
    await until("finished", state("Start"));
    assert.ok(!(await said()).some((l) => /^step: type "oops/.test(l)));
  },
  async "works in an open tab you hand over"() {
    await js(`document.querySelector("#mine").open = true`);
    await until("listed", `const li = [...document.querySelectorAll("#mine li")].find((l) => /yours/.test(l.textContent)); li?.querySelector("input").click(); return !!li`);
    await until("handed over", `return /yours/.test(document.querySelector("#tabs ul").textContent)`);
    await start(['type #1 "written by Falling Fast"', 'done "written"']);
    await until("finished", state("Start"));
    assert.equal(await inTab("yours", "return document.querySelector('#notes').value"), "written by Falling Fast");
  },
  async "follows links and opens tabs of its own"() {
    await start([`open "${at("links")}"`, "press #1", "press #1", 'done "followed"']);
    await until("finished", state("Start"));
    await until("its tab by name", `return /map/.test(document.querySelector("#tabs li.current").textContent)`);
    assert.equal(await front(), at("yours")); // the tab the page opened went behind it
  },
  async "is still there after a pause"() { // Firefox puts idle background pages to sleep
    await sleep(4000);
    await until("its tabs are remembered", `return /members/.test(document.querySelector("#tabs").textContent)`);
    await start([`open "${at("form")}"\nwait 5000`, 'done "awake"']); // nor does it fall asleep at work
    await until("finished", state("Start"));
    assert.match((await said()).at(-1), /^done: awake/);
  },
  async "takes tasks from the tray, with its panel closed and after a restart"() {
    const gone = new Promise((r) => brain.once("exit", r));
    brain.kill();
    await gone;
    await until("told", `return document.querySelector("#status").textContent === "Not running"`);
    await call("WebDriver:CloseWindow");
    await go(you);
    await sleep(4000); // longer than Firefox lets an idle background page live here
    brain = startBrain();
    let tray;
    for (let i = 0; !tray && i < 200; i++) {
      tray = await new Promise((r) => { const w = new WebSocket(`ws://127.0.0.1:${port}/v1/session`); w.onopen = () => r(w); w.onerror = () => r(null); });
      if (!tray) await sleep(50);
    }
    const got = [], nonce = randomBytes(32).toString("hex");
    const send = (type, data) => tray.send(JSON.stringify({ type, id: randomBytes(8).toString("hex"), ts: 1, data }));
    tray.onmessage = (m) => { const e = JSON.parse(m.data); got.push(e); };
    send("session.create", { client: "fallingfast-tray/0.1", modes: ["dry-run", "browser"], mode: "browser", owner_nonce: nonce, owner_proof: createHmac("sha256", owner).update("fallingfast owner app\n" + nonce).digest("hex") });
    writeFileSync(scriptFile, `open "${at("form")}"\n---\ndone "from the tray"\n`);
    send("input.text.append", { text: "open the form" });
    const t0 = Date.now();
    let over;
    while (!(over = got.find((e) => e.type === "task.updated" && e.data.state !== "active"))) { assert.ok(Date.now() - t0 < 10000, `no end: ${JSON.stringify(got).slice(0, 600)}`); await sleep(50); }
    tray.close();
    assert.deepEqual([over.data.state, over.data.notes.at(-1)], ["done", "from the tray"]);
    assert.equal(await front(), at("yours"));
  },
};
process.on('exit', () => { fox.kill(); brain.kill(); });
let failed = 0;
for (const [name, test] of Object.entries(tests)) {
  const t0 = Date.now();
  try { await test(); console.log(`ok   ${name} (${Date.now() - t0} ms)`); } catch (e) { failed++; console.log(`FAIL ${name}: ${e.message.slice(0, 80)} ${JSON.stringify((await said().catch(() => [])).slice(-6))}`); await go(panel).catch(() => {}); }
}
fox.kill();
brain.kill();
site.close();
await sleep(500);
rmSync(home, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
process.exit(failed ? 1 : 0);
