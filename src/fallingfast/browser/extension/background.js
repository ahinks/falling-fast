// Falling Fast in the browser: up to three helpers side by side. Each has its
// own conversation with the brain on this computer and its own tabs, and nothing
// else: tabs it opened and tabs the user handed over. Every other tab, another
// helper's too, is out of its reach.
import { DebuggerInput, ScriptInput, chord } from "./input.js";

const HOST = "io.github.ahinks.fallingfast";
const TARGET = "Falling Fast tabs"; // what the brain calls the app it works in
const MOST = 3; // helpers at once, as in the tray
const MANY_TABS = 5; // of its own: from here on `open` stays in the tab it is in
const VIEW = 1280; // pictures are at most this wide
const PAGE_MS = 10000; // a page that answers nothing this long is stuck, or shows a box
const FIREFOX = typeof browser !== "undefined" && !chrome.debugger;
const WORDS = new Set(["say", "note", "task", "done"]); // lines that do nothing here
const now = () => performance.now() / 1000;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const web = (url) => /^https?:/i.test(url || "");

const settings = { follow: false, blocked: [], guests: false, tray: true, agreed: FIREFOX }; // guests: other AIs may hand it tasks; tray: you may, from the tray
// agreed: that what it reads goes to the model. Nothing is read before. Firefox asks this itself when it adds the extension.

// ------------------------------------------------------------------- shared
const helpers = [];
let chosen = null; // the one the panel shows
let learned = null; // what may be repeated without a model: one list for all
const front = new Map(); // window -> [tab in front, the one before it]
let recent = []; // windows, the one you were in last first
const inFront = (id) => { if (id >= 0) recent = [id, ...recent.filter((w) => w !== id)].slice(0, 4); };
const panels = new Set();
const ownerOf = (tabId) => helpers.find((h) => h.s.tabs.has(tabId));
const input = FIREFOX ? new ScriptInput(inPage) : new DebuggerInput(
  (tabId, method, p) => ownerOf(tabId)?.pageEvent(tabId, method, p),
  (tabId) => { const h = ownerOf(tabId); if (h?.busy()) { h.log("error", "You closed the browser's debugging bar, so the task stopped."); h.stop(); } },
);

// The browser may put this page to sleep when idle: what it had is kept until
// the browser closes, and read back before anything else happens.
const loaded = (async () => {
  Object.assign(settings, await chrome.storage.local.get(settings));
  // Your tab, before you switch to another: a tab a page opens must go behind it.
  for (const t of await chrome.tabs.query({ active: true })) if (!front.has(t.windowId)) front.set(t.windowId, [t.id]);
  const last = await chrome.windows.getLastFocused().catch(() => null);
  if (last && !recent.length) inFront(last.id);
  const { kept } = await chrome.storage.session.get("kept");
  for (const k of kept?.helpers || []) {
    const { s } = helper(k.n);
    for (const [id, t] of k.tabs) {
      if (!(await chrome.tabs.get(id).catch(() => null))) continue;
      s.tabs.set(id, t);
      // Put to sleep or restarted mid-task, this script leaves its debugger on
      // the tab, and could then not attach to it again.
      if (!FIREFOX) await chrome.debugger.detach({ tabId: id }).catch(() => {});
    }
    s.current = s.tabs.has(k.current) ? k.current : [...s.tabs.keys()].at(-1) ?? null;
    s.group = k.group;
    s.title = k.title;
    s.guest = k.guest === true ? "ai" : k.guest || "";
    s.log.unshift(...k.log);
    if (k.busy) s.log.push({ kind: "error", text: "The browser restarted the extension, so the task stopped." });
  }
  if (!helpers.length) helper(1);
  chosen = helpers.find((h) => h.n === kept?.chosen) || helpers[0];
})();
let keeping = "";
function keep() {
  const kept = { chosen: chosen.n, helpers: helpers.map(({ n, s, busy }) => ({ n, busy: busy(), tabs: [...s.tabs], current: s.current, group: s.group, title: s.title, guest: s.guest, log: s.log.slice(-60) })) };
  const now = JSON.stringify(kept);
  if (now !== keeping) { keeping = now; chrome.storage.session.set({ kept }); }
}

// A name as addresses spell it: "büro.example" in punycode, no dot at the end.
const hostName = (name) => { try { return new URL(`http://${name}`).hostname.replace(/\.+$/, ""); } catch { return name; } };
const blocked = (url) => {
  let host = "";
  try { host = hostName(new URL(url).hostname); } catch { return false; }
  return settings.blocked.map(hostName).some((b) => host === b || host.endsWith("." + b));
};

function show() {
  loaded.then(keep);
  if (!chosen) return;
  const { n, s, busy } = chosen;
  const state = {
    n, link: s.link, label: s.label, model: s.model, busy: busy(), ask: s.ask, offer: s.offer, learned, log: s.log.slice(-60),
    tabs: [...s.tabs].map(([id, t]) => ({ id, ...t, current: id === s.current })),
    follow: settings.follow, guests: settings.guests, tray: settings.tray, blocked: settings.blocked, agreed: settings.agreed, preview: s.preview, firefox: FIREFOX,
    helpers: helpers.map((h) => ({ n: h.n, title: h.s.title, busy: h.busy(), ask: !!h.s.ask })), more: helpers.length < MOST,
    taken: helpers.filter((h) => h !== chosen).flatMap((h) => [...h.s.tabs.keys()]),
  };
  for (const p of panels) p.postMessage(state);
  chrome.action.setBadgeBackgroundColor({ color: "#6d28d9" });
  chrome.action.setBadgeText({ text: helpers.some((h) => h.s.ask) ? "!" : helpers.some((h) => h.busy()) ? "…" : "" });
}

async function inPage(tabId, name, ...args) {
  const target = { tabId };
  const call = () => chrome.scripting.executeScript({ target, args: [name, args], func: (n, a) => globalThis.__fallingFast ? globalThis.__fallingFast[n](...a) : { missing: true } });
  let [r] = await call();
  if (r?.result?.missing) {
    await chrome.scripting.executeScript({ target, files: ["page.js"] });
    [r] = await call();
  }
  return r?.result;
}

async function bring(tabId) {
  const tab = await chrome.tabs.update(tabId, { active: true });
  await chrome.windows.update(tab.windowId, { focused: true });
}

chrome.windows.onFocusChanged.addListener(inFront);
chrome.tabs.onActivated.addListener(({ tabId, windowId }) => {
  const [is] = front.get(windowId) || [];
  if (is !== tabId) front.set(windowId, [tabId, is]);
});
// A page it works in opened a tab: that one is its own too, and stays behind
// yours. (The tab's own `openerTabId` names whichever tab was in front.)
chrome.webNavigation.onCreatedNavigationTarget.addListener(async ({ sourceTabId, tabId }) => {
  const h = ownerOf(sourceTabId);
  if (!h?.busy() || !h.opened(sourceTabId)) return;
  const from = await chrome.tabs.get(sourceTabId).catch(() => null);
  const tab = await chrome.tabs.get(tabId); // last: a name it gets before it is adopted is not told again
  await h.adopt(tab, true);
  // In a window of its own: the one you were in comes back over it.
  const back = from && tab.windowId !== from.windowId && recent.find((id) => id !== tab.windowId);
  if (typeof back === "number" && !h.follows()) return void (await chrome.windows.update(back, { focused: true }).catch(() => {}));
  const yours = (front.get(tab.windowId) || []).find((id) => id !== undefined && id !== tabId);
  if (tab.active && !h.follows() && yours !== undefined) await chrome.tabs.update(yours, { active: true }).catch(() => {});
});
chrome.tabs.onRemoved.addListener((tabId, { windowId }) => {
  if (front.get(windowId)?.includes(tabId)) front.set(windowId, front.get(windowId).filter((id) => id !== tabId));
  ownerOf(tabId)?.gone(tabId);
});
chrome.tabs.onUpdated.addListener((tabId, change, tab) => {
  const h = ownerOf(tabId), t = h?.s.tabs.get(tabId);
  if (!t || !(change.title || change.url)) return;
  t.title = tab.title || t.title;
  t.url = tab.url || t.url;
  if (change.url && blocked(change.url)) { h.log("error", "It reached a site on your never-touch list, so it stopped."); h.stop(); h.release(tabId); }
  show();
});

setInterval(() => { for (const h of helpers) h.peek(); }, 250); // as often as the desktop client captures (fps 4)

function used(u) {
  if (!u?.model_calls) return "";
  const parts = [`${u.model_calls} model ${u.model_calls === 1 ? "call" : "calls"}`, `${Math.round(u.elapsed_ms / 1000)} s`];
  if (u.input_tokens != null) parts.splice(1, 0, `${(u.input_tokens + (u.output_tokens || 0)).toLocaleString()} tokens`);
  if (u.cost_usd != null) parts.push(`$${u.cost_usd.toFixed(4)}`);
  return `\n${parts.join(", ")}`;
}

function replayed(l, u) {
  if (l?.state === "replayed") return u?.model_calls ? "\nRepeated the steps you kept. The model only did the end." : "\nReplayed. No model used.";
  if (l?.state === "took_over") return `\nThe page changed after ${l.steps} of ${l.of} steps, so the model took over.`;
  return "";
}

// In every frame of the tab, other sites' too: is there a field only the user
// may fill in a frame, or (`focused`) is one what keys would go into?
async function secretFrames(tabId, focused = false) {
  const func = (focused) => {
    const shadowOf = (el) => el.shadowRoot || (el.namespaceURI === "http://www.w3.org/1999/xhtml" ? el.openOrClosedShadowRoot || globalThis.chrome?.dom?.openOrClosedShadowRoot(el) : null);
    const secret = (el) => (el.localName === "input" || el.localName === "textarea") &&
      (el.type === "password" || /(^|\s)(cc-|one-time-code|current-password|new-password)/i.test(el.getAttribute("autocomplete") || ""));
    if (focused) {
      let el = document.activeElement;
      while (el && shadowOf(el)?.activeElement) el = shadowOf(el).activeElement;
      return !!el && secret(el);
    }
    const any = (root) => [...root.querySelectorAll("*")].some((el) => secret(el) || (!!shadowOf(el) && any(shadowOf(el))));
    return window !== top && any(document);
  };
  const seen = await chrome.scripting.executeScript({ target: { tabId, allFrames: true }, func, args: [focused] }).catch(() => [{ result: true }]);
  return seen.some((r) => r.result);
}
// The page's own alert or confirm box: it stops the page, so it is all there is to see.
function dialogPage(d, tab) {
  const ok = { alert: ["OK"], confirm: ["OK", "Cancel"], prompt: ["OK", "Cancel"], beforeunload: ["Leave", "Stay"] }[d.type] || ["OK"];
  const text = d.type === "beforeunload" ? "Leave this page? Changes may not be saved." : d.text;
  return {
    url: tab.url, title: tab.title, text: `The page shows a box:\n${text}`, more: false, secrets: [], frames: [], view: [VIEW, 800], picture: false,
    focus: { role: "AXButton", title: ok[0], context: text.slice(0, 200) }, box: text,
    controls: ok.map((title, i) => ({ n: i + 1, role: "AXButton", title, layer: "dialog", dialog: text.slice(0, 200), rect: [480 + 170 * i, 440, 150, 40] })),
  };
}

function addHelper() {
  let n = 1;
  while (helpers.some((h) => h.n === n)) n++;
  return helper(n);
}

// --------------------------------------- tasks from the tray and from other AIs
// The brain asks for a helper; the one that answers gets the task. A follow-up
// from the tray goes on where it was. Else it is one that did such tasks before,
// an unused one, or a new one. One you talk to here only takes yours.
async function takeOver(asked, { request_id, text, sender, again, part }) {
  const no = (reason) => asked.send("handover.reply", { request_id, reason });
  if (part) { // a share of the list `asked` works on: an unused helper, gone with its tabs when that is done
    const h = helpers.find((h) => h !== asked && !h.busy() && !h.s.promised && !h.s.log.length && !h.s.tabs.size) || (helpers.length < MOST ? addHelper() : null);
    if (!h) return no("busy");
    h.s.promised = true;
    setTimeout(() => { h.s.promised = false; }, 20000);
    if (!(await h.host(request_id, text, "part"))) { no("failed"); await h.quit(); }
    return;
  }
  const yours = sender === "user", from = yours ? "tray" : "ai";
  if (!(yours ? settings.tray : settings.guests)) return no("off");
  if (!settings.agreed) return no("agree");
  // A tab you handed over is for your own requests: another AI gets no helper that holds one.
  const free = helpers.filter((h) => !h.busy() && !h.s.promised && (yours || [...h.s.tabs.values()].every((t) => t.mine)));
  const h = (again && free.includes(asked) && asked) || free.find((h) => h.s.guest === from) || free.find((h) => !h.s.log.length && !h.s.tabs.size)
    || (helpers.length < MOST ? addHelper() : null) || (yours && free[0]);
  if (!h) return no("busy");
  h.s.promised = true;
  setTimeout(() => { h.s.promised = false; }, 20000);
  if (!(await h.host(request_id, text, from))) { h.s.promised = false; no("failed"); }
}
// With either allowed, it stays connected while the panel is closed. The bridge
// waits for a Falling Fast that is not running; the alarm is for when there is
// no bridge, or the browser put this page to sleep.
const outside = () => settings.guests || settings.tray;
const wanted = () => outside() || panels.size > 0;
const stayReady = () => wanted() && !helpers.some((h) => h.live()) && chosen.start();
async function watchForGuests() {
  if (outside()) await chrome.alarms.create("ready", { periodInMinutes: 1 });
  else await chrome.alarms.clear("ready");
  stayReady();
}
chrome.alarms.onAlarm.addListener(() => loaded.then(stayReady));
chrome.runtime.onStartup.addListener(() => {}); // wakes this page with the browser
loaded.then(watchForGuests);

// --------------------------------------------------------------- one helper
function helper(n) {
  const s = {
    link: "off", // off | connecting | offline | missing | ready
    title: "", label: "", model: "", tasks: [], log: [], ask: null,
    offer: null, // a finished task it could repeat without a model
    tabs: new Map(), // tab id -> {mine, title, url}
    current: null, group: null, dialog: null, preview: null,
    guest: "", promised: false, // its tasks come from the "tray" or another "ai"; one is about to
  };
  let port = null, seq = 0, table = 0, scale = 1;
  let ran = null; // the last command that ran, named with what has focus since
  let queue = Promise.resolve(); // commands and looks at the page, one at a time
  let turn = 0; // goes up when a task ends: what it still had to do never runs
  let lastSeen = "", heldButton = null;
  let seen = null, silent = null; // the tab the model last saw; a tab that did not answer
  let moved = false; // its tab was taken away: what was planned for it is off
  const openTabs = new Map(); // table -> {n: tab id}
  const halts = new Set(); // page calls to let go of when a box opens
  let acting = false; // a line of its own is at work in the page
  let asked = false; // you pressed Start, and nothing says yet that it began
  const busy = () => s.tasks.some((t) => t.running);
  // Is a tab this page opens now its own? In a tab you handed over, only one a
  // line of its own opened: what you open there stays yours.
  const opened = (tabId) => tabId === s.current && (acting || !!s.tabs.get(tabId)?.mine);
  const follows = () => settings.follow && chosen === me;

  function log(kind, text) {
    const last = s.log.at(-1);
    if (text && !(last?.kind === kind && last.text === text)) s.log.push({ kind, text });
    s.log.splice(0, s.log.length - 200);
    show();
  }

  // ----------------------------------------------------------------- the brain
  function connect() {
    if (port) return;
    s.link = "connecting";
    const p = (port = chrome.runtime.connectNative(HOST));
    let parts = ""; // a message too long for one comes in pieces
    p.onMessage.addListener((m) => {
      if (m.state === "ready") {
        seq = 0;
        send("session.create", {
          client: "FallingFast.browser/0.1", modes: ["dry-run", "background"], mode: "background", target_app: TARGET,
          capture: "app", platform: /win/i.test(navigator.userAgent) ? "windows" : /mac/i.test(navigator.userAgent) ? "macos" : "linux",
          capabilities: ["ax.elements", "learned", "handover"], displays: [{ id: 1, width_pt: VIEW, height_pt: 800, scale: 1, origin: [0, 0] }],
        });
      } else if (m.state === "offline") s.link = "offline";
      else if (typeof m.part === "string") return void (parts += m.part);
      else if (typeof m.t === "string") { const text = parts + m.t; parts = ""; heard(JSON.parse(text)); }
      show();
    });
    p.onDisconnect.addListener(() => {
      const why = chrome.runtime.lastError?.message || p.error?.message || "";
      if (port !== p) return;
      if (s.link === "ready") sleep(1000).then(stayReady); // it may be starting again
      port = null;
      turn++;
      if (s.link !== "offline") s.link = /not found|forbidden|no such native/i.test(why) ? "missing" : "offline";
      if (busy()) log("error", "Falling Fast closed, so the task stopped.");
      else if (asked) log("error", "Falling Fast closed before it began, so nothing was done. Ask again when it is ready.");
      asked = false;
      s.tasks = [];
      s.ask = s.offer = null;
      if (!helpers.some((h) => h.s.link === "ready")) learned = null;
      rest();
      show();
    });
  }
  function send(type, data) { port?.postMessage({ t: JSON.stringify({ type, id: crypto.randomUUID(), ts: now(), data }) }); }

  function heard({ type, data }) {
    if (type === "session.created") {
      s.link = "ready";
      s.model = data.provider || "";
      if (data.learned) send("learned.set", {});
    } else if (type === "handover.request") takeOver(me, data);
    else if (type === "learned.list") learned = data;
    else if (type === "computer.label.updated") s.label = data.label;
    else if (type === "say") log("say", data.text);
    else if (type === "error") log("error", data.message);
    else if (type === "confirm.request") s.ask = { id: data.confirm_id, text: data.summary, until: Date.now() + data.countdown_s * 1000 };
    else if (type === "confirm.closed") { if (s.ask?.id === data.confirm_id) s.ask = null; }
    else if (type === "computer.commands") { const its = turn; for (const c of data.cmds) line(() => its === turn && run(c)); }
    else if (type === "task.updated") {
      const t = s.tasks.find((x) => x.id === data.task_id) || s.tasks[s.tasks.push({ id: data.task_id }) - 1];
      const was = t.running;
      t.running = data.state === "active";
      if (t.running) s.promised = asked = false;
      if (was && !t.running) {
        turn++;
        s.ask = null;
        if (data.state === "done" && data.notes?.length) log("done", data.notes.at(-1) + used(data.usage) + replayed(data.learned, data.usage));
        if (["offer", "kept"].includes(data.learned?.state)) s.offer = { task: data.task_id, ...data.learned };
        if (data.learned && data.learned.state !== "offer") send("learned.set", {}); // the list changed
        line(rest);
        if (s.guest === "part") line(quit);
      }
    }
  }

  // One thing at a time, in order; a failure never stops the line.
  function line(work) { return (queue = queue.then(work).catch((e) => console.warn("Falling Fast:", e))); }

  async function adopt(tab, mine) {
    s.tabs.set(tab.id, { mine, title: tab.title || "New tab", url: tab.url || tab.pendingUrl || "" });
    s.current = tab.id;
    if (mine && chrome.tabs.group) {
      try {
        const inWindow = s.group != null && (await chrome.tabGroups.get(s.group)).windowId === tab.windowId;
        s.group = await chrome.tabs.group(inWindow ? { groupId: s.group, tabIds: tab.id } : { tabIds: tab.id, createProperties: { windowId: tab.windowId } });
        await chrome.tabGroups.update(s.group, { title: n === 1 ? "Falling Fast" : `Falling Fast ${n}`, color: "purple" });
      } catch { s.group = null; } // a window without groups: the tabs still work
    }
    show();
  }
  async function newTab(url) {
    const tab = await chrome.tabs.create({ url: "about:blank", active: follows() });
    await adopt(tab, true);
    if (url) await load(tab.id, url);
  }
  // Attached before the page loads, so a box it shows at once comes to us.
  async function load(tabId, url) {
    await input.attach(tabId);
    await chrome.tabs.update(tabId, { url });
  }
  async function use(tabId) {
    const tab = await chrome.tabs.get(tabId);
    if (!web(tab.url)) return log("error", "The browser does not let extensions work in that tab.");
    if (blocked(tab.url)) return log("error", "That site is on your never-touch list.");
    const other = ownerOf(tabId);
    if (other && other !== me) return log("error", `Task ${other.n} works in that tab.`);
    moved ||= busy() && s.current !== tabId;
    if (s.tabs.has(tabId)) s.current = tabId;
    else await adopt(tab, false);
    show();
  }
  function release(tabId) {
    const t = s.tabs.get(tabId);
    if (!t) return;
    s.tabs.delete(tabId);
    input.forget(tabId);
    if (!FIREFOX) chrome.debugger.detach({ tabId }).catch(() => {});
    if (s.current === tabId) { s.current = [...s.tabs.keys()].at(-1) ?? null; moved = true; if (busy()) stop(); }
    show();
  }
  async function closeMine() {
    if (busy()) stop();
    await chrome.tabs.remove([...s.tabs].filter(([, t]) => t.mine).map(([id]) => id));
  }
  function gone(tabId) { // the tab was closed
    s.tabs.delete(tabId);
    input.forget(tabId);
    if (s.current === tabId) { s.current = [...s.tabs.keys()].at(-1) ?? null; moved = true; }
    if (!s.tabs.size && busy()) { log("error", "Its tabs were closed, so the task stopped."); stop(); }
    show();
  }

  function pageEvent(tabId, method, p) {
    if (method === "Page.fileChooserOpened") s.wantsFile = tabId;
    if (method === "Page.javascriptDialogOpening") {
      s.dialog = { tabId, type: p.type, text: p.message };
      for (const halt of halts) halt(tabId);
    }
    else if (method === "Page.javascriptDialogClosed") s.dialog = null;
  }
  const dialog = () => (s.dialog?.tabId === s.current ? s.dialog : null);
  // Would keys go into a password, card or code field, in whatever frame?
  async function secretFocus(tabId) {
    const here = await onPage(tabId, "secretFocused");
    return here === "frame" ? secretFrames(tabId, true) : !!here;
  }
  // A page with a box open runs no script, and says nothing until it is
  // answered: the call is let go of, so the line goes on. It answers {}.
  function onPage(tabId, name, ...args) {
    if (s.dialog?.tabId === tabId) return Promise.resolve({});
    let halt, timer;
    const box = new Promise((done) => halts.add((halt = (id) => id === tabId && done({}))));
    const late = new Promise((_, no) => { timer = setTimeout(() => no(new Error("page_silent")), PAGE_MS); });
    return Promise.race([inPage(tabId, name, ...args), box, late]).finally(() => { halts.delete(halt); clearTimeout(timer); });
  }

  // Waits for the page to load (bounded) and to stop changing.
  async function settle(tabId, before, idle) {
    for (const end = Date.now() + 12000; Date.now() < end && !dialog(); await sleep(60)) {
      const tab = await chrome.tabs.get(tabId);
      if (tab.status === "complete") break;
      // A slow page is worth reading once its text is there.
      if (Date.now() > before + 4000 && (await textReady(tabId))) break;
    }
    if (dialog() || !web((await chrome.tabs.get(tabId)).url)) return;
    let n = -1;
    for (const end = Date.now() + 1200; Date.now() < end && !dialog(); await sleep(idle)) {
      const m = await Promise.race([onPage(tabId, "changes").catch(() => -2), sleep(1200)]);
      if (m === n) return;
      n = m;
    }
  }
  async function textReady(tabId) {
    try { return await Promise.race([onPage(tabId, "changes").then(() => true), sleep(300).then(() => false)]); } catch { return false; }
  }
  async function untilDialog() { for (let i = 0; i < 50 && !dialog(); i++) await sleep(50); }

  // ------------------------------------------------------- looking at the page
  async function look() {
    const tabId = s.current;
    if (tabId == null || !port) return;
    const tab = await chrome.tabs.get(tabId);
    const captured = now();
    let page = null, image = null;
    silent = null;
    const barred = blocked(tab.url); // it is on its way out of the tab: never read or pictured
    if (dialog()) page = dialogPage(dialog(), tab);
    else if (barred) page = { url: tab.url, title: "", text: "(a site on the user's never-touch list: open another address)", more: false, controls: [], secrets: [], frames: [], view: [VIEW, 800], picture: false, focus: null };
    else if (!web(tab.url)) page = { url: tab.url || "about:blank", title: tab.title, text: "(an empty tab: open an address)", more: false, controls: [], secrets: [], frames: [], view: [VIEW, 800], picture: false, focus: null };
    else {
      await input.attach(tabId);
      silent = await onPage(tabId, "changes").then(() => false, (e) => e.message === "page_silent") ? tabId : null;
    }
    if (!page && silent === tabId) {
      log("error", "The page in its tab does not answer. If it shows a message box, close it there.");
      page = { url: tab.url, title: tab.title, text: "(this page does not answer: it may show a box only the user can close. Tell them with say, or open another address)", more: false, controls: [], secrets: [], frames: [], view: [VIEW, 800], picture: false, focus: null };
    } else if (!page) {
      const id = `t${table + 1}`;
      // The browser's own error page, or one it lets no script into: say so, so the task can go on.
      const read = () => onPage(tabId, "read", id).catch(() => ({ url: tab.url, title: tab.title, text: "(this page did not load or cannot be read: open another address)", more: false, controls: [], secrets: [], frames: [], view: [VIEW, 800], picture: false, focus: null }));
      const shoot = () => Promise.race([input.picture(tabId).catch(() => null), sleep(4000).then(() => null)]);
      const spots = () => onPage(tabId, "spots").catch(() => null);
      let was = await spots();
      [page, image] = await Promise.all([read(), shoot()]);
      // Where to blank is only known if no such field moved or scrolled while the
      // picture was taken: else it is taken again, and in the end left out.
      for (let tries = 1; image && !dialog(); tries++) {
        const is = await spots();
        // A frame of another site may hold a password box this script cannot place: hide all of them.
        const framed = !!(was?.frames?.length || is?.frames?.length) && (await secretFrames(tabId));
        const places = (p) => JSON.stringify([p.secrets, p.scrolls, p.steps, framed ? p.frames : 0]);
        if (was?.secrets && is?.secrets && (!(was.any || is.any || framed) || (!was.moving && !is.moving && places(was) === places(is)))) {
          page.secrets.push(...is.secrets, ...(framed ? [...is.frames, ...page.frames] : []));
          break;
        }
        if (tries === 3 || !is?.secrets) image = null; // where nothing can be asked, nothing can be blanked
        else {
          if (is.moving) await sleep(150); // a box that slides in is there soon
          was = is.moving ? await spots() : is;
          image = await shoot();
        }
      }
      if (dialog()) [page, image] = [dialogPage(dialog(), tab), null]; // it opened while the page was read
    }
    if (!page) throw new Error("the page could not be read");
    if (s.wantsFile === tabId) {
      s.wantsFile = null;
      page.text = `(This page asked for a file. Only the user can choose one: ask them with say to do it in this tab, then stop.)\n${page.text}`;
    }
    const id = `t${++table}`;
    if (page.box !== undefined) dialog().shown ??= table; // from this table on it has been seen
    const [w, h] = page.view;
    scale = Math.min(1, VIEW / w);
    const size = [Math.max(1, Math.round(w * scale)), Math.max(1, Math.round(h * scale))];
    const jpeg = await picture(image, size, page);
    const others = tabList(id, page.controls.length);
    sendFrame(jpeg, size, captured);
    send("ax.elements", {
      table: id, frame_seq: seq, frame: size, truncated: page.controls.length >= 130,
      elements: [...others, ...page.controls.map(({ rect, ...c }) => ({ ...c, ...box(rect, size) }))],
      page: { url: page.url.slice(0, 500), title: page.title || "", text: page.text, more: page.more, picture: page.picture || (!image && !barred && silent !== tabId && web(tab.url) && !dialog()) },
    });
    const [x, y] = input.mouse.get(tabId) || [0, 0];
    send("client.state", { held: heldButton ? [`mouse_${heldButton}`] : [], frontmost_app: TARGET, pointer: { x: x * scale, y: y * scale }, ...(page.focus ? { ax_focus: { ...page.focus, ...(ran ? { after_cmd: ran } : {}) } } : {}) });
    seen = tabId;
    lastSeen = web(tab.url) && !barred && silent !== tabId && !dialog() ? await onPage(tabId, "signature").catch(() => "") : "";
  }
  const box = ([x, y, w, h], [W, H]) => {
    const l = Math.max(0, Math.floor(x * scale)), t = Math.max(0, Math.floor(y * scale));
    return { x: l, y: t, w: Math.max(1, Math.min(W - l, Math.round(w * scale))), h: Math.max(1, Math.min(H - t, Math.round(h * scale))) };
  };
  function tabList(id, used) {
    const map = {};
    let n = used;
    const list = s.tabs.size < 2 ? [] : [...s.tabs].slice(-15).map(([tabId, t]) => {
      map[++n] = tabId;
      return { n, role: "browsertab", title: (t.title || t.url).slice(0, 80), ...(tabId === s.current ? { value: "you are here" } : {}), x: 0, y: 0, w: 1, h: 1 };
    });
    openTabs.set(id, map);
    if (openTabs.size > 12) openTabs.delete(openTabs.keys().next().value);
    return list;
  }
  async function picture(image, [w, h], page) {
    const canvas = new OffscreenCanvas(w, h), c = canvas.getContext("2d");
    c.fillStyle = "#fff";
    c.fillRect(0, 0, w, h);
    if (image) {
      const map = await createImageBitmap(await (await fetch(image)).blob());
      c.imageSmoothingQuality = "high";
      c.drawImage(map, 0, 0, w, h);
      map.close();
      c.fillStyle = "#777";
      for (const [l, t, r, b] of page.secrets) c.fillRect(l * scale - 2, t * scale - 2, (r - l) * scale + 4, (b - t) * scale + 4);
    } else {
      c.fillStyle = "#222";
      c.font = "20px sans-serif";
      (page.box || "").slice(0, 600).match(/.{1,90}/g)?.forEach((part, i) => c.fillText(part, 480, 300 + 26 * i, w - 500));
      for (const b of page.box ? page.controls : []) c.fillText(b.title, b.rect[0] * scale + 20, b.rect[1] * scale + 26);
    }
    return new Uint8Array(await (await canvas.convertToBlob({ type: "image/jpeg", quality: 0.7 })).arrayBuffer());
  }
  function sendFrame(jpeg, [width, height], captured) {
    const ts = now(), msg = new Uint8Array(13 + jpeg.length), head = new DataView(msg.buffer);
    head.setUint8(0, 1);
    head.setFloat64(1, ts);
    head.setUint32(9, ++seq);
    msg.set(jpeg, 13);
    let bytes = "";
    for (let i = 0; i < msg.length; i += 32768) bytes += String.fromCharCode(...msg.subarray(i, i + 32768));
    port.postMessage({ b: btoa(bytes) });
    send("media.frame.meta", { seq, width, height, captured });
    s.preview = `data:image/jpeg;base64,${btoa(bytes.slice(13))}`;
    show();
  }

  // --------------------------------------------------------- running one line
  async function run({ cmd_id, line: raw, parsed, target, element }) {
    let error = null, at = now(), observed = null;
    if (WORDS.has(parsed?.verb)) return send("computer.command.results", { results: [{ cmd_id, ok: true, at }] });
    const before = Date.now(), was = s.current, to = port;
    try {
      if (!parsed) throw new Error("bad_command: this brain is too old for the extension");
      acting = !["wait", "inspect"].includes(parsed.verb);
      const did = await act(parsed.verb, parsed.args, target, element);
      at = did?.at ?? did ?? now();
      observed = did?.observed;
      ran = cmd_id;
      if (s.current != null && !["inspect", "hold"].includes(parsed.verb)) {
        if (parsed.verb !== "move") await settle(s.current, before, parsed.verb === "el_type" || parsed.verb === "type" ? 50 : 120);
        acting = false;
        await look();
      }
    } catch (e) {
      error = String(e?.message || e).slice(0, 200);
      if (/No tab with id|Cannot access|Frame with ID|cannot be scripted|error page/i.test(error)) error = "page_failed";
      const quiet = error === "page_silent";
      if (quiet) error = "page_failed";
      if (s.current != null && (quiet || error === "stale_target" || s.current !== was)) await look().catch(() => {});
    }
    acting = false;
    if (port !== to) return; // Falling Fast restarted meanwhile: this line is nobody's now
    if (!error) log("step", raw);
    send("computer.command.results", { results: [{ cmd_id, ok: !error, at, ...(error ? { error } : {}), ...(observed ? { observed } : {}) }] });
  }

  async function act(verb, a, target, element) {
    if (verb === "open") {
      const url = a.text.trim();
      if (!web(url)) throw new Error("bad_command: open needs a web address that starts with https://");
      if (blocked(url)) throw new Error("blocked_site");
      const cur = s.tabs.get(s.current);
      const at = now();
      moved = false;
      const own = [...s.tabs.values()].filter((t) => t.mine).length;
      // Its own empty tab, or one of many: 300 items opened by address are not 300 tabs.
      if (cur?.mine && (!web(cur.url) || own >= MANY_TABS)) await load(s.current, url);
      else await newTab(url);
      await sleep(80); // until the tab says it is loading
      return at;
    }
    if (verb === "wait") { for (const its = turn, end = Date.now() + a.ms; its === turn && Date.now() < end;) await sleep(Math.min(50, end - Date.now())); return null; }
    if (verb === "inspect") return null;
    const tabId = s.current;
    if (tabId == null) throw new Error("no_target_app");
    if (element) {
      const other = openTabs.get(element.table)?.[element.n];
      if (other !== undefined) {
        if (!s.tabs.has(other)) throw new Error("stale_target");
        s.current = other;
        moved = false;
        if (follows()) await chrome.tabs.update(other, { active: true });
        return now();
      }
    }
    if (moved || tabId !== seen) { moved = false; throw new Error("stale_target"); } // it looks again first
    const d = dialog();
    if (d) { // only its buttons, by number or with return and escape
      // A line planned before the box was shown must not answer it.
      if (!d.shown || (element && !(Number(element.table.slice(1)) >= d.shown))) throw new Error("stale_target");
      const keys = verb === "press" ? a.keys.join("+") : "";
      if (!element && !["return", "escape"].includes(keys)) throw new Error("stale_target");
      s.dialog = null;
      await input.answerDialog(tabId, element ? element.n === 1 : keys === "return");
      return now();
    }
    const tab = await chrome.tabs.get(tabId);
    if (!web(tab.url)) throw new Error("no_target_app");
    await input.attach(tabId);
    const css = (x, y) => [x / scale, y / scale];
    const good = (r) => { if (r?.error) throw new Error(r.error); return r; };
    switch (verb) {
      case "el_press": case "el_focus": {
        const r = good(await onPage(tabId, "press", element.table, element.n, verb === "el_focus"));
        if (r.at && verb === "el_press") return posted(() => input.click(tabId, ...r.at, { behind: r.opens && !follows() }));
        return now();
      }
      case "el_type": {
        const r = good(await onPage(tabId, "prepare", element.table, element.n, a.text));
        if (r.ready) return posted(() => input.type(tabId, a.text));
        return now();
      }
      case "type":
        if (await secretFocus(tabId)) throw new Error("secure_field");
        if (good(await onPage(tabId, "chooseFocused", a.text))?.done) return now();
        return posted(() => input.type(tabId, a.text));
      case "click": case "double": {
        const [x, y] = css(target.x, target.y);
        if (await onPage(tabId, "secretAt", x, y)) throw new Error("secure_field");
        return posted(() => input.click(tabId, x, y, { button: a.button, count: verb === "double" ? 2 : a.count }));
      }
      case "move": return posted(() => input.move(tabId, ...css(a.x, a.y), heldButton));
      case "drag": {
        const [x1, y1] = css(a.x1, a.y1), [x2, y2] = css(a.x2, a.y2);
        return posted(async () => {
          await input.move(tabId, x1, y1);
          await input.button(tabId, true, "left");
          for (let i = 1; i <= 12; i++) await input.move(tabId, x1 + ((x2 - x1) * i) / 12, y1 + ((y2 - y1) * i) / 12, "left");
          await input.button(tabId, false, "left");
        });
      }
      case "find": {
        const { found, place } = good(await onPage(tabId, "seek", a.text));
        return { at: now(), observed: { found, place } };
      }
      case "scroll": {
        const [x, y] = css(a.x, a.y);
        const r = await onPage(tabId, "scroll", x, y, a.dx / scale, a.dy / scale);
        if (r?.wheel) return posted(() => input.wheel(tabId, x, y, a.dx, a.dy));
        return now();
      }
      case "hold": case "release":
        if (a.key === "mouse" || a.key === "all") {
          if (verb === "release" && !heldButton) return now();
          const button = heldButton || a.button || "left";
          heldButton = verb === "hold" ? button : null;
          return posted(() => input.button(tabId, verb === "hold", button));
        }
        if (verb === "release") return now();
        throw new Error("bad_command: write the whole shortcut in one press line");
      case "press": {
        const keys = a.keys.join("+");
        if (keys === "option+left") { await chrome.tabs.goBack(tabId); await sleep(80); return now(); }
        if (keys === "option+right") { await chrome.tabs.goForward(tabId); await sleep(80); return now(); }
        if (keys === "f5" || keys === "control+r" || keys === "cmd+r") { await chrome.tabs.reload(tabId); await sleep(80); return now(); }
        const k = chord(a.keys);
        if (!k) throw new Error("bad_command: that key does nothing in a page");
        // Keys that write, and those that change what is there: delete, cut, paste, undo.
        const writes = k.text || /^(Backspace|Delete)$/.test(k.code) || (k.modifiers & 6 && /^Key[VXZ]$/.test(k.code));
        if (writes && (await secretFocus(tabId))) throw new Error("secure_field");
        return posted(() => input.key(tabId, k));
      }
    }
    throw new Error(`bad_command: ${verb} does nothing in a browser tab`);
  }
  // Input that opens an alert is only answered once the alert is gone: do not wait for that.
  async function posted(work) {
    const at = now();
    let failed = null;
    await Promise.race([work().catch((e) => { failed = e; }), untilDialog().then(() => sleep(3000 * !dialog()))]);
    if (failed) throw failed;
    await sleep(30); // a click that loads a page starts loading now
    return at;
  }

  // Between lines: pages go on loading, and the preview should show it.
  let peeking = false; // a slow look must not leave more waiting ahead of the next line
  function peek() {
    if (peeking || !busy() || s.ask || dialog()?.shown) return;
    peeking = true;
    line(async () => {
      if (dialog()) return dialog().shown ? undefined : look();
      const tab = s.current != null && (await chrome.tabs.get(s.current).catch(() => null));
      if (tab && web(tab.url) && tab.id !== silent && (await onPage(tab.id, "signature").catch(() => lastSeen)) !== lastSeen) await look();
    }).finally(() => (peeking = false));
  }

  async function rest() { // nothing to do: let go of the pages, and the debugging bar with them
    heldButton = null;
    s.dialog = null;
    if (!busy()) await input.detach([...s.tabs.keys()]);
    show();
  }
  function stop() {
    heldButton = null;
    turn++;
    send("computer.input.nack", { scope: "escape", cmd_ids: [], released: [] });
  }

  async function ready() {
    if (!port) connect();
    // The bridge looks each second: one that was opened just now is there soon.
    for (let i = 0; i < (s.link === "connecting" ? 100 : 30) && port && s.link !== "ready"; i++) await sleep(50);
    return s.link === "ready";
  }
  async function host(request_id, text, from) { // a task from outside: a tab and a look at it, then the brain starts it
    if (!(await ready())) return false;
    let done = false;
    s.guest = from;
    s.offer = null;
    moved = false;
    s.title = text.slice(0, 80);
    log(from === "tray" ? "you" : from === "part" ? "say" : "guest", from === "part" ? `Helps with a long list: ${text}` : text);
    await line(async () => {
      if (s.current == null) await newTab();
      await look();
      send("handover.reply", { request_id });
      done = true;
    });
    return done;
  }
  async function ask(text) {
    if (!text.trim()) return;
    if (!(await ready())) return log("error", "Falling Fast is not running on this computer. Open it, then try again.");
    if (busy()) { // words for the task that runs: it reads them before its next step
      log("you", text.trim());
      return send("input.text.append", { text: text.trim(), add: true });
    }
    if (s.promised) return log("error", "It is just starting. Try again in a moment.");
    s.guest = "";
    s.offer = null;
    moved = false;
    s.title = text.trim().slice(0, 80);
    log("you", text.trim());
    let sent = false;
    asked = true;
    await line(async () => {
      if (s.current == null) await newTab();
      await look();
      sent = true;
      if (!asked) return; // it closed meanwhile, and the panel says so
      send("input.text.append", { text: text.trim() });
    });
    if (!sent) {
      asked = false;
      log("error", "It could not look at its tab, so nothing started. Close that tab and ask again.");
    }
  }

  async function end() { // the user is done with this helper
    await closeMine();
    for (const id of [...s.tabs.keys()]) release(id);
    leave();
  }
  async function quit() { // its share of another helper's list is done
    await closeMine();
    leave();
    if (chosen !== me && helpers.length > 1) helpers.splice(helpers.indexOf(me), 1);
    else Object.assign(s, { guest: "", title: "", log: [] });
    show();
  }
  function leave() {
    const p = port;
    port = null;
    p?.disconnect();
  }
  const start = () => { if (!port) connect(); };
  const live = () => !!port;

  const me = { n, s, busy, opened, follows, log, send, start, ask, host, stop, peek, look, line, adopt, use, release, gone, closeMine, end, quit, leave, live, pageEvent };
  helpers.push(me);
  helpers.sort((a, b) => a.n - b.n);
  return me;
}

// ----------------------------------------------------------------- the panel
// Each message names the helper the panel showed when it was sent (`n`).
const actions = {
  async agree() {
    settings.agreed = true;
    await chrome.storage.local.set({ agreed: true });
  },
  ask: (m, h) => settings.agreed && h.ask(m.text), stop: (_, h) => h.stop(), closeMine: (_, h) => h.closeMine(),
  use: (m, h) => settings.agreed && h.use(m.tab), release: (m, h) => h.release(m.tab), show: (m) => bring(m.tab),
  answer(m, { s, send }) { if (s.ask?.id === m.id) { send("confirm.reply", { confirm_id: m.id, approved: m.yes === true }); s.ask = null; } },
  keep(m, { s, send }) { if (s.offer) send("learned.set", { task_id: s.offer.task, keep: m.yes === true }); s.offer = null; },
  learned(m, h) { h.send("learned.set", m.set); },
  add() {
    if (helpers.length >= MOST) return;
    chosen = addHelper();
    chosen.start();
  },
  async pick(m) {
    chosen = helpers.find((h) => h.n === m.to) || chosen;
    chosen.start();
    if (chosen.follows() && chosen.busy() && chosen.s.current != null) await bring(chosen.s.current);
  },
  async end(m) {
    const h = helpers.find((x) => x.n === m.to);
    if (!h || helpers.length < 2) return;
    helpers.splice(helpers.indexOf(h), 1);
    if (chosen === h) chosen = helpers[0];
    await h.end();
  },
  async follow(m, { s, busy }) {
    settings.follow = m.on === true;
    await chrome.storage.local.set({ follow: settings.follow });
    if (settings.follow && s.current != null && busy()) await bring(s.current);
  },
  async outside(m) { // which of the two switches, and how
    if (!["guests", "tray"].includes(m.who)) return;
    settings[m.who] = m.on === true;
    await chrome.storage.local.set({ [m.who]: settings[m.who] });
    await watchForGuests();
  },
  async block(m) {
    const host = hostName(String(m.site).trim().toLowerCase().replace(/^[a-z]+:\/\//, "").replace(/^www\./, "").replace(/[/?#:].*$/, ""));
    if (host && !settings.blocked.includes(host)) settings.blocked = [...settings.blocked, host].sort();
    await chrome.storage.local.set({ blocked: settings.blocked });
    for (const h of helpers) for (const [id, t] of h.s.tabs) if (blocked(t.url)) h.release(id);
  },
  async unblock(m) {
    settings.blocked = settings.blocked.filter((b) => b !== m.site);
    await chrome.storage.local.set({ blocked: settings.blocked });
  },
  retry: (_, h) => h.start(),
};
chrome.runtime.onConnect.addListener(async (p) => {
  if (p.name !== "panel" || !p.sender?.url?.startsWith(chrome.runtime.getURL("panel.html"))) return; // never a web page
  panels.add(p);
  p.onDisconnect.addListener(() => {
    panels.delete(p);
    if (!wanted()) for (const h of helpers) if (h.s.link === "offline") h.leave(); // nobody waits for it any more
  });
  p.onMessage.addListener(async (m) => { await loaded; await actions[m.do]?.(m, helpers.find((h) => h.n === m.n) || chosen); show(); });
  await loaded;
  chosen.start();
  show();
});
if (chrome.sidePanel) chrome.sidePanel.setPanelBehavior({ openPanelOnActionClick: true });
else chrome.action.onClicked.addListener(() => browser.sidebarAction.toggle());
