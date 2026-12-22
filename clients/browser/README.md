# Falling Fast in your browser

A side panel for Chrome, Edge and Firefox. You type what you want, and it works in tabs of its own behind the one you are using.

It is an early version: you load it by hand, and it is not in the stores yet.

## Install

You need Falling Fast [on this computer](../../README.md#install), with a model picked.

**1. Connect your browsers** (once):

```bash
fallingfast browser install
```

**2. Pack the extension:**

```bash
python3 clients/browser/build.py
```

**3. Add it to your browser:**

| Browser | Steps |
|---|---|
| Chrome | Open `chrome://extensions`, turn on **Developer mode**, press **Load unpacked** and pick `clients/browser/dist/chrome` |
| Edge | The same at `edge://extensions` |
| Firefox | Open `about:debugging#/runtime/this-firefox`, press **Load Temporary Add-on** and pick `clients/browser/dist/firefox/manifest.json`. Firefox forgets it when it closes, until we have a signed package |

**4.** Open Falling Fast, then click its button in the browser.

## Use it

- **Start** a request in the box. Its tabs open in a purple group called Falling Fast, behind yours.
- **Watch:** the panel shows what it sees. Click the picture or a tab's name to go there. **Follow along** brings the tab it works in to the front.
- **Your open tabs:** press **Use this tab**, or open **Let it use your open tabs** and turn on the ones you want. **Take back** ends that. It never closes your tabs.
- **Stop** ends the task at once.
- When it is done, its tabs stay open so you can read them. **Close the ones it opened** tidies up.

## What it may do

- It uses your own browser, so it is signed in wherever you are.
- It asks in the panel before it sends, pays or deletes. It asks here even if you turned questions off in the tray.
- It never reads or fills password, card or one-time code fields, and blacks them out in pictures.
- **Sites it must never touch** keeps it away from the sites you list.
- What it reads goes to the model you picked, as with the rest of Falling Fast. With a local model it stays on your computer.

## Good to know

- Chrome and Edge show a bar saying Falling Fast "started debugging this browser" while it works. That is how it clicks and types for real. Closing the bar stops the task.
- Firefox has nothing like that for extensions. Clicks and typing are made by a script there, so some sites ignore them, and you answer a page's alert boxes yourself.
- Browsers do not let extensions work in their settings pages or stores.

## Test

Every test runs the real extension, bridge and brain against pages on this computer. The model is scripted, so it needs no key.

```bash
cd clients/browser/tests && npm ci && npx playwright install chromium
```

```bash
node clients/browser/tests/e2e.mjs
```

```bash
FIREFOX=firefox node clients/browser/tests/firefox.mjs
```

`HEADED=1` shows the window and `BROWSER=/usr/bin/microsoft-edge` tests Edge. They need the brain in `.venv` (`make venv`).

## Files

| File | Does |
|---|---|
| `extension/background.js` | The conversation with the brain, its tabs, and running each line |
| `extension/page.js` | Reads a page as text and numbered controls, and acts on them |
| `extension/input.js` | Real clicks and keys in Chrome and Edge, scripted ones in Firefox |
| `extension/panel.*` | The side panel |
| [`fallingfast/browser`](../../src/fallingfast/browser) | The bridge between the browser and the brain, and its installer |
| [Design](../../docs/design/browser-extension.md) | Why it is built this way |
