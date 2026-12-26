// The side panel: shows what background.js reports and sends it what the user asks.
const $ = (q) => document.querySelector(q);
const port = chrome.runtime.connect({ name: "panel" });
const tell = (what, more = {}) => port.postMessage({ do: what, n: state?.n, ...more });
const el = (tag, props = {}, ...kids) => { const e = Object.assign(document.createElement(tag), props); e.append(...kids); return e; };
let state = null, mineOpen = false;
// A list is drawn again only when it changed: a click or the focus on the old one would be lost.
const draw = (list, of, make) => { const key = JSON.stringify(of); if (list.dataset.key !== key) { list.dataset.key = key; list.replaceChildren(...make()); } };

const HELP = {
  missing: () => [el("h2", { textContent: "One step to connect" }), el("p", { textContent: "In Falling Fast, open Settings, find Browser and press Set up. Then try again here." }), el("p", {}, el("a", { textContent: "I do not have Falling Fast yet", href: "https://github.com/ahinks/falling-fast#install", target: "_blank", rel: "noreferrer" })), retry()],
  offline: () => [el("h2", { textContent: "Falling Fast is not running" }), el("p", { textContent: "Open Falling Fast on this computer and this connects by itself. It uses the model and settings you chose there." })],
};
const retry = () => el("button", { textContent: "Try again", onclick: () => tell("retry") });

// The newest line stays in sight, also when the picture above it or the panel changes size.
const main = $("main");
let atEnd = true, before = 0;
const down = () => { atEnd = true; main.scrollTop = main.scrollHeight; };
main.addEventListener("scroll", () => { // only moving up leaves the end: growing content does not
  atEnd = main.scrollTop + main.clientHeight > main.scrollHeight - 40 || (atEnd && main.scrollTop >= before);
  before = main.scrollTop;
});
const resized = new ResizeObserver(() => { if (atEnd) down(); });
for (const e of [main, ...main.children]) resized.observe(e);

port.onMessage.addListener((s) => {
  const was = state, other = was?.n !== s.n; // another helper than before
  state = s;
  const status = $("#status");
  status.className = s.ask ? "ask" : s.busy ? "busy" : s.link === "ready" ? "ready" : s.link === "connecting" ? "" : "off";
  status.textContent = s.ask ? "Waiting for you" : s.busy ? "Working" : { ready: "Ready", connecting: "Connecting", missing: "Not set up", offline: "Not running", off: "" }[s.link];

  listHelpers(s);
  const help = $("#help");
  help.hidden = !HELP[s.link];
  if (was?.link !== s.link || other) help.replaceChildren(...(HELP[s.link]?.() || []));

  const current = s.tabs.find((t) => t.current);
  $("#watch").hidden = !s.preview || !current;
  if (s.preview && s.preview !== was?.preview) $("#preview img").src = s.preview;

  $("#tabs").hidden = !s.tabs.length;
  draw($("#tabs ul"), [s.n, s.tabs], () => s.tabs.map((t) => el("li", { className: t.current ? "current" : "" },
    el("button", { className: "name", textContent: t.title || t.url, title: "Go to this tab", onclick: () => tell("show", { tab: t.id }) }),
    ...(t.mine ? [] : [el("span", { className: "tag", textContent: "yours" }), el("button", { className: "quiet", textContent: "Take back", onclick: () => tell("release", { tab: t.id }) })]))));
  $("#follow").checked = s.follow;
  $("#guests").checked = s.guests;
  $("#tray").checked = s.tray;
  $("#followHint").textContent = s.follow ? "The tab it works in comes to the front of your window." : "It works behind your own tab.";
  $("#close").disabled = !s.tabs.some((t) => t.mine);

  const log = $("#log");
  if (other || was?.log.length !== s.log.length || was?.log.at(-1)?.text !== s.log.at(-1)?.text) {
    log.replaceChildren(...s.log.map((l) => el("p", { className: l.kind, textContent: l.text })));
    down();
  }
  $("#agree").hidden = s.agreed;
  for (const q of ["#mine", "#this"]) $(q).hidden = !s.agreed;
  $("#ask").hidden = !s.ask;
  if (s.ask && (other || was?.ask?.id !== s.ask.id)) {
    $("#ask p").textContent = s.ask.text;
    down();
    $("#no").focus(); // Enter must not approve something by accident
  }
  $("#keep").hidden = !s.offer || s.busy;
  if (s.offer && (other || was?.offer?.task !== s.offer.task)) {
    const kept = s.offer.state === "kept";
    $("#keepYes").textContent = kept ? "Good" : "Keep";
    $("#keepNo").textContent = kept ? "Forget it" : "No";
    $("#keep h2").textContent = (kept ? "Learned. " : "") + { "": "Next time I can do this without the model", answer: "Next time I need the model only for the answer", rest: `Next time I can do the first ${s.offer.steps} steps without the model` }[s.offer.ends];
    $("#keep ol").replaceChildren(...s.offer.plan.map((t) => el("li", { textContent: t })));
    $("#keep .hint").textContent = "It keeps these steps on this computer, and nothing from the page.";
    down();
  }
  if (JSON.stringify(was?.learned) !== JSON.stringify(s.learned)) listLearned(s.learned);
  button();

  draw($("#never ul"), s.blocked, () => s.blocked.map((b) => el("li", {}, el("span", { textContent: b }), el("button", { className: "quiet", textContent: "Remove", onclick: () => tell("unblock", { site: b }) }))));
  listMine();
});
port.onDisconnect.addListener(() => location.reload());
setInterval(() => tell("awake"), 10000); // while you look at it, it stays awake

const left = (s) => (s > 90 ? `${Math.round(s / 60)} min` : `${s} s`);
setInterval(() => { if (state?.ask) $("#left").textContent = left(Math.max(0, Math.round((state.ask.until - Date.now()) / 1000))); }, 250);

const plural = (n, one) => `${n.toLocaleString()} ${one}${n === 1 ? "" : "s"}`;
function listLearned(l) {
  $("#learned").hidden = !l;
  if (!l) return;
  $("#learning").checked = l.on;
  $("#auto").checked = l.on && l.auto;
  $("#auto").disabled = !l.on;
  const open = new Set([...document.querySelectorAll("#learned li.one details[open]")].map((d) => d.dataset.id));
  $("#learned > ul").replaceChildren(...l.learned.map((r) => {
    const set = (more) => tell("learned", { set: { id: r.id, ...more } });
    const name = el("input", { type: "text", value: r.name || r.request, title: r.request, ariaLabel: "Name", maxLength: 80, onchange: () => set({ name: name.value.trim() === r.request ? "" : name.value.trim() }) });
    const on = el("input", { type: "checkbox", checked: r.on, ariaLabel: "Use it", onchange: () => set({ on: on.checked }) });
    const steps = el("details", { open: open.has(r.id) }, el("summary", { textContent: [plural(r.steps.length, "step"), `used ${plural(r.uses, "time")}`, ...(r.saved_tokens ? [`about ${plural(r.saved_tokens, "token")} saved`] : [])].join(", ") }), el("ol", {}, ...r.steps.map((t) => el("li", { textContent: t, style: "display:list-item;min-height:0;padding:0" }))));
    steps.dataset.id = r.id;
    return el("li", { className: "one" }, name, steps, el("div", { className: "row" }, el("label", { className: "switch" }, on, el("i")), el("button", { className: "quiet", textContent: "Forget", onclick: () => set({ remove: true }) })));
  }));
}

// One button per helper, and one to add another.
function listHelpers(s) {
  const nav = $("#helpers");
  nav.hidden = s.helpers.length < 2 && !s.busy;
  const key = JSON.stringify([s.n, s.helpers, s.more]);
  if (nav.dataset.key === key) return; // the focus stays where it was
  nav.dataset.key = key;
  const words = (h) => (h.ask ? "needs you" : h.busy ? "working" : "ready");
  nav.replaceChildren(...s.helpers.map((h) => el("span", { className: "helper" },
    el("button", { className: `${h.ask ? "ask" : h.busy ? "busy" : "ready"} pick`, textContent: h.title || "New task", title: `${h.title || "New task"} (${words(h)})`, ariaPressed: String(h.n === s.n), onclick: () => tell("pick", { to: h.n }) }),
    ...(s.helpers.length > 1 && !h.busy ? [el("button", { className: "quiet end", textContent: "×", ariaLabel: `Close ${h.title || "New task"}`, title: "Close it and the tabs it opened", onclick: () => tell("end", { to: h.n }) })] : []))),
    ...(s.more ? [el("button", { className: "quiet", id: "add", textContent: "+ Another", title: "Start another task beside this one", onclick: () => { tell("add"); $("#text").focus(); } })] : []));
}

async function listMine() {
  if (!mineOpen) return;
  const its = new Map((state?.tabs || []).map((t) => [t.id, t]));
  const tabs = (await chrome.tabs.query({})).filter((t) => /^https?:/.test(t.url || "") && !its.get(t.id)?.mine && !state?.taken.includes(t.id));
  draw($("#mine ul"), [state?.n, tabs.map((t) => [t.id, t.title, t.url, its.has(t.id)])], () => tabs.map((t) => {
    const box = el("input", { type: "checkbox", checked: its.has(t.id), onchange: () => {
      delete $("#mine ul").dataset.key; // drawn again after this: the answer may be no
      tell(box.checked ? "use" : "release", { tab: t.id });
    } });
    return el("li", {}, el("label", { className: "switch" }, box, el("i")), el("span", { textContent: t.title || t.url, title: t.url }));
  }));
}
$("#mine").addEventListener("toggle", (e) => { mineOpen = e.target.open; listMine(); });
for (const what of ["onUpdated", "onRemoved", "onCreated"]) chrome.tabs[what].addListener(listMine);

// While it works the button stops it, or with words in the box adds them to the task.
function button() {
  $("#go").textContent = !state?.busy ? "Start" : $("#text").value.trim() ? "Add" : "Stop";
  if (state && !state.agreed) $("#go").textContent = "Agree and start";
  $("#go").disabled = state?.link !== "ready";
  $("#text").placeholder = state?.busy ? "Change or add something" : idle;
}
const idle = $("#text").placeholder;
$("#text").addEventListener("input", button);
$("#composer").addEventListener("submit", (e) => {
  e.preventDefault();
  const text = $("#text").value.trim();
  if (!text) return state?.busy && tell("stop");
  if (!state?.agreed) tell("agree"); // the button says so
  tell("ask", { text });
  $("#text").value = "";
  button();
});
$("#text").addEventListener("keydown", (e) => {
  if (e.key === "Enter" && !e.shiftKey && !e.isComposing) { e.preventDefault(); if ($("#text").value.trim()) $("#composer").requestSubmit(); } // an empty Enter never stops
});
$("#this").onclick = async () => {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  if (tab) tell("use", { tab: tab.id });
};
$("#agreed").onclick = () => tell("agree");
$("#yes").onclick = () => tell("answer", { id: state.ask.id, yes: true });
$("#no").onclick = () => tell("answer", { id: state.ask.id, yes: false });
$("#keepYes").onclick = () => tell("keep", { yes: true });
$("#keepNo").onclick = () => tell("keep", { yes: false });
$("#learning").onchange = (e) => tell("learned", { set: { on: e.target.checked } });
$("#auto").onchange = (e) => tell("learned", { set: { auto: e.target.checked } });
$("#preview").onclick = () => { const t = state.tabs.find((x) => x.current); if (t) tell("show", { tab: t.id }); };
$("#follow").onchange = (e) => tell("follow", { on: e.target.checked });
for (const who of ["tray", "guests"]) $(`#${who}`).onchange = (e) => tell("outside", { who, on: e.target.checked });
$("#close").onclick = () => tell("closeMine");
$("#never form").addEventListener("submit", (e) => { e.preventDefault(); tell("block", { site: e.target.site.value }); e.target.reset(); });
