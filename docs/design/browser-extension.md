# Browser extension: design

Status: steps 1 and 3 built, step 2 in part. 22 December 2026.

## Goal

Falling Fast works in browser tabs of its own while the person keeps using the
same computer, mouse and browser. It should be fast, cheap in tokens and good
enough to trust. Chrome, Edge and Firefox first, on Linux and Windows.

Not in this version: Safari and phones.

## What it feels like

1. Click the Falling Fast button. A side panel opens.
2. Type a request, for example "compare the three cheapest flights".
3. Tabs open in a group called Falling Fast, behind the tab in use. It opens as
   many as it needs. They stay open when it is done, so the result can be read;
   one click in the panel closes them.
4. Questions (send, pay, delete) appear in the panel. The mouse, the keyboard
   and the front tab are never taken.

**Watching.** The panel shows the picture the brain got last, and its tabs. A
click goes to that tab. With Follow along on, the tab it works in comes to the
front; it is off at first.

**Tabs already open.** The panel lists them. Turning one on hands it over: it can
be read and acted in until it is taken back. It is never closed, and tabs that
were not handed over are out of reach.

**From the tray.** Browser is one of the tray's modes. The brain gives the
request to a helper in the browser and shows what it says, asks and used on the
tray's own card. Nothing of the screen is captured for it. The extension stays
connected with its panel closed. When Falling Fast is not running, the bridge
waits and looks for it each second.

Other AIs (a director such as Claude Code) can hand it work through MCP, once the
user allows that in the panel.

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
- **Element numbers, not coordinates**, so a small or local text model can do
  the work. Dexter only aims a mouse, so it is not needed here.
- **Positions only where they help.** Without a picture, only controls that read
  the same carry one. Five public pages, 22 December 2026, tokens for the page
  part of a turn with a Qwen tokenizer: Wikipedia 3,277 to 2,688, Hacker News
  3,981 to 3,102, Arch packages 3,233 to 2,894, MDN 2,346 to 1,912, Python docs
  1,368 to 1,193.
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

## What the tests showed

22 December 2026, on Linux, with the real bridge and brain and a scripted model
(so no model time is in these numbers). All cases pass in Chromium 1243 (hidden
and with a window), Edge 155 and Firefox 162: a form filled in behind the front
tab took about 1.5 s including 25 bits of typing in the front tab, which kept all
of them. Not checked yet: KDE, Windows, real sites, and token counts with a real
model.

What we learned:

- A hidden tab's own timers are slowed down by the browser (Firefox: once a
  second), so the background script does all waiting.
- Chromium reports the tab in front as the opener of a page's new tab. The
  `webNavigation` event names the real one.
- Firefox puts an idle extension to sleep. Its tabs and the conversation are kept
  in session storage.

Several tasks side by side: each helper in the panel is a session of its own
with the brain, over a bridge of its own, with its own tabs, group, queue of
commands and questions. A tab belongs to one helper at most. Three at once, as
in the tray, because each one costs model calls. What they share is the list of
learned requests, the sites never to touch, and Follow along, which follows the
helper the panel shows.

Tasks from other AIs: `run_task` with `place: "browser"` goes to the brain, which
asks the extension with `handover.request`. The extension answers from the helper
that has a tab ready, and the brain starts the task there like any MCP task: not
as the user, so it is never learned and never repeated without the model. The
switch is the user's and lives in the extension, not in the brain, so no other
program can turn it on. With it on, the extension reconnects by itself, so it
works with the panel closed.

Known limits: Chrome and Edge show a "started debugging this browser" bar while
it works. In Firefox the clicks and keys are made by a script, so some sites
ignore them, and alert boxes have to be answered by hand. Extensions cannot act on browser settings pages or the web store.

**From the stores.** `browser/stores.py` holds the page and the id each store
gives the extension. With a page, the tray shows one button, and
`fallingfast browser add NAME` opens it in that browser, not in the usual one.
The browser asks before it adds anything. The ids are let in at both locks: the
browser's list and the bridge's own check. The panel asks once, before anything
is read, if what it reads may go to the AI; a task from the tray or another AI
is refused until then. The stores want that, and Firefox asks it by itself.

## Build order

1. Bridge, side panel and one task in one hidden tab, on Chromium, with tests
   against local pages.
2. Many tabs and several tasks side by side (done); screenshots only when
   needed (done); token counts with and without them.
3. Firefox. Edge check.
4. Handing work over from MCP and the tray (done); installer steps; store packages.
