# Browser extension: design

Status: proposed, not built. 22 December 2026.

## Goal

Falling Fast works in browser tabs of its own while the person keeps using the
same computer, mouse and browser. It should be fast, cheap in tokens and good
enough to trust. Chrome, Edge and Firefox first, on Linux and Windows.

Not in this version: Safari, phones, and taking over tabs the person opened
(unless they hand one over).

## What it feels like

1. Click the Falling Fast button. A side panel opens.
2. Type a request, for example "compare the three cheapest flights".
3. Tabs open in a group called Falling Fast, behind the tab in use. It opens as
   many as it needs and closes its own when done, unless asked to keep them.
4. Questions (send, pay, delete) appear in the panel. The mouse, the keyboard
   and the front tab are never taken.

Other AIs (a director such as Claude Code) can hand it work through MCP too.

## How it works

    side panel + background script  (the extension)
              | native messaging: only this extension may start it
    fallingfast browser-host        (a small bridge, no keys in it)
              | the brain's private control channel, as MCP uses today
    the brain                       (planner, safety gate, spend limit, Activity)

The extension is one more client of the same brain, so the safety gate, the
daily limit, usage counts and the choice of local or cloud model apply as they
are. A browser session never needs the lock on the real mouse, so it runs
beside desktop tasks and beside other browser tasks.

| Part | Chrome and Edge | Firefox |
|---|---|---|
| Click and type | `chrome.debugger`: real input events | page script: some sites ignore it |
| Read the page | page script, as a list of named elements | the same script |
| Screenshot of a hidden tab | `Page.captureScreenshot` | `tabs.captureTab` |

## Saving tokens

- **Text first.** Each turn sends the list of elements and the page's text.
  A screenshot goes along only when the page has little text (maps, canvases)
  or the planner asks for one.
- **Only what changed** since the last turn, when that is smaller.
- **Element numbers, not coordinates**, so a small or local text model can do
  the work. Dexter only aims a mouse, so it is not needed here.
- Checked on this computer without a model: focusing or typing one line into
  an ordinary field, as on Linux today.

## Safety

- The brain keeps refusing connections from web pages. Nothing new listens on
  the network; the browser starts the bridge and only for this extension's id.
- Text on a page is content, never instructions. The gate's rules on sending,
  paying, deleting, passwords and dangerous addresses stay in force.
- Password fields are never read, listed or shown in a screenshot.
- It uses the person's own signed-in browser. A list of sites it must never
  touch starts with nothing in it and is one click away in the panel.
- Stop in the panel, or closing the tab group, ends the task at once.

## Approaches considered

| Approach | For | Against |
|---|---|---|
| **Extension + native bridge (chosen)** | signed-in browser, hidden tabs, nothing listening | an installer step per browser |
| Extension + local web socket | no installer step | opens the brain to anything in a browser; needs pairing codes |
| Separate automated browser | full control, no extension | not signed in; another browser to download |

## What a test showed

Chromium 1243 build of Playwright, headless, 22 December 2026, one run: in a tab
that was never in front, a click took 14 ms, typing 3 ms, submitting 6 ms and a
screenshot 28 ms. All events were real (`isTrusted`), and the front tab stayed in
front and kept the typing that went on in it. Still to check: a visible browser
on KDE and Windows, Edge, and Firefox.

Known limits: Chrome and Edge show a "started debugging this browser" bar while
it works, and extensions cannot act on browser settings pages or the web store.

## Build order

1. Bridge, side panel and one task in one hidden tab, on Chromium, with tests
   against local pages.
2. Many tabs and several tasks side by side; screenshots only when needed;
   token counts with and without them.
3. Firefox. Edge check.
4. Handing work over from MCP and the tray; installer steps; store packages.
