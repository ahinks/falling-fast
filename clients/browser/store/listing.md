# Store listing

Text to paste into the stores. The Edge store does not allow the names of other browsers, so there are none here.

## Name

Falling Fast

## Short description

This one comes from the manifest, so there is nothing to paste:

> Falling Fast works in browser tabs of its own while you keep working in yours.

## Description

> Tell Falling Fast what you want, and it does it in browser tabs of its own. You keep working in yours.
>
> It needs the free Falling Fast app for Windows or Linux on the same computer. The app holds your settings and talks to the AI model you pick, which can be one that runs on your own computer. Get the app at https://github.com/ahinks/falling-fast
>
> What it does
> • Opens pages, reads them, fills in forms and clicks, in a tab group of its own.
> • Shows you live what it sees, in a side panel.
> • Works on up to three tasks side by side.
> • Remembers how it did a task, if you want, and repeats it without the model.
>
> You stay in charge
> • It asks you before it sends, pays or deletes.
> • It touches your own tabs only when you hand them over.
> • It does not read or fill password, card or one-time code fields.
> • You can list sites it must never touch.
> • Stop ends the task at once.
>
> What it reads goes to the AI models you set up in the app. If that is an online service, that service gets it. With a model on your own computer it stays there. There are no ads and no tracking.
>
> While it works, your browser shows a bar that says Falling Fast is debugging it. That is how it clicks and types. Close the bar and the task stops.
>
> Falling Fast is open source.

## Category

Productivity. In the Chrome Web Store it may be called Workflow and planning, or Tools.

## Language

English

## Search terms (Edge, at most 7)

ai agent, browser automation, side panel, fill in forms, local ai, assistant, tabs

## Links

| Field | Link |
|---|---|
| Website | https://github.com/ahinks/falling-fast |
| Support | https://github.com/ahinks/falling-fast/issues |
| Privacy policy | https://github.com/ahinks/falling-fast/blob/main/clients/browser/store/privacy.md |

## Pictures

| File | For |
|---|---|
| `screenshot-1.png`, `screenshot-2.png` (1280 x 800) | Screenshots, both stores |
| `logo-300.png` (300 x 300) | Extension logo, Edge |
| `tile-440x280.png` | Small promotional tile. Optional |

They show the real extension on made-up pages. Make them again with:

```bash
STORE=clients/browser/store node clients/browser/tests/e2e.mjs
```

## Notes for the people who test it

Paste this into **Notes for certification** (Edge) and **Test instructions** (Chrome). They need the app to try it, so send the extension in only after a release of the app that knows the store's id.

> The extension needs the Falling Fast app on the same Windows or Linux computer.
> 1. Install the app from https://github.com/ahinks/falling-fast/releases/latest and open it.
> 2. Pick a model in Settings. A free one on the same computer works, for example with Ollama.
> 3. In Settings, find Browser and press Set up. This lets the browser talk to the app.
> 4. Click the extension's button. The side panel opens and says Ready.
> 5. Type "Open example.com and tell me what it says", read the notice and press Agree and start.
> Without the app the panel opens and says what is missing.
