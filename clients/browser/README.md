# Falling Fast in your browser

A side panel for Chrome, Edge and Firefox. You type what you want, and it works in tabs of its own behind the one you are using.

It is an early version: you load it by hand, and it is not in the stores yet. Once it is, the same place in Settings shows one button, **Add to Chrome**, instead of the steps. [What that waits for](../../docs/publishing.md).

## Install

You need Falling Fast [on this computer](../../README.md#install), with a model picked.

**1. Open each browser you want to use it in once**, so it has a profile.

**2. Connect them:** in the Falling Fast tray, open **Settings**, find **Browser** and press **Set up**. It shows the steps for each browser, with buttons to copy what you need.

Without the tray app, this does the same:

```bash
fallingfast browser install
```

It prints a folder for each browser. With the AppImage, the command is `./FallingFast.AppImage browser install` (use the name of your file).

**3. Add the extension:**

| Browser | Steps |
|---|---|
| Chrome | Open `chrome://extensions`, turn on **Developer mode**, press **Load unpacked** and pick the folder it shows |
| Edge | The same at `edge://extensions` |
| Firefox | Open `about:debugging#/runtime/this-firefox`, press **Load Temporary Add-on** and pick the `manifest.json` it shows. Firefox forgets it when it closes, until we have a signed package |

The folder is hidden in file pickers, so paste its path. On Linux, press **Ctrl+L** first.

**4.** Open Falling Fast, then click its button in the browser. Before the first task it says what goes to the AI. **Agree and start** does both.

**After an update of Falling Fast:** quit it and open it again, run step 2 again, then press **Reload** on the extensions page.

**Not supported:** browsers installed as a Flatpak or snap. They keep other programs out, so the extension cannot reach Falling Fast.

## Use it

- **Start** a request in the box. Its tabs open in a purple group called Falling Fast, behind yours.
- **Watch:** the panel shows what it sees. Click the picture or a tab's name to go there. **Follow along** brings the tab it works in to the front.
- **Another** starts a task beside the one that runs, up to three. Each has its own tabs, tab group, conversation and questions, and cannot touch the others' tabs. An orange dot means it waits for you. **×** closes a task and the tabs it opened.
- **Your open tabs:** press **Use this tab**, or open **Let it use your open tabs** and turn on the ones you want. **Take back** ends that. It never closes your tabs.
- **From the tray:** pick **Browser** in the Falling Fast tray, then type or say what you want. It runs in tabs of its own, with this panel closed too. If Falling Fast was not running, the extension connects by itself a second or two after you open it. A follow-up goes on in the same tabs. A question shows in the tray and here, and the first answer counts. To end this, turn off **Take tasks from the tray** under **Tray and other AIs**.
- **Other AIs:** turn on **Let other AIs hand it tasks**, and an AI that uses Falling Fast over [MCP](../../docs/manual.md#tasks-in-your-browser) can start tasks here, each in tabs of its own. Off until you turn it on. The panel still asks you first before it sends, pays or deletes.
- **Change your mind:** type while it works and press **Add** ("actually, only the direct trains"). It reads that before its next step and drops what it had planned. If it was asking you something, that question closes without a Yes.
- **Stop** (the same button with an empty box) ends the task at once.
- When it is done, its tabs stay open so you can read them. **Close the ones it opened** tidies up.

## Requests it can repeat

After a task goes well, the panel can offer to keep how it did it: "Next time I can do this without the model", with **Keep** and **No**. Nothing is saved before you press **Keep**. **No** lasts for this session only.

Next time you ask for the same thing, the panel repeats the steps with no model call. Other words may fill the places you typed, as long as at least 3 words of the request stay the same. The address it opened is a step, and only its site and path are kept. Anything after a `?` is kept only when it holds words from your request.

- **Keep what works without asking** saves them by itself. It is off until you turn it on. Each kept request then shows "Learned" with a **Forget it** button.
- **What it learned** lists the kept requests. You can rename one, turn it off, or press **Forget**. The switch at the top turns all of it off.

The list is stored on this computer only, in `~/.fallingfast/learned.json`. The panel still asks before it sends, pays or deletes, every time, including when it repeats steps. If the page changed, the model takes over from that step.

## What it may do

- It uses your own browser, so it is signed in wherever you are.
- It asks in the panel before it sends, pays or deletes. It asks even if you turned questions off in the tray.
- It never reads or fills password, card or one-time code fields, and blacks them out in pictures.
- **Sites it must never touch** keeps it away from the sites you list.
- What it reads goes to the model you picked, as with the rest of Falling Fast. With a local model it stays on your computer. [Privacy](store/privacy.md)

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

The extension is in [`src/fallingfast/browser/extension`](../../src/fallingfast/browser/extension), so that every package brings it. `python3 clients/browser/build.py` packs it for the stores, and [`store`](store) has the text and pictures for them.

| File | Does |
|---|---|
| `extension/background.js` | Up to three helpers: each one's conversation with the brain, its tabs, and running each line |
| `extension/page.js` | Reads a page as text and numbered controls, and acts on them |
| `extension/input.js` | Real clicks and keys in Chrome and Edge, scripted ones in Firefox |
| `extension/panel.*` | The side panel |
| [`fallingfast/browser`](../../src/fallingfast/browser) | The bridge between the browser and the brain, and its installer |
| [Design](../../docs/design/browser-extension.md) | Why it is built this way |
