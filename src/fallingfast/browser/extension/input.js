// How input reaches a page. Chrome and Edge: chrome.debugger, real input
// events to one tab, wherever it is. Firefox has no such door: page.js sends
// the events itself, and a few sites ignore those.

const KEYS = {
  return: ["Enter", "Enter", 13, "\r"], tab: ["Tab", "Tab", 9], escape: ["Escape", "Escape", 27], space: [" ", "Space", 32, " "],
  delete: ["Backspace", "Backspace", 8], forwarddelete: ["Delete", "Delete", 46], up: ["ArrowUp", "ArrowUp", 38], down: ["ArrowDown", "ArrowDown", 40],
  left: ["ArrowLeft", "ArrowLeft", 37], right: ["ArrowRight", "ArrowRight", 39], pageup: ["PageUp", "PageUp", 33], pagedown: ["PageDown", "PageDown", 34],
  home: ["Home", "Home", 36], end: ["End", "End", 35],
};
const PUNCTUATION = { "-": ["Minus", 189], "=": ["Equal", 187], ",": ["Comma", 188], ".": ["Period", 190], "/": ["Slash", 191], "\\": ["Backslash", 220], ";": ["Semicolon", 186], "'": ["Quote", 222], "[": ["BracketLeft", 219], "]": ["BracketRight", 221], "`": ["Backquote", 192], "+": ["Equal", 187] };
const MODIFIERS = { option: 1, control: 2, cmd: 4, shift: 8 };
const side = (k) => (k.startsWith("right") && k !== "right" ? k.slice(5) : k);

// ["control", "a"] -> what both kinds of event need, or null for a key a page has no use for.
export function chord(keys) {
  let modifiers = 0, main = null;
  for (const k of keys.map(side)) {
    if (k in MODIFIERS) modifiers |= MODIFIERS[k];
    else main = k;
  }
  if (main === null) return null;
  let key, code, vk, text;
  if (main in KEYS) [key, code, vk, text] = KEYS[main];
  else if (/^f([1-9]|1[0-2])$/.test(main)) [key, code, vk] = [main.toUpperCase(), main.toUpperCase(), 111 + +main.slice(1)];
  else if (/^[a-z]$/.test(main)) [key, code, vk, text] = [modifiers & 8 ? main.toUpperCase() : main, `Key${main.toUpperCase()}`, main.toUpperCase().charCodeAt(0), main];
  else if (/^[0-9]$/.test(main)) [key, code, vk, text] = [main, `Digit${main}`, 48 + +main, main];
  else if (main in PUNCTUATION) [key, code, vk, text] = [main, ...PUNCTUATION[main], main];
  else return null;
  if (modifiers & ~8) text = undefined;
  else if (text && modifiers & 8 && key.length === 1) text = key;
  return { key, code, vk, text, modifiers };
}

const COMMANDS = { a: "selectAll", c: "copy", v: "paste", x: "cut", z: "undo" };

export class DebuggerInput {
  constructor(onEvent, onLost) {
    this.attached = new Set();
    this.mouse = new Map(); // tab -> [x, y] of its own pointer
    chrome.debugger.onEvent.addListener(({ tabId }, method, params) => this.attached.has(tabId) && onEvent(tabId, method, params));
    chrome.debugger.onDetach.addListener(({ tabId }, reason) => {
      if (this.attached.delete(tabId) && reason === "canceled_by_user") onLost(tabId);
    });
  }
  send(tabId, method, params = {}) { return chrome.debugger.sendCommand({ tabId }, method, params); }
  async attach(tabId) {
    if (this.attached.has(tabId)) return;
    await chrome.debugger.attach({ tabId }, "1.3");
    this.attached.add(tabId);
    // A tab that already shows a box answers none of these until it is closed.
    await Promise.race([new Promise((done) => setTimeout(done, 3000)), Promise.all([
      // The page believes it is in front, so it draws and takes keys while hidden.
      this.send(tabId, "Emulation.setFocusEmulationEnabled", { enabled: true }),
      this.send(tabId, "Page.enable"), // its alert and confirm boxes come to us, not to the user's screen
      this.send(tabId, "Page.setInterceptFileChooserDialog", { enabled: true }).catch(() => {}),
    ])]);
  }
  async detach(tabIds) {
    const ids = tabIds.filter((id) => this.attached.delete(id));
    await Promise.allSettled(ids.map((tabId) => chrome.debugger.detach({ tabId })));
  }
  forget(tabId) { this.attached.delete(tabId); this.mouse.delete(tabId); }
  async event(tabId, type, x, y, extra = {}) {
    this.mouse.set(tabId, [x, y]);
    await this.send(tabId, "Input.dispatchMouseEvent", { type, x, y, ...extra });
  }
  // behind: a link to a new tab, opened as with Ctrl held, so it does not come forward.
  async click(tabId, x, y, { button = "left", count = 1, behind = false } = {}) {
    const modifiers = behind ? 2 : 0;
    await this.event(tabId, "mouseMoved", x, y);
    for (let clickCount = 1; clickCount <= count; clickCount++) {
      await this.event(tabId, "mousePressed", x, y, { button, clickCount, modifiers });
      await this.event(tabId, "mouseReleased", x, y, { button, clickCount, modifiers });
    }
  }
  async move(tabId, x, y, held) { await this.event(tabId, "mouseMoved", x, y, held ? { button: held, buttons: 1 } : {}); }
  async button(tabId, down, button) {
    const [x, y] = this.mouse.get(tabId) || [0, 0];
    await this.event(tabId, down ? "mousePressed" : "mouseReleased", x, y, { button, clickCount: 1 });
  }
  async wheel(tabId, x, y, deltaX, deltaY) { await this.event(tabId, "mouseWheel", x, y, { deltaX, deltaY }); }
  async type(tabId, text) { await this.send(tabId, "Input.insertText", { text }); }
  async key(tabId, k) {
    const base = { key: k.key, code: k.code, modifiers: k.modifiers, windowsVirtualKeyCode: k.vk, nativeVirtualKeyCode: k.vk };
    const command = k.modifiers === 2 && COMMANDS[k.key];
    await this.send(tabId, "Input.dispatchKeyEvent", { ...base, type: k.text ? "keyDown" : "rawKeyDown", ...(k.text ? { text: k.text } : {}), ...(command ? { commands: [command] } : {}) });
    await this.send(tabId, "Input.dispatchKeyEvent", { ...base, type: "keyUp" });
  }
  async picture(tabId) {
    const { data } = await this.send(tabId, "Page.captureScreenshot", { format: "jpeg", quality: 80, optimizeForSpeed: true });
    return `data:image/jpeg;base64,${data}`;
  }
  async answerDialog(tabId, accept) { await this.send(tabId, "Page.handleJavaScriptDialog", { accept }); }
}

export class ScriptInput {
  constructor(call) { this.call = call; this.mouse = new Map(); }
  async attach() {}
  async detach() {}
  forget(tabId) { this.mouse.delete(tabId); }
  async run(tabId, name, ...args) {
    const r = await this.call(tabId, name, ...args);
    if (r?.error) throw new Error(r.error);
  }
  async click(tabId, x, y, { button = "left", count = 1 } = {}) {
    this.mouse.set(tabId, [x, y]);
    await this.run(tabId, "pointer", x, y, { button: { left: 0, middle: 1, right: 2 }[button], count });
  }
  async move(tabId, x, y) { this.mouse.set(tabId, [x, y]); await this.run(tabId, "pointer", x, y, { type: "move" }); }
  async button(tabId, down) { await this.run(tabId, "pointer", ...(this.mouse.get(tabId) || [0, 0]), { type: down ? "down" : "up" }); }
  async wheel() { throw new Error("needs_real_input"); }
  async type(tabId, text) { await this.run(tabId, "insert", text); }
  async key(tabId, k) {
    await this.run(tabId, "key", { key: k.key, code: k.code, altKey: !!(k.modifiers & 1), ctrlKey: !!(k.modifiers & 2), metaKey: !!(k.modifiers & 4), shiftKey: !!(k.modifiers & 8) });
  }
  async picture(tabId) { return browser.tabs.captureTab(tabId, { format: "jpeg", quality: 80 }); }
  async answerDialog() {}
}
