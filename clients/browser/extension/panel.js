// The side panel: shows what background.js reports and sends it what the user asks.
const $ = (q) => document.querySelector(q);
const port = chrome.runtime.connect({ name: "panel" });
const tell = (what, more = {}) => port.postMessage({ do: what, ...more });
const el = (tag, props = {}, ...kids) => { const e = Object.assign(document.createElement(tag), props); e.append(...kids); return e; };
let state = null, mineOpen = false;

const HELP = {
  missing: () => [el("h2", { textContent: "One step to connect" }), el("p", { textContent: "Run this once in a terminal, then try again:" }), el("code", { textContent: "fallingfast browser install" }), retry()],
  offline: () => [el("h2", { textContent: "Falling Fast is not running" }), el("p", { textContent: "Open Falling Fast on this computer, then try again. The extension uses the model and settings you chose there." }), retry()],
};
const retry = () => el("button", { textContent: "Try again", onclick: () => tell("retry") });

// The newest line stays in sight, also when the picture above it or the panel changes size.
const main = $("main");
let atEnd = true;
const down = () => { atEnd = true; main.scrollTop = main.scrollHeight; };
main.addEventListener("scroll", () => { atEnd = main.scrollTop + main.clientHeight > main.scrollHeight - 40; });
const resized = new ResizeObserver(() => { if (atEnd) down(); });
for (const e of [main, ...main.children]) resized.observe(e);

port.onMessage.addListener((s) => {
  const was = state;
  state = s;
  const status = $("#status");
  status.className = s.ask ? "ask" : s.busy ? "busy" : s.link === "ready" ? "ready" : s.link === "connecting" ? "" : "off";
  status.textContent = s.ask ? "Waiting for you" : s.busy ? "Working" : { ready: "Ready", connecting: "Connecting", missing: "Not set up", offline: "Not running", off: "" }[s.link];

  const help = $("#help");
  help.hidden = !HELP[s.link];
  if (was?.link !== s.link) help.replaceChildren(...(HELP[s.link]?.() || []));

  const current = s.tabs.find((t) => t.current);
  $("#watch").hidden = !s.preview || !current;
  if (s.preview && s.preview !== was?.preview) $("#preview img").src = s.preview;

  $("#tabs").hidden = !s.tabs.length;
  $("#tabs ul").replaceChildren(...s.tabs.map((t) => el("li", { className: t.current ? "current" : "" },
    el("button", { className: "name", textContent: t.title || t.url, title: "Go to this tab", onclick: () => tell("show", { tab: t.id }) }),
    ...(t.mine ? [] : [el("span", { className: "tag", textContent: "yours" }), el("button", { className: "quiet", textContent: "Take back", onclick: () => tell("release", { tab: t.id }) })]))));
  $("#follow").checked = s.follow;
  $("#followHint").textContent = s.follow ? "The tab it works in comes to the front of your window." : "It works behind your own tab.";
  $("#close").disabled = !s.tabs.some((t) => t.mine);

  const log = $("#log");
  if (was?.log.length !== s.log.length || was?.log.at(-1)?.text !== s.log.at(-1)?.text) {
    log.replaceChildren(...s.log.map((l) => el("p", { className: l.kind, textContent: l.text })));
    down();
  }
  $("#ask").hidden = !s.ask;
  if (s.ask && was?.ask?.id !== s.ask.id) {
    $("#ask p").textContent = s.ask.text;
    down();
    $("#no").focus(); // Enter must not approve something by accident
  }
  $("#go").textContent = s.busy ? "Stop" : "Start";
  $("#go").disabled = s.link !== "ready";

  $("#never ul").replaceChildren(...s.blocked.map((b) => el("li", {}, el("span", { textContent: b }), el("button", { className: "quiet", textContent: "Remove", onclick: () => tell("unblock", { site: b }) }))));
  listMine();
});
port.onDisconnect.addListener(() => location.reload());
setInterval(() => tell("awake"), 10000); // while you look at it, it stays awake

setInterval(() => { if (state?.ask) $("#left").textContent = `${Math.max(0, Math.round((state.ask.until - Date.now()) / 1000))} s`; }, 250);

async function listMine() {
  if (!mineOpen) return;
  const its = new Map((state?.tabs || []).map((t) => [t.id, t]));
  const tabs = (await chrome.tabs.query({})).filter((t) => /^https?:/.test(t.url || "") && !its.get(t.id)?.mine);
  $("#mine ul").replaceChildren(...tabs.map((t) => {
    const box = el("input", { type: "checkbox", checked: its.has(t.id), onchange: () => tell(box.checked ? "use" : "release", { tab: t.id }) });
    return el("li", {}, el("label", { className: "switch" }, box, el("i")), el("span", { textContent: t.title || t.url, title: t.url }));
  }));
}
$("#mine").addEventListener("toggle", (e) => { mineOpen = e.target.open; listMine(); });
for (const what of ["onUpdated", "onRemoved", "onCreated"]) chrome.tabs[what].addListener(listMine);

$("#composer").addEventListener("submit", (e) => {
  e.preventDefault();
  if (state?.busy) return tell("stop");
  const text = $("#text").value.trim();
  if (text) { tell("ask", { text }); $("#text").value = ""; }
});
$("#text").addEventListener("keydown", (e) => {
  if (e.key === "Enter" && !e.shiftKey && !e.isComposing && !state?.busy) { e.preventDefault(); $("#composer").requestSubmit(); }
});
$("#this").onclick = async () => {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  if (tab) tell("use", { tab: tab.id });
};
$("#yes").onclick = () => tell("answer", { id: state.ask.id, yes: true });
$("#no").onclick = () => tell("answer", { id: state.ask.id, yes: false });
$("#preview").onclick = () => { const t = state.tabs.find((x) => x.current); if (t) tell("show", { tab: t.id }); };
$("#follow").onchange = (e) => tell("follow", { on: e.target.checked });
$("#close").onclick = () => tell("closeMine");
$("#never form").addEventListener("submit", (e) => { e.preventDefault(); tell("block", { site: e.target.site.value }); e.target.reset(); });
