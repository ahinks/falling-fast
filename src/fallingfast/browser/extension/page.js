// Runs inside a page Falling Fast works in (isolated world: the page cannot see
// or change it). Reads the page as text and numbered controls, and finds or
// acts on a control by its number. Password, card and code fields are never
// read, listed or typed into; the caller blanks them out of screenshots.
(() => {
  if (globalThis.__fallingFast) return;
  const MAX_CONTROLS = 130, MAX_TEXT = 6000, MAX_NAME = 160, KEEP_TABLES = 12;
  const tables = new Map(); // table id -> [{el, role, name}]
  const wasSecret = new WeakSet(); // "show password" turns the type into text: still secret
  const SECRET_AUTOCOMPLETE = /(^|\s)(current-password|new-password|one-time-code|cc-(number|csc|exp|exp-month|exp-year))(\s|$)/i;

  const clean = (s, max = MAX_NAME) => (s || "").replace(/\s+/g, " ").trim().slice(0, max);

  function secret(el) {
    if (el.localName !== "input" && el.localName !== "textarea") return false;
    if (el.type === "password") wasSecret.add(el);
    return wasSecret.has(el) || SECRET_AUTOCOMPLETE.test(el.getAttribute("autocomplete") || "");
  }

  const ROLE = {
    button: "AXButton", link: "AXLink", checkbox: "AXCheckBox", switch: "AXCheckBox", radio: "AXRadioButton",
    tab: "AXTab", menuitem: "AXMenuItem", menuitemcheckbox: "AXMenuItem", menuitemradio: "AXMenuItem",
    option: "AXMenuItem", treeitem: "AXRow", combobox: "AXComboBox", textbox: "AXTextArea", searchbox: "AXTextArea",
    slider: "AXSlider", spinbutton: "AXComboBox",
  };
  const ONE_LINE = new Set(["text", "email", "tel", "url", "number", ""]);

  // The role comes from the real element first: a page can call anything a
  // text box, and the safety check trusts plain one-line fields a little more.
  function roleOf(el) {
    const tag = el.localName, aria = (el.getAttribute("role") || "").trim().split(/\s+/)[0].toLowerCase();
    if (tag === "input") {
      const t = (el.getAttribute("type") || "").toLowerCase();
      if (t === "hidden") return null;
      if (["button", "submit", "reset", "image", "file"].includes(t)) return "AXButton";
      if (t === "color") return "AXColorWell";
      if (t === "checkbox") return "AXCheckBox";
      if (t === "radio") return "AXRadioButton";
      if (t === "range") return "AXSlider";
      if (aria === "combobox" || el.list || el.getAttribute("aria-autocomplete") || el.hasAttribute("aria-haspopup"))
        return t === "search" ? "AXSearchField" : "AXComboBox";
      if (t === "search" || aria === "searchbox") return "AXSearchField";
      return ONE_LINE.has(t) ? "AXTextField" : "AXComboBox"; // dates and the like
    }
    if (tag === "textarea") return "AXTextArea";
    if (tag === "select") return "AXPopUpButton";
    if (el.isContentEditable && !el.parentElement?.isContentEditable) return "AXTextArea";
    if (aria in ROLE) return ROLE[aria];
    if (tag === "a" || tag === "area") return el.hasAttribute("href") || el.onclick ? "AXLink" : null;
    if (tag === "button") return "AXButton";
    if (tag === "summary") return "AXDisclosureTriangle";
    if (el.hasAttribute("onclick") || (el.hasAttribute("tabindex") && el.tabIndex >= 0 && el.childElementCount < 8)) return "AXButton";
    return null;
  }

  const byIds = (el, attr) =>
    (el.getAttribute(attr) || "").split(/\s+/).filter(Boolean)
      .map((id) => el.getRootNode().getElementById?.(id)?.textContent || "").join(" ");

  const LABEL_SKIP = ["script", "style", "noscript", "template", "select", "textarea"];
  // The words in it. `heard` also gathers the names inside that are read out
  // but not written there: a label on an icon, a tooltip on an empty part.
  function shownText(el, heard) {
    let out = "";
    const walk = (n) => {
      if (out.length > 400) return;
      if (n.nodeType === 3) out += n.data;
      else if (n.nodeType === 1 && !LABEL_SKIP.includes(n.localName)) {
        const from = out.length;
        if (n.localName === "img" || n.localName === "area") out += ` ${n.alt || ""} `;
        else if (n.localName === "title" && n.ownerSVGElement) out += ` ${n.textContent} `;
        const slotted = n.localName === "slot" ? n.assignedNodes() : [];
        for (const c of slotted.length ? slotted : (n.shadowRoot || n).childNodes) walk(c);
        if (heard && n !== el) {
          const name = clean(byIds(n, "aria-labelledby")) || clean(n.getAttribute("aria-label")) || (!out.slice(from).trim() && clean(n.getAttribute("title")));
          if (name) heard.push(name);
        }
        out += " ";
      }
    };
    walk(el);
    return clean(out);
  }

  // Every name a control goes by, so the safety check sees a hidden label as
  // well as the words on the screen.
  function names(el, role) {
    const field = role === "AXTextField" || role === "AXSearchField" || role === "AXTextArea" || role === "AXComboBox";
    const aria = clean(byIds(el, "aria-labelledby")) || clean(el.getAttribute("aria-label"));
    const inside = [];
    const labels = el.labels ? clean([...el.labels].map((l) => shownText(l, inside)).join(" ")) : "";
    const typed = field || el.localName === "select";
    const text = typed ? "" : el.localName === "input" ? clean(el.value || el.alt || (el.type === "submit" ? "Submit" : "")) : shownText(el, inside);
    const written = [aria, labels, text].filter(Boolean);
    // Only what the written names do not already say, so the list stays short.
    const extra = inside.filter((n) => !written.some((w) => ` ${w} `.toLowerCase().includes(` ${n} `.toLowerCase())));
    const [title, ...rest] = [...new Set([...written, ...extra])];
    const out = {};
    if (title) out.title = title;
    if (rest.length) out.label = clean(rest.join(" / "));
    const ph = clean(el.getAttribute("placeholder") || el.getAttribute("aria-placeholder"));
    if (ph) out.placeholder = ph;
    const help = clean(el.getAttribute("title"));
    if (help && help !== title) out.help = help;
    if (!title && !ph && !help) {
      const id = clean(el.getAttribute("name") || el.id, 60);
      if (id) out.id = id;
      const near = el.closest("fieldset,section,form,li,article,[aria-label],[aria-labelledby]");
      const name = near && clean(near.getAttribute("aria-label") || byIds(near, "aria-labelledby") || near.querySelector("legend,h1,h2,h3,h4,label")?.textContent, 80);
      if (name) out.ancestor = name;
    }
    return out;
  }

  function valueOf(el, role) {
    if (role === "AXCheckBox" || role === "AXRadioButton") {
      const on = el.localName === "input" ? el.checked : el.getAttribute("aria-checked") === "true";
      return on ? "checked" : "not checked";
    }
    if (el.localName === "select") return clean([...el.selectedOptions].map((o) => o.label).join(", "), 80);
    if (role === "AXTab") return el.getAttribute("aria-selected") === "true" ? "selected" : "";
    // With its line breaks: a list typed back as one line would stay one.
    if (role === "AXTextArea") return ((el.isContentEditable ? el.innerText : el.value) || "").trim().slice(0, 200);
    if (["AXTextField", "AXSearchField", "AXComboBox", "AXSlider", "AXColorWell"].includes(role))
      return clean(el.isContentEditable ? el.innerText : el.value, 120);
    const open = el.getAttribute("aria-expanded"), down = el.getAttribute("aria-pressed");
    if (open === "true" || open === "false") return open === "true" ? "open" : "closed";
    return down === "true" ? "pressed" : down === "false" ? "not pressed" : "";
  }

  const parentOf = (el) => el.assignedSlot || el.parentElement || el.getRootNode().host || null;
  function within(node, el) {
    for (let n = node; n; n = parentOf(n)) if (n === el) return true;
    return false;
  }

  // The element's shadow root, a closed one too: a secret field may sit in it.
  // Only these may carry one, and asking is not free on a big page.
  const HOSTS = /-|^(article|aside|blockquote|body|div|footer|h[1-6]|header|main|nav|p|section|span)$/;
  const shadowOf = (el) => el.shadowRoot || (HOSTS.test(el.localName) && el.namespaceURI === "http://www.w3.org/1999/xhtml" ? el.openOrClosedShadowRoot || globalThis.chrome?.dom?.openOrClosedShadowRoot(el) : null);

  function deepest(doc, x, y) {
    let el = doc.elementFromPoint(x, y);
    while (el && shadowOf(el)) {
      const inner = shadowOf(el).elementFromPoint(x, y);
      if (!inner || inner === el) break;
      el = inner;
    }
    return el;
  }

  // Is the point of el's frame covered in a page around that frame?
  function buried(el, x, y) {
    for (let w = el.ownerDocument.defaultView; w !== window && w.frameElement; w = w.parent) {
      const f = w.frameElement, r = f.getBoundingClientRect();
      x += r.left + f.clientLeft; y += r.top + f.clientTop;
      const hit = deepest(f.ownerDocument, x, y);
      if (hit && !within(hit, f)) return true;
    }
    return false;
  }

  // A point of the control that nothing covers, in its own frame, or null.
  function openPoint(el) {
    const w = el.ownerDocument.defaultView;
    for (const r of el.getClientRects()) {
      const l = Math.max(0, r.left), t = Math.max(0, r.top), rt = Math.min(w.innerWidth, r.right), b = Math.min(w.innerHeight, r.bottom);
      if (rt - l < 2 || b - t < 2) continue;
      for (const [fx, fy] of [[0.5, 0.5], [0.2, 0.5], [0.8, 0.5], [0.5, 0.25], [0.5, 0.75]]) {
        const x = l + (rt - l) * fx, y = t + (b - t) * fy;
        const hit = deepest(el.ownerDocument, x, y);
        if (hit && (within(hit, el) || (hit.localName === "label" && hit.control === el)) && !buried(el, x, y)) return [x, y];
      }
    }
    return null;
  }

  function visible(el) {
    return el.checkVisibility ? el.checkVisibility({ opacityProperty: true, visibilityProperty: true }) : !!el.getClientRects().length;
  }

  function dialogOf(el) {
    for (let n = el; n; n = parentOf(n)) {
      const role = n.getAttribute?.("role");
      if (n.localName === "dialog" || role === "dialog" || role === "alertdialog" || n.getAttribute?.("aria-modal") === "true") return n;
    }
    return null;
  }

  const SKIP = new Set(["script", "style", "noscript", "template", "head", "svg", "canvas", "video", "audio", "object", "embed"]);
  const BLOCK = /^(address|article|aside|blockquote|dd|details|dialog|div|dl|dt|fieldset|figcaption|figure|footer|form|h[1-6]|header|hr|li|main|nav|ol|p|pre|section|table|tbody|thead|tr|ul|br|option|summary)$/;

  function read(table) {
    const refs = [], out = [], secrets = [], frames = [];
    const unseen = new Set(); // controls out of view, by role and name
    const called = (role, n) => `${role}\n${(n.title || n.label || n.placeholder || n.help || n.id || "").toLowerCase()}`;
    // The words in page order, each with whether it is under the view. What the
    // view shows comes first when not all of it fits: a long article must not
    // push out the column beside it.
    const parts = [];
    let more = false, covered = 0, under = 0;
    const room = [MAX_TEXT, MAX_TEXT];
    const W = innerWidth, H = innerHeight;
    const say = (s) => {
      if (room[under] > 0) parts.push([s, under]), (room[under] -= s.length);
      else if (s.trim()) more = true;
    };
    const area = (r) => Math.max(0, Math.min(W, r.right) - Math.max(0, r.left)) * Math.max(0, Math.min(H, r.bottom) - Math.max(0, r.top));
    const shift = (r, dx, dy) => ({ left: r.left + dx, top: r.top + dy, right: r.right + dx, bottom: r.bottom + dy });

    function control(el, role, dx, dy) {
      if (out.length >= MAX_CONTROLS) return false;
      const at = openPoint(el);
      if (!at) return false;
      const r = shift(el.getBoundingClientRect(), dx, dy);
      // Clipped to the view, and centred on a point that is really this
      // control: the brain keeps what is in the picture and names what a click hits.
      const cx = at[0] + dx, cy = at[1] + dy;
      const hw = Math.max(1, Math.min(cx - Math.max(0, r.left), Math.min(W, r.right) - cx));
      const hh = Math.max(1, Math.min(cy - Math.max(0, r.top), Math.min(H, r.bottom) - cy));
      const el0 = { n: refs.length + 1, role, ...names(el, role), rect: [cx - hw, cy - hh, 2 * hw, 2 * hh] };
      const value = valueOf(el, role);
      if (value) el0.value = value;
      if (el.disabled || el.getAttribute("aria-disabled") === "true") el0.enabled = false;
      if (role === "AXTextField" || role === "AXSearchField") el0.single_line = true;
      const dialog = dialogOf(el);
      if (dialog) {
        el0.layer = "dialog";
        el0.dialog = clean(`${dialog.getAttribute("aria-label") || byIds(dialog, "aria-labelledby")} ${shownText(dialog)}`, 200);
      } else if (el.closest("[role=menu],[role=listbox]")) el0.layer = "menu";
      refs.push({ el, role, name: JSON.stringify(names(el, role)) });
      out.push(el0);
      say(` #${el0.n} `);
      if (el.localName === "select") say(`(choices: ${[...el.options].slice(0, 25).map((o) => clean(o.label, 40)).join(" | ")}${el.options.length > 25 ? " | ..." : ""}) `);
      return true;
    }

    function hide(el, dx, dy) {
      const r = shift(el.getBoundingClientRect(), dx, dy);
      if (area(r)) secrets.push([r.left, r.top, r.right, r.bottom]);
    }
    // What is not walked into is still in the picture.
    function hideWithin(el, dx, dy) {
      for (const root of [el, el.shadowRoot])
        for (const c of root?.querySelectorAll("*") || []) {
          if (secret(c)) hide(c, dx, dy);
          else if (c.shadowRoot) hideWithin(c, dx, dy);
        }
    }

    function walk(node, dx, dy) {
      if (node.nodeType === 3) {
        const s = node.data.replace(/\s+/g, " ");
        // A blank between two parts is a word break: without it "16, 1775" and
        // "in Bath" read "1775in". Indentation is not worth its room.
        if (s.trim() || (s && parts.length && !/\s$/.test(parts.at(-1)[0]))) say(s);
        return;
      }
      if (node.nodeType !== 1) return;
      const el = node, tag = el.localName;
      if (tag === "slot") {
        for (const c of el.assignedNodes({ flatten: true })) walk(c, dx, dy);
        return;
      }
      if (secret(el)) {
        hide(el, dx, dy);
        say(" (only the user may fill this field; if it must be filled, ask them with say and stop) ");
        return;
      }
      if (tag !== "br" && tag !== "option" && getComputedStyle(el).display !== "contents" && !visible(el)) return;
      const r = shift(el.getBoundingClientRect(), dx, dy), was = under;
      if (r.right > r.left || r.bottom > r.top) under = r.top >= H ? 1 : 0;
      enter(el, tag, r, dx, dy);
      under = was;
    }

    function enter(el, tag, r, dx, dy) {
      if (["canvas", "video", "object", "embed"].includes(tag)) covered += area(r);
      if (tag === "iframe") {
        let doc = null;
        try { doc = el.contentDocument; } catch {}
        if (doc?.body) walk(doc.body, r.left + el.clientLeft, r.top + el.clientTop);
        else if (area(r) > 2500) {
          covered += area(r);
          frames.push([r.left, r.top, r.right, r.bottom]);
          say(`\n(an embedded page that cannot be read as text, at ${Math.round(r.left)} ${Math.round(r.top)})\n`);
        }
        return;
      }
      if (tag === "img" && el.alt) say(` (image: ${clean(el.alt, 100)}) `);
      const role = roleOf(el);
      if (SKIP.has(tag) && !role) return;
      const block = BLOCK.test(tag);
      // Above the view: already scrolled past. Fixed bars are never above it.
      const past = r.bottom <= 0 && r.right > r.left && r.bottom > r.top;
      if (role && (past || r.top >= H) && unseen.size < 2000) unseen.add(called(role, names(el, role)));
      if (past && (role || !el.childElementCount)) return;
      if (block) say("\n");
      const listed = role && !past && r.top < H && area(r) > 0 && control(el, role, dx, dy);
      // A big "control" is really a part of the page: keep reading inside it.
      // One of several with this name, and this one is out of view: say so, or the
      // number of the one in view is pressed for it.
      const other = role && !past && !listed && r.top >= H && out.some((o) => called(o.role, o) === called(role, names(el, role)));
      const whole = listed && (role !== "AXButton" && role !== "AXRow" || shownText(el).length < 120);
      if (whole) hideWithin(el, dx, dy);
      if (!whole && tag !== "select" && tag !== "textarea")
        for (const c of el.shadowRoot ? el.shadowRoot.childNodes : el.childNodes) walk(c, dx, dy);
      if (other) say(" (out of view: scroll to press it) ");
      if (/^(td|th)$/.test(tag)) say(" | ");
      if (block) say("\n");
    }
    walk(document.body || document.documentElement, 0, 0);
    for (const c of out) if (unseen.has(called(c.role, c))) c.twin = true;
    let text = "", left = room[0];
    for (const [s, low] of parts) {
      if (!low) text += s;
      else if (left > 0) text += s, (left -= s.length);
      else if (s.trim()) more = true;
      else text += s;
    }
    text = text.replace(/[ \t]+/g, " ").replace(/ ?\n[\n ]*/g, "\n").trim();
    tables.set(table, refs);
    while (tables.size > KEEP_TABLES) tables.delete(tables.keys().next().value);
    const words = text.replace(/#\d+/g, "").trim().length;
    return {
      url: location.href, title: document.title, text, more, controls: out, secrets, frames,
      view: [W, H], picture: covered > 0.3 * W * H || (words < 40 && out.length < 3),
      focus: focused(), hasSecret: secrets.length > 0,
    };
  }

  function active() {
    let el = document.activeElement;
    for (;;) {
      let next = el && shadowOf(el)?.activeElement;
      if (!next && el?.localName === "iframe") { try { next = el.contentDocument?.activeElement; } catch {} }
      if (!next) return el;
      el = next;
    }
  }

  // What Return or Space would press, for the safety check. Never a value.
  function focused() {
    const el = active();
    if (!el || el === el.ownerDocument.body || el === el.ownerDocument.documentElement) return null;
    if (secret(el)) return { role: "AXSecureTextField", title: "password" };
    const role = roleOf(el);
    if (!role) return null;
    const n = names(el, role), dialog = dialogOf(el);
    const out = { role, title: [n.title, n.label, n.placeholder, n.help, n.ancestor].filter(Boolean).join(" / ") };
    if (dialog) out.context = shownText(dialog).slice(0, 200);
    return out;
  }

  // The control a line names, checked again: the page may have changed since.
  function find(table, n) {
    const ref = tables.get(table)?.[n - 1];
    if (!ref || !ref.el.isConnected || !visible(ref.el)) return { error: "stale_target" };
    // Every name it goes by: an icon button may have only a tooltip.
    if (roleOf(ref.el) !== ref.role || JSON.stringify(names(ref.el, ref.role)) !== ref.name) return { error: "stale_target" };
    if (secret(ref.el)) return { error: "secure_field" };
    if (ref.el.disabled || ref.el.getAttribute("aria-disabled") === "true") return { error: "element_disabled" };
    return ref;
  }

  function offset(el) {
    let x = 0, y = 0;
    for (let w = el.ownerDocument.defaultView; w !== window && w.frameElement; w = w.parent) {
      const f = w.frameElement, r = f.getBoundingClientRect();
      x += r.left + f.clientLeft; y += r.top + f.clientTop;
    }
    return [x, y];
  }

  const TEXTY = ["AXTextField", "AXSearchField", "AXTextArea", "AXComboBox"];

  // Where to press control n: {at: [x, y]} in the page's view, or {clicked}
  // when something covers it and it was pressed directly instead.
  function press(table, n, focusOnly) {
    const ref = find(table, n);
    if (ref.error) return ref;
    const { el, role } = ref;
    if (TEXTY.includes(role) && el.localName !== "select") {
      el.focus();
      return { done: true };
    }
    if (el.localName === "select") return { error: "element_choice" };
    if (el.type === "file" && !focusOnly) return { error: "file_choice" };
    let at = openPoint(el);
    if (!at) {
      el.scrollIntoView({ block: "center", inline: "nearest", behavior: "instant" });
      at = openPoint(el);
    }
    if (!at) {
      if (focusOnly) el.focus();
      else el.click();
      return { done: true };
    }
    const [dx, dy] = offset(el);
    const opens = /^_?(blank|new)$/i.test(el.closest("a[href]")?.target || "");
    return { at: [at[0] + dx, at[1] + dy], opens };
  }

  // Fields the browser draws itself take no typed text: their value is set, as
  // their picker would. A date may also be written day or month first where the
  // two cannot be mistaken for each other.
  const PICKERS = new Set(["date", "datetime-local", "month", "week", "time", "color", "range"]);
  const picker = (el) => el?.localName === "input" && PICKERS.has(el.type);

  function pickerValue(type, text) {
    let v = text.trim(), m;
    const two = (n) => String(n).padStart(2, "0");
    if (type === "date" && (m = v.match(/^(\d{1,2})([./-])(\d{1,2})\2(\d{4})$/))) {
      const [a, b] = [+m[1], +m[3]];
      if (a !== b && a <= 12 && b <= 12) return "";
      const [day, month] = a > 12 ? [a, b] : [b, a];
      v = `${m[4]}-${two(month)}-${two(day)}`;
    }
    if (type === "time" && (m = v.match(/^(\d{1,2}):(\d\d)\s*([ap])\.?m\.?$/i)) && +m[1] >= 1 && +m[1] <= 12)
      v = `${two((+m[1] % 12) + (m[3].toLowerCase() === "p" ? 12 : 0))}:${m[2]}`;
    if (type === "datetime-local") v = v.replace(" ", "T");
    return type === "color" ? v.toLowerCase() : v;
  }

  function choose(el, text) {
    if (el.readOnly) return { error: "element_disabled" };
    const want = pickerValue(el.type, text), was = el.value;
    const set = Object.getOwnPropertyDescriptor(el.ownerDocument.defaultView.HTMLInputElement.prototype, "value").set;
    el.focus();
    set.call(el, want);
    // The browser empties or changes what it cannot hold: put the old value back.
    const took = want && (el.type === "range" ? Number(el.value) === Number(want) : el.value === want || `${el.value}:00` === want);
    if (!took) {
      set.call(el, was);
      return { error: "value_not_accepted" };
    }
    for (const type of ["input", "change"]) el.dispatchEvent(new Event(type, { bubbles: true }));
    return { done: true };
  }
  // `type "text"` with such a field in focus; null for every other focus.
  const chooseFocused = (text) => (picker(active()) ? choose(active(), text) : null);

  // Gets control n ready for typing: focused, what it holds selected.
  function prepare(table, n, text) {
    const ref = find(table, n);
    if (ref.error) return ref;
    const { el, role } = ref;
    if (el.localName === "select") {
      const want = clean(text).toLowerCase();
      const all = [...el.options].filter((o) => !o.disabled);
      const pick = all.find((o) => clean(o.label).toLowerCase() === want) || all.find((o) => clean(o.label).toLowerCase().includes(want));
      if (!pick) return { error: "element_choice" };
      el.value = pick.value;
      pick.selected = true;
      for (const type of ["input", "change"]) el.dispatchEvent(new Event(type, { bubbles: true }));
      return { done: true };
    }
    if (picker(el)) return choose(el, text);
    if (!TEXTY.includes(role)) return { error: "not_a_field" };
    el.focus();
    if (active() !== el && !within(active(), el)) return { error: "ax_focus_failed" };
    if (el.isContentEditable) {
      const doc = el.ownerDocument, range = doc.createRange();
      range.selectNodeContents(el);
      if (el.innerText.trim() && el.innerText.length > 400) range.collapse(false); // a document: add, do not replace
      const s = doc.defaultView.getSelection();
      s.removeAllRanges();
      s.addRange(range);
    } else {
      try { el.select(); } catch {}
    }
    return { ready: true };
  }

  function scroll(x, y, dx, dy) {
    let el = deepest(document, x, y), doc = document, ox = 0, oy = 0;
    while (el?.localName === "iframe") {
      let inner = null;
      try { inner = el.contentDocument; } catch {}
      if (!inner) return { wheel: true };
      const r = el.getBoundingClientRect();
      ox += r.left; oy += r.top; doc = inner;
      el = deepest(doc, x - ox, y - oy);
    }
    for (let n = el; n; n = parentOf(n)) {
      const root = n === doc.scrollingElement, s = getComputedStyle(n);
      const canY = dy && n.scrollHeight > n.clientHeight + 1 && (root || /auto|scroll|overlay/.test(s.overflowY));
      const canX = dx && n.scrollWidth > n.clientWidth + 1 && (root || /auto|scroll|overlay/.test(s.overflowX));
      if (!canX && !canY) continue;
      const before = [n.scrollLeft, n.scrollTop];
      n.scrollBy({ left: dx, top: dy, behavior: "instant" });
      if (n.scrollLeft !== before[0] || n.scrollTop !== before[1]) return { done: true };
    }
    return { wheel: !!el && ["canvas", "embed", "object"].includes(el.localName) };
  }

  // Every place in the page with these words, in reading order: letters of any
  // case, any run of spaces, words split over tags. Not in what only the user
  // may fill, nor in what is hidden.
  function places(words) {
    const nodes = [];
    let all = "";
    const walk = (node) => {
      if (node.nodeType === 3) {
        if (node.data) nodes.push([all.length, node]), (all += node.data);
        return;
      }
      if (node.nodeType !== 1) return;
      const tag = node.localName;
      if (SKIP.has(tag) || tag === "textarea" || tag === "select" || secret(node)) return;
      if (getComputedStyle(node).display !== "contents" && !visible(node)) return;
      const block = BLOCK.test(tag) || tag === "td" || tag === "th";
      if (block) all += "\n";
      if (tag === "slot") for (const c of node.assignedNodes({ flatten: true })) walk(c);
      else if (tag === "iframe") {
        let doc = null;
        try { doc = node.contentDocument; } catch {}
        if (doc?.body) walk(doc.body);
      } else for (const c of node.shadowRoot ? node.shadowRoot.childNodes : node.childNodes) walk(c);
      if (block) all += "\n";
    };
    walk(document.body || document.documentElement);
    const quotes = (w) => w.replace(/[.*+?^${}()|[\]\\\/-]/g, "\\$&").replace(/['\u2018\u2019]/g, "['\u2018\u2019]").replace(/["\u201c\u201d]/g, '["\u201c\u201d]');
    const out = [];
    let i = 0;
    for (const m of all.matchAll(new RegExp(words.trim().split(/\s+/).map(quotes).join("\\s+"), "gi"))) {
      while (i + 1 < nodes.length && nodes[i + 1][0] <= m.index) i++;
      if (nodes[i]) out.push([nodes[i][1], m.index - nodes[i][0]]);
      if (out.length === 200) break;
    }
    return out;
  }

  let lastFind = null;
  function seek(words) {
    const all = places(words), key = `${location.href}\n${words}`;
    if (!all.length) return { error: "words_not_found" };
    const place = lastFind?.key === key ? lastFind.place % all.length : 0;
    lastFind = { key, place: place + 1 };
    const [node, offset] = all[place];
    node.parentElement?.scrollIntoView({ block: "center", inline: "nearest", behavior: "instant" });
    // A long text is taller than the view: bring the line itself in.
    const range = node.ownerDocument.createRange(), w = node.ownerDocument.defaultView;
    range.setStart(node, offset);
    range.setEnd(node, Math.min(node.length, offset + 1));
    const r = range.getBoundingClientRect();
    if (r.top < 0 || r.bottom > w.innerHeight) w.scrollBy({ top: r.top - w.innerHeight / 3, behavior: "instant" });
    return { found: all.length, place: place + 1 };
  }

  // Counts what changes in the page. background.js does the waiting: browsers
  // slow down the timers of a tab nobody looks at.
  let changed = 0;
  new MutationObserver((list) => { changed += list.length; }).observe(document, { subtree: true, childList: true, attributes: true, characterData: true });
  const changes = () => changed;

  // ------------------------------------------------------------- Firefox only
  // No trusted input there: the same events, sent by the script.
  function pointer(x, y, { button = 0, count = 1, type = "click" } = {}) {
    let el = deepest(document, x, y), w = window;
    while (el?.localName === "iframe") {
      let inner = null;
      try { inner = el.contentDocument; } catch {}
      if (!inner) return { error: "needs_real_input" };
      const r = el.getBoundingClientRect();
      x -= r.left + el.clientLeft; y -= r.top + el.clientTop; w = inner.defaultView;
      el = deepest(inner, x, y);
    }
    if (!el) return { error: "stale_target" };
    if (secret(el)) return { error: "secure_field" };
    const fire = (name, Kind, detail, buttons) =>
      el.dispatchEvent(new w[Kind](name, { bubbles: true, cancelable: true, composed: true, view: w, clientX: x, clientY: y, button, buttons, detail, pointerId: 1, isPrimary: true, pointerType: "mouse" }));
    if (type === "move" || type === "click") { fire("pointermove", "PointerEvent", 0, 0); fire("mouseover", "MouseEvent", 0, 0); fire("mousemove", "MouseEvent", 0, 0); }
    if (type === "move") return { done: true };
    for (let i = 1; i <= (type === "click" ? count : 1); i++) {
      if (type !== "up") {
        fire("pointerdown", "PointerEvent", 0, 1 << button);
        if (fire("mousedown", "MouseEvent", i, 1 << button)) el.closest("a[href],button,input,textarea,select,[tabindex],[contenteditable]")?.focus();
      }
      if (type !== "down") {
        fire("pointerup", "PointerEvent", 0, 0);
        fire("mouseup", "MouseEvent", i, 0);
        if (button === 2) fire("contextmenu", "MouseEvent", 0, 0);
        else if (button === 0 && type === "click") fire("click", "MouseEvent", i, 0);
      }
    }
    if (count === 2 && type === "click") fire("dblclick", "MouseEvent", 2, 0);
    return { done: true };
  }

  function insert(text) {
    const el = active();
    if (!el) return { error: "stale_target" };
    if (secret(el)) return { error: "secure_field" };
    const w = el.ownerDocument.defaultView;
    if (el.ownerDocument.execCommand("insertText", false, text)) return { done: true };
    if (!("value" in el)) return { error: "not_a_field" };
    const set = Object.getOwnPropertyDescriptor(w[el.localName === "textarea" ? "HTMLTextAreaElement" : "HTMLInputElement"].prototype, "value").set;
    set.call(el, el.selectionStart == null ? text : el.value.slice(0, el.selectionStart) + text + el.value.slice(el.selectionEnd));
    el.dispatchEvent(new w.InputEvent("input", { bubbles: true, data: text, inputType: "insertText" }));
    el.dispatchEvent(new w.Event("change", { bubbles: true }));
    return { done: true };
  }

  function key(k) { // {key, code, ctrlKey, altKey, shiftKey, metaKey}
    const el = active() || document.body, w = el.ownerDocument.defaultView;
    if (secret(el) && k.key.length === 1) return { error: "secure_field" };
    const init = { ...k, bubbles: true, cancelable: true, composed: true, view: w };
    const go = el.dispatchEvent(new w.KeyboardEvent("keydown", init));
    const mods = k.ctrlKey || k.altKey || k.metaKey;
    if (go && !mods) {
      if (k.key === "Enter") {
        if (el.localName === "textarea" || el.isContentEditable) insert("\n");
        else if (el.localName === "input" && el.form && !["button", "submit", "checkbox", "radio"].includes(el.type)) el.form.requestSubmit(el.form.querySelector("[type=submit],button:not([type])"));
        else if (el !== el.ownerDocument.body) el.click();
      } else if (k.key === " " && !TEXTY.includes(roleOf(el) || "")) el.click?.();
      else if (k.key === "Tab") {
        const all = [...el.ownerDocument.querySelectorAll("a[href],button,input,select,textarea,[tabindex],[contenteditable]")].filter((e) => e.tabIndex >= 0 && !e.disabled && visible(e));
        all[(all.indexOf(el) + (k.shiftKey ? -1 : 1) + all.length) % all.length]?.focus();
      } else if (k.key === "Backspace") el.ownerDocument.execCommand("delete");
      else if (k.key === "Delete") el.ownerDocument.execCommand("forwardDelete");
      else if (k.key === "PageDown" || k.key === "PageUp") w.scrollBy({ top: (k.key === "PageDown" ? 0.9 : -0.9) * w.innerHeight, behavior: "instant" });
      else if (k.key === "Home" || k.key === "End") w.scrollTo({ top: k.key === "Home" ? 0 : 1e9, behavior: "instant" });
      else if (k.key.length === 1 && TEXTY.includes(roleOf(el) || "")) insert(k.key);
    } else if (go && k.ctrlKey && k.key === "a") el.ownerDocument.execCommand("selectAll");
    el.dispatchEvent(new w.KeyboardEvent("keyup", init));
    return { done: true };
  }

  // Where the fields only the user may fill are now, and the frames of other
  // sites, which may hold one. background.js asks before and after a picture:
  // what moved or scrolled in between is not where the picture shows it.
  let scrolls = 0;
  addEventListener("scroll", () => scrolls++, { capture: true, passive: true });
  addEventListener("resize", () => scrolls++);
  // A field that moves away and comes back is where it was both times, and the
  // picture shows it elsewhere. So its way in between counts: an animation that
  // may move it, or another place in any frame the browser draws.
  const STILL = /^(color|opacity|visibility|filter|fill|stroke|cursor|\w+Color|\w+Shadow|background\w*|outline\w*|offset|computedOffset|easing|composite)$/;
  const moves = (a) => a.playState === "running" && (a.effect?.getKeyframes?.() || [{ top: 0 }]).some((k) => Object.keys(k).some((name) => !STILL.test(name)));
  function animated(el) {
    for (; el; el = parentOf(el) || el.ownerDocument.defaultView?.frameElement) if (el.getAnimations().some(moves)) return true;
    return false;
  }
  let steps = 0, watched = [], watching = 0;
  const whereabouts = () => JSON.stringify(watched.map((el) => { const r = el.getBoundingClientRect(); return [r.x, r.y, r.width, r.height]; }));
  function watch(fields) {
    watched = fields;
    if (!fields.length) return;
    const on = ++watching, until = performance.now() + 5000;
    let was = whereabouts();
    const look = () => {
      if (on !== watching) return;
      const is = whereabouts();
      if (is !== was) steps++;
      was = is;
      if (performance.now() < until) requestAnimationFrame(look);
    };
    requestAnimationFrame(look);
  }

  function spots() {
    const secrets = [], frames = [], fields = [];
    let any = false;
    const walk = (root, dx, dy) => {
      for (const el of root.querySelectorAll("*")) {
        const hidden = secret(el), frame = el.localName === "iframe";
        if (hidden) { any = true; fields.push(el); }
        if ((hidden || frame) && visible(el)) {
          const r = el.getBoundingClientRect(), box = [r.left + dx, r.top + dy, r.right + dx, r.bottom + dy];
          const seen = box[2] > 0 && box[3] > 0 && box[0] < innerWidth && box[1] < innerHeight && r.width && r.height;
          if (hidden && seen) secrets.push(box);
          if (frame) {
            let doc = null;
            try { doc = el.contentDocument; } catch {}
            if (doc?.documentElement) walk(doc, box[0] + el.clientLeft, box[1] + el.clientTop);
            else if (seen && r.width * r.height > 2500) frames.push(box);
          }
        }
        const inner = shadowOf(el);
        if (inner) walk(inner, dx, dy);
      }
    };
    walk(document, 0, 0);
    const moving = fields.some(animated);
    watch(fields);
    return { secrets, frames, any, scrolls, moving, steps };
  }

  // "frame": the focus is in a frame of another site, which only the browser can look into.
  const secretFocused = () => { const el = active(); return el?.localName === "iframe" || el?.localName === "frame" ? "frame" : !!el && secret(el); };
  const secretAt = (x, y) => { const el = deepest(document, x, y); return !!el && secret(el); };
  const signature = () => `${location.href}|${document.body?.innerText.length}|${document.getElementsByTagName("*").length}|${scrollY}`;
  globalThis.__fallingFast = { read, spots, press, prepare, chooseFocused, scroll, seek, changes, pointer, insert, key, secretFocused, secretAt, signature,
    anySecret: () => !!document.querySelector("input[type=password],input[autocomplete^=cc-],input[autocomplete=one-time-code]") };
})();
