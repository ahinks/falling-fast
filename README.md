<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/falling-fast-logo-dark.png">
    <source media="(prefers-color-scheme: light)" srcset="assets/falling-fast-logo-light.png">
    <img src="assets/falling-fast-logo-light.png" alt="Falling Fast" width="380">
  </picture>
</h1>

<p align="center"><b>Talk, it clicks. A voice and screen assistant in your system tray, for KDE Plasma and Windows, with any AI model.</b></p>

<p align="center">
  <a href="https://github.com/ahinks/falling-fast/actions/workflows/ci.yml"><img src="https://github.com/ahinks/falling-fast/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-6d28d9" alt="License: MIT"></a>
  <img src="https://img.shields.io/badge/Arch%20%2F%20CachyOS-preview-6d28d9" alt="Arch Linux and CachyOS: preview">
  <img src="https://img.shields.io/badge/Windows-preview-6d28d9" alt="Windows: preview">
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/falling-fast-hero-dark.png">
    <source media="(prefers-color-scheme: light)" srcset="assets/falling-fast-hero-light.png">
    <img src="assets/falling-fast-hero-light.png" alt="The words Talk, it clicks, next to a file manager. Someone said Open the invoice from March; the purple Falling Fast drop is on that file, and the Falling Fast popover shows the task as Working.">
  </picture>
</p>

Hold **Ctrl+Space**, say what you want, let go. Falling Fast looks at your screen, does the steps in your apps, and asks before anything you cannot undo.

It runs up to three assistants at once, works with the AI you pick, and shows what every request used.

**It makes AI computer use cheaper.** A job of 60 orders on a website cost **$0.06** with a small model inside Falling Fast, $1.12 with the same model alone and $0.57 with a big one alone. It does not save in every case: [what it saves, and when it does not](#what-it-saves).

Its brain started from [Freefall](https://github.com/walidboulanouar/freefall), an open source agent for the Mac. [Credits](#credits)

> [!IMPORTANT]
> **This is a preview.** The automatic tests pass, but nobody has finished the [real desktop checklist](clients/tray/CHECKLIST.md) yet, on KDE or on Windows. Drive mode, which moves your real mouse, stays locked until that is done.

**Jump to:** [Install](#install) · [First five minutes](#first-five-minutes) · [Use it from another AI (MCP)](#use-it-from-another-ai-mcp) · [Features](#features) · [How it works](#how-it-works) · [What it saves](#what-it-saves) · [Token use](#token-use-and-speed) · [Safety](#safety) · [Compared](#compared) · [Credits](#credits)

## Install

| Your computer | What you get today | How |
|---|---|---|
| **Arch Linux, CachyOS** | The tray app, the command line and the brain, in one package | The three commands below |
| **Windows 10 and 11** | An installer (MSI) with the tray app and everything it needs. Nothing to build | [Download and double-click](#windows) |
| **Other Linux** | The tray app, built from source with Qt 6.8 or newer | [Tray app](clients/tray/README.md#build-and-test) |
| **Mac** | Not supported. Freefall, the project we started from, has a Mac app | [Freefall](https://github.com/walidboulanouar/freefall) |

### Windows

1. Download [`FallingFast-windows-x64.msi`](https://github.com/ahinks/falling-fast/releases/latest/download/FallingFast-windows-x64.msi).
2. Double-click it. It is not signed yet, so Windows warns about it: choose **More info**, then **Run anyway**.
3. Open **Falling Fast** from the Start menu.

> [!NOTE]
> The link works once the first release is published. Until then, sign in to GitHub, open the newest [run with a green check](https://github.com/ahinks/falling-fast/actions/workflows/ci.yml?query=branch%3Amain+is%3Asuccess), download `FallingFast-windows-x64-msi` at the bottom of its page and unzip it.

### Arch Linux and CachyOS

```bash
git clone https://github.com/ahinks/falling-fast
cd falling-fast/clients/linux/packaging/arch
makepkg -si
```

It installs about 180 MB, most of it its own copy of Python. [Package details](clients/linux/packaging/arch/README.md).

## First five minutes

1. Open **Falling Fast** from the app menu. A purple drop appears in the tray.
2. Settings opens by itself. Pick a model and paste its key, or pick a model that runs on your own computer.
3. Press **Check now** at the top of Settings. It tries your model, your browser, your voice and your pointer, says what is ready, and takes you to what is not.
4. Tap **Ctrl+Space** and type `scroll down`. You are in **Dry run**: it shows what it would do and clicks nothing.
5. Hold **Ctrl+Space** and say something harder, like "find the invoice from March and open it".
6. When you trust it, switch to **Background**.

To stop everything at any time, press **Super+Esc** (Win+Esc on Windows). KDE Plasma keeps Super+Esc for System Monitor, so there the stop key is **Super+Alt+Esc** unless you change it in System Settings.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/falling-fast-popover-dark.png">
    <source media="(prefers-color-scheme: light)" srcset="assets/falling-fast-popover-light.png">
    <img src="assets/falling-fast-popover-light.png" alt="The Falling Fast popover with a field to ask, the five modes and three assistants: one working, one waiting for approval, one done." width="760">
  </picture>
</p>

> The pictures on this page are drawn from the app's own interface code, with made-up requests and numbers. They are not photos of a finished run.

## Use it from another AI (MCP)

**Only here for this? You can skip the rest of the page.** Falling Fast is also an MCP server: it gives eyes, hands and safety checks to an AI you already use. Any app that speaks MCP can use it, with any model behind it, in the cloud or on your own computer.

**1. Install Falling Fast** ([above](#install)) and keep it open. It is what sees the screen, clicks and asks you first. Without it, other AIs only get a dry run.

**2. Add it to your AI**

| Your AI | How |
|---|---|
| **Claude Code** | `claude mcp add --scope user fallingfast -- fallingfast mcp` |
| **Codex** | `codex mcp add fallingfast -- fallingfast mcp` |
| **Gemini CLI** | `gemini mcp add -s user fallingfast fallingfast mcp` |
| **VS Code** | `code --add-mcp '{"name":"fallingfast","type":"stdio","command":"fallingfast","args":["mcp"]}'` |
| **Hermes** | `hermes mcp add fallingfast --command fallingfast --args mcp` |
| **Claude Desktop** | Settings, Developer, Edit Config. Paste the block below and restart it |
| **LM Studio** | Program, Install, Edit mcp.json. Paste the block below |
| **Cursor** | Paste the block below in `.cursor/mcp.json` in your project |
| **Any other** | Give it the command `fallingfast` with the argument `mcp` |

```json
{ "mcpServers": { "fallingfast": { "command": "fallingfast", "args": ["mcp"] } } }
```

**On Windows**, use the copy buttons in Settings, under **Other AIs**: they fill in the full path, which these apps need there. **Apps that want a web address** instead of a command get one from the same page: turn on **HTTP server for other apps**. It answers only on your own computer and only with its token, so web apps such as ChatGPT cannot reach it. **If the command is not found**, write its full path instead (`command -v fallingfast` shows it).

**3. Add the skill.** It is one file that teaches your AI to use this well: hand over whole jobs, work in the browser side by side, wait without asking again and again, and look at a picture only when words are not enough.

| Your AI | How |
|---|---|
| **Claude Code** | Settings, Other AIs, **Add the skill to Claude Code** |
| **Codex, Gemini CLI, VS Code** | Copy the folder [`skills/falling-fast`](skills/falling-fast) into `~/.agents/skills/` |
| **Hermes** | `hermes skills install ahinks/falling-fast/skills/falling-fast` |
| **Claude Desktop** | Zip that folder and upload it as a skill |
| **No skills?** | Paste [the file](skills/falling-fast/SKILL.md) into its instructions |

For Codex, Gemini CLI and VS Code, these two lines do it on Linux, without the rest of the project:

```bash
mkdir -p ~/.agents/skills/falling-fast
curl -fsSLo ~/.agents/skills/falling-fast/SKILL.md https://raw.githubusercontent.com/ahinks/falling-fast/main/skills/falling-fast/SKILL.md
```

**4. Ask it.** For example: "Use Falling Fast to clear my finished downloads in Firefox."

**It can work in two ways, and your AI may mix them:**

| | Hand the job over | Steer it itself |
|---|---|---|
| **What happens** | Your AI says what it wants once. A small or local model you picked in Falling Fast does the steps | Your AI reads a list of buttons and fields, and says which to press |
| **Extra key or model** | A local model (free) or a cheap cloud one | **None** |
| **Your AI needs vision** | No | No, in apps that name their buttons. Turn on Private or Background |
| **What your AI reads** | About 113 tokens for a browser task, instead of 4,983 | A short list at every step |
| **Best for** | Longer jobs, and up to three browser tasks at once | One or two steps, or no second model |

You stay in charge either way. Falling Fast asks you, not the other AI, before it sends, pays or deletes. Working in your browser is off until you allow it in the side panel.

We tested the server with a real MCP client, a real window on Linux and no key at all. We have not run every app in the tables: those lines follow each app's own documentation. [All tools and details](docs/manual.md#use-it-from-other-agents-mcp)

## Features

**Talk or type**
- **Push to talk.** Tap Ctrl+Space to type, hold it to speak. Speech needs an OpenAI key, DeepSeek as your model, or [a speech model on your own computer](docs/manual.md#decision-and-speech-models). Replies can be read aloud by your desktop's own voice.
- **Or no key at all.** Turn on **Listen for "hey falling fast"** and just say it, then your request. Off by default. The listener runs on your computer, and nothing you say before the phrase leaves it. [How it does in tests](docs/manual.md#wake-phrase-hey-falling-fast)
- **Ask about one part of the screen.** Press the corner button in the ask field, drag a box, then type or say your question. The model gets only that part, not the whole screen.
- **Keep an answer.** A long answer stays on its card. Read all of it, copy it, or press **Save** for a text file in Documents. "Save the answer" works too, without a model.
- **Three assistants.** Say "meanwhile" to start another request while the first one works. Only one can use your mouse and keyboard at a time.
- **Change your mind while it works.** Say "actually, the blue one" or "use Firefox instead". It reads that before its next step and drops what it had planned. In the browser panel, type it and press **Add**.
- **Instant commands.** "Scroll down", "type hello world", "open Files" and "what is 15 percent of 80" run without asking the main AI model. "Open" takes any app in your menu, by its name.
- **Saved workflows.** Save steps you repeat and run them by name, again without the main model.
- **"Undo that".** Right after a task, it unticks a box it ticked, or takes out text it typed into an empty field, without a planning call, and reads the field to check. In the tray this needs **Private**. It cannot take back a send, a delete, a payment or a button press, and it says so. [What it covers](docs/manual.md#undo-that)

**Does it again without the model**
- **It can keep what worked.** After a task goes well, the card shows the steps and asks. Press **Keep**, and next time the same request repeats them with no planning call, so it is faster and uses fewer tokens.
- **Other words fit too.** Keep "find the invoices from March" and "find the invoices from April" works as well.
- **Or let it learn by itself.** Turn on **Keep what works without asking**. It is off until you do. Each one it keeps has a **Forget it** button.
- **It never guesses.** If the page or app looks different, your model takes over from that step. Sending, paying and deleting still ask, every time.

It works in the browser, and in the tray when **Private** is on. A request that ends in an answer still needs one model call to read the screen. [How it works](docs/manual.md#requests-it-can-repeat)

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/falling-fast-learn-dark.png">
    <source media="(prefers-color-scheme: light)" srcset="assets/falling-fast-learn-light.png">
    <img src="assets/falling-fast-learn-light.png" alt="The Falling Fast popover. The first card finished Find the invoices from March and offers to keep its three steps, with Keep and No. The second card did the same for April and says Replayed." width="600">
  </picture>
</p>

**Works in your browser while you do something else**
- **A side panel for Chrome, Edge and Firefox.** It opens tabs of its own behind yours and works there. Your mouse, your keyboard and the tab in front stay yours.
- **Ask from the tray, by typing or by voice.** Pick **Browser** there and your request runs in a tab of its own, with the panel closed too. The answer and any question show in the tray, and nothing of your screen is captured for it.
- **Up to three tasks side by side.** Each has its own tabs, its own tab group and its own questions. One can wait for your answer while the others work on.
- **Come back when you like.** A question you missed waits in the tray instead of ending the job, a notification says when a job ended, and Activity keeps the answer. [How it works](docs/manual.md#while-you-do-something-else)
- **Watch or ignore it.** The panel shows a live picture of what it does and a list of its tabs. Click one to go there, or turn on Follow along.
- **Your open tabs, when you say so.** Turn on a tab in the panel and it can work in that one too. It never closes your tabs and cannot reach the others.
- **Other AIs can use it too, if you allow it.** Claude Code or Hermes plans, and hands browser tasks to the panel. Each gets tabs of its own, and the panel still asks you before it sends, pays or deletes. Off until you turn it on.
- **Text first.** It reads pages as text and sends the model a picture only when the text says too little. On a long page it jumps straight to the words it needs, instead of scrolling and reading every part.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/falling-fast-browser-dark.png">
    <source media="(prefers-color-scheme: light)" srcset="assets/falling-fast-browser-light.png">
    <img src="assets/falling-fast-browser-light.png" alt="The Falling Fast popover with Browser chosen. One request found the cheapest train and offers to copy or save the answer, while a second one waits for a yes before it presses Send." width="600">
  </picture>
</p>

The picture below shows the real panel with example pages and a scripted model. It is an early version that you [load by hand](clients/browser/README.md). In Firefox some sites ignore its clicks, because Firefox gives extensions no real mouse or keyboard input.

<p align="center">
  <img src="assets/falling-fast-browser.png" alt="Someone writes in their own tab while the Falling Fast side panel shows two tasks, and a live picture of another tab where it compared prices." width="860">
</p>

**Works in other apps on a desktop of its own (Linux and Windows)**
- **Your screen stays yours.** Pick **Background**, turn on **Own desktop**, and it opens apps on a separate desktop that you do not see. Your mouse, your focus and your windows are left alone.
- **Watch it when you want.** The popover shows a small live picture. Click it for a large one.
- **It jumps to what it needs.** In a long list it goes straight to "Invoice 2087" instead of scrolling and paying for another look each time. In a list of 200 that took about a second on Linux and under a tenth of a second on Windows, in our test apps.
- **Several at once.** Each assistant gets its own desktop, so nobody waits for the mouse.
- **What it is not.** It is not a sandbox: apps there use your files. Turning it off closes its apps, saved or not. An app that allows one copy, like your open browser, cannot open there too.

It is new and off until you turn it on. On a Linux test machine, ten everyday apps passed [29 of 30 runs](BENCHMARKS.md#everyday-linux-apps-on-a-desktop-of-its-own), from KCalc and Kate to LibreOffice Calc, with the steps written beforehand. On Windows it is tested with classic Notepad and small test apps. Nobody has used it on their own computer yet. Linux needs two small packages, or on KDE Plasma just what Plasma already has (experimental). Windows needs nothing. Windows has [more limits](docs/manual.md#a-desktop-of-its-own): no Store apps, no shortcuts, no dragging.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/falling-fast-desktop-dark.png">
    <source media="(prefers-color-scheme: light)" srcset="assets/falling-fast-desktop-light.png">
    <img src="assets/falling-fast-desktop-light.png" alt="The Falling Fast popover with Own desktop on. A small live picture shows a text editor where it types a packing list." width="600">
  </picture>
</p>

**Any AI, including your own**
- **Cloud models.** OpenAI, Anthropic, Gemini, OpenRouter and DeepSeek, with your own key.
- **Local models.** Ollama, LM Studio, vLLM or any OpenAI-compatible server.
- **Local first, cloud only when stuck.** Let a free model on your own computer do the work, and choose a stronger one that takes over when it gets stuck or cannot answer. You pay for the stronger one only on those tasks. Off until you choose who takes over. [How it works](docs/manual.md#a-stronger-model-when-yours-gets-stuck)
- **A faster lane for ChatGPT plans.** Codex's own Fast mode, 1.5 to 2 times the speed by its model list. Off by default, because it uses up your plan sooner. [How to turn it on](docs/manual.md#decision-and-speech-models)
- **A small local pointer.** Dexter-1 or a small vision model can find the button to click on your own hardware. Settings downloads either one, says the size first, and Auto times what you have and picks. Dexter-1 runs on NVIDIA graphics, on AMD graphics under Linux, on newer Intel graphics under Windows (Arc and most Core Ultra laptops), and otherwise on the processor. It is asked only when it has to be: a button the app lists by name is pressed straight from that list, with no model and no wait. If the pointer gets too slow because your computer is busy, the task goes on without it.
- **Other AIs.** Claude Code, Codex, Gemini CLI, Hermes, LM Studio and any other app with MCP can use Falling Fast, behind the same safety checks. [How to set it up](#use-it-from-another-ai-mcp)

**Made to look at home**
- **Liquid Glass or Smoked glass**, following your desktop's light or dark setting. The text is tested for contrast of at least 4.5 to 1, over busy wallpapers too.

<p align="center">
  <img src="assets/falling-fast-looks.png" alt="The same Falling Fast popover in both looks: Liquid Glass on a light desktop and Smoked glass on a dark one." width="860">
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/falling-fast-settings-dark.png">
    <source media="(prefers-color-scheme: light)" srcset="assets/falling-fast-settings-light.png">
    <img src="assets/falling-fast-settings-light.png" alt="Falling Fast Settings. A list at the top says the model, the browser and speaking are ready. Below it you pick the model." width="760">
  </picture>
</p>

## How it works

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/falling-fast-how-it-works-dark.png">
    <source media="(prefers-color-scheme: light)" srcset="assets/falling-fast-how-it-works-light.png">
    <img src="assets/falling-fast-how-it-works-light.png" alt="How Falling Fast works. You ask. Instant commands and workflows need no planner call; anything else goes to your model, which can hand clicking to a local pointer. Every route passes the safety gate before it reaches your apps.">
  </picture>
</p>

1. **You ask**, by voice or by typing.
2. **The cheapest route goes first.** If it is an instant command, a saved workflow or a request it learned, the main model does not plan it.
3. **Otherwise your model plans.** It gets the screen and the text of the app, and writes one command per line. Each line runs as soon as it is written.
4. **The safety gate checks every action**, whichever route it came from.
5. **It says what happened**, including "did not happen" and "could not tell".

The part that thinks (the "brain") is Python and runs on your computer. The tray app is Rust and Qt 6.

## What it saves

**In short:** it saves money when a small, fast model gets a whole job in one go. It does not when an expensive model keeps checking in, or waits for a slow helper. Quality stayed about the same, and so did the time.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/falling-fast-savings-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/falling-fast-savings-light.svg">
    <img src="assets/falling-fast-savings-light.svg" alt="What 60 orders booked on a website cost: Haiku inside Falling Fast $0.06, Opus directing Haiku in Falling Fast $0.24, Opus alone $0.57 with one order wrong, Haiku alone $1.12." width="760">
  </picture>
</p>

| Situation | With Falling Fast | Without | Saves? |
|---|---|---|---|
| **21 tasks on real websites**, Haiku | **$0.013**, 20 of 21 right | $0.093, 21 of 21 right | **Yes**, about 7 times |
| **20 tasks in Linux apps**, Haiku | **$0.04**, 20 of 20 right | $0.91, 20 of 20 right | **Yes**, about 20 times |
| **A long job, 60 orders**, Haiku | **$0.06**, all right | $1.12, all right | **Yes**, about 18 times |
| **The same long job, Opus in charge** | **$0.24**, all right (Opus hands it to Haiku once) | $0.57, one order wrong (Opus alone) | **Yes**, less than half |
| **Browser tasks, Opus does the clicking**, per 1,000 | **$18.68** | $42.80, from plain screenshots | **Yes**, less than half |
| **Four big creative jobs**, Opus hands over many small steps | $3.73, all checks passed | $3.25, all checks passed | **No**, 15% more |
| **Opus directs a slow local model** | $3.22 for one of those jobs | $3.25 for all four | **No** |

**Read this before you quote a number:**

- **Part of the gap is start-up text** of Claude Code, the program that ran the AI alone. Without it, we estimate that the three Haiku rows save about 2.5, 5 and 6 times, and that Opus in charge still pays about a quarter of Opus alone.
- **Most rows are one run each.** Trust the big gaps, not the cents. What the app itself sent is counted, what an AI used around it or alone is billed tokens, all at list price. The per 1,000 row is counted on both sides.
- **The one website miss is a login.** Falling Fast never types your passwords.
- **It asks before each Book, Send, Pay and Delete.** In the long job that was 79 questions. The test said yes to all of them.
- **A task stops after 10 turns** unless you raise the limit, as we did for the long job.

**How it saves**

1. **It sends less.** The AI gets the screen as it is now, mostly as text, not every screenshot and step that came before. That is why long jobs gain most.
2. **A small model does the clicking.** The expensive one only plans, or is not needed.
3. **Some things need no model at all.** [Instant commands, workflows and requests it learned](#token-use-and-speed) run without a planning call, or with one to read out an answer. They are not part of the table above.

**Which setup to pick**

| For | Pick |
|---|---|
| Everyday tasks and long, repetitive jobs | Haiku inside Falling Fast |
| A long job with a strong model in charge | Let it hand over the **whole job once**, to a small and fast model |
| Paintings and other art | The strong model draws by itself through Falling Fast. Those pictures got the best marks, 9 out of 10 |
| Free, and simple | A local model. Check its work |

**Is it faster?** No, about the same:

| Job | Haiku inside Falling Fast | Haiku alone |
|---|---|---|
| 21 website tasks | 2 min 32 s | 3 min 4 s |
| 20 app tasks | 12 min 46 s | 11 min 49 s |
| 60 orders | about 10 min | about 8 min |

**A free local model is not there yet.** On 4 processor cores without a graphics card it got 19 of 21 website tasks (about 62 minutes) and 10 of 20 app tasks (about 117 minutes), and it often said that a miss was done. A bigger one on a better computer may do more. We have not measured that.

![Six paintings of a house by a lake at sunset, with their marks. The best two were drawn stroke by stroke through Falling Fast.](assets/falling-fast-paintings.png)

[How we measured, and what these numbers do not say](BENCHMARKS.md#is-it-worth-it-real-websites-real-apps-and-four-big-jobs) (25 and 26 December 2026, on Linux)

## Token use and speed

Every request shows what it used: model calls, tokens, screenshots, time, and the cost when the provider reports one. Voice and typing are counted separately, and a number nobody reported is never made up.

What keeps it low:
- **Set a daily limit** in Settings. At the limit a task pauses and asks before it spends more. It counts only the costs your provider reports.
- **Claude models read the standing instructions from the cache**, and skip the hidden thinking step where the model allows it.
- **Waiting is free.** For a download, a build or a slow page, the model says what to wait for once. Falling Fast watches for it by itself, up to ten minutes, with no model calls in between.
- **Later, or when something happens.** "remind me in 20 minutes to call Ana" and "every weekday at 9 run workflow report" wait without a model. The tray lists them with a cancel button and shows a notification. [How it works](docs/manual.md#later-or-when-something-happens)
- **A big model can hand the whole task over.** With the skill, Claude Code and others read about 113 tokens for a browser task, where the steps themselves are about 4,983. Over 21 tasks that is 95% less reading for the big model, with the skill and tool list counted in. The small or local model reads the steps instead, and this was measured with a script in its place, so it does not say how often a real one succeeds. [Numbers](BENCHMARKS.md#handing-a-browser-task-over)
- **Small jobs on copied text cost nothing.** Copy a column and say "add up what I copied". Also: tidy JSON, turn a table into CSV, sort lines, remove duplicates, count words. No model sees the text. [All of them](docs/manual.md#work-on-what-you-copied)
- **A marked part costs a fraction of the screen.** A box of 420 by 140 pixels is about 180 tokens. The whole screen at 1280 by 800 is 1,334, plus the list of its controls. Both by Anthropic's published rule for pictures.
- **No repeat checks.** When the screen has not changed since the last "is it done?" check, that answer is used again. In Linux browsers and GTK apps, clicking into or typing one line in an ordinary text field is checked on your computer, without a model. KDE and Windows apps do not say which fields hold one line, so those still ask.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/falling-fast-activity-dark.png">
    <source media="(prefers-color-scheme: light)" srcset="assets/falling-fast-activity-light.png">
    <img src="assets/falling-fast-activity-light.png" alt="The Falling Fast Activity window, listing requests with their time, model calls, tokens and cost. The numbers are samples." width="760">
  </picture>
</p>

<p align="center"><sub>Sample numbers, to show the window. Not a measurement.</sub></p>

**What each route calls**

| Route | Example | Main model | Safety check | Speech to text |
|---|---|---:|---:|---:|
| Scrolling, sums | "scroll down" | 0 | 0 | 1 if spoken |
| Press, click, type or open | "type hello world" | 0 | 1, with a screenshot (0 with the offline check, or without an OpenAI key) | 1 if spoken |
| Saved workflow | "run workflow report" | 0 | As above, for each step | 1 if spoken |
| A request it learned | "find the invoices from April" | 0, or 1 to read out an answer | As above, for each step | 1 if spoken |
| Everything else | "find the invoice" | 1 or more | Up to 1 for each click, press or typed line | 1 if spoken |

**What repeating a learned request saves**, measured in the browser with a stand-in model that takes 1.2 s per reply (22 December 2026):

| Request | Planning calls | Text sent to the model | Time |
|---|---|---|---|
| Fill in a form | 3, then **0** | 10,869 characters, then **0** | 5.2 s, then **0.9 s** |
| Search, then add to the basket | 4, then **0** | 15,247 characters, then **0** | 5.7 s, then **1.0 s** |
| Change a setting | 4, then **0** | 15,360 characters, then **0** | 5.8 s, then **1.0 s** |
| Look something up and answer | 3, then **1** | 11,335 characters, then **4,127** | 4.4 s, then **2.0 s** |

All 45 runs ended right, also with other words and when a button was renamed. When the page changed it was 0.7 to 2.5 s slower than starting fresh. [Method and raw numbers](BENCHMARKS.md#requests-it-learned-with-the-model-then-repeated)

**Reading a web page costs less.** With no picture attached, buttons and links that have a name of their own go to the model without their screen position. On five public pages (Wikipedia, Hacker News, MDN, Arch Linux packages, Python docs) that is **10% to 22% fewer tokens** for the page in each turn, counted with one open tokenizer. Other models count a little differently, and the live runs below used this form.

**An app does not need a screenshot every turn.** When a local pointer is set up, an app whose list of buttons and fields says enough goes to the model as text. It still gets the picture when it asks, when something it did changed nothing, and in apps without a good list. On six test screens that is **56% to 89% fewer tokens** in what changes each turn (35% to 45% when the fixed instructions count too), with the picture counted by Anthropic's and OpenAI's published rules. Whether answers stay as good is not measured with a real model yet, so without a local pointer it stays off. [Method and numbers](BENCHMARKS.md#app-turns-without-the-screenshot)

**Pointing on your own computer works without a graphics card.** Dexter-1 found **28 of 29** things on six test screens, with an everyday load beside it. On the graphics built into a new Intel laptop (Core Ultra 7 355) it took **1.5 seconds** when it had to look. On a 4 core processor alone it took about 14. 13 of them took no pointer model at all, because the app's own list named the button. That share depends on how a step is worded: on 14 screens it had never seen, with steps written to be hard, the list answered only 9 of 181 rightly. It also pressed 2 wrong, both fixed since. It costs no tokens. [Every number](BENCHMARKS.md#pointing-with-dexter-1-without-a-graphics-card)

**How quick its hands are.** Seven small games in the style of Human Benchmark, on our own offline pages in a real browser. A script played the model, so this is Falling Fast's own share of each turn, and a real model's thinking comes on top (22 December 2026, 4 core cloud machine):

| Game | Time per turn, PC quiet | Time per turn, PC busy |
|---|---:|---:|
| Aim at a target | 227 ms | 294 ms |
| Type a text | 208 ms | 228 ms |
| Seen this word before? | 225 ms | 310 ms |
| Remember the order of squares | 822 ms | 916 ms |
| Press when it turns green | 865 ms | 897 ms |
| Press numbers in order | 1,290 ms | 1,747 ms |
| Remember a number | 1,403 ms | 1,502 ms |

The busy column is the one to expect at home. The slower games include the time the page itself makes you wait. [How to run them](docs/manual.md#reflex-tests)

**Against plain screenshots, with live cloud models.** The same model did the same 21 browser tasks inside Falling Fast and from plain screenshots, judged by code (25 December 2026):

| Model | Way | Tasks passed | Tokens in per task | List price per 1,000 tasks |
|---|---|---:|---:|---:|
| Claude Haiku 5.5 | **Falling Fast** | 62 of 63 | **5,022** | **$0.54** |
| Claude Haiku 5.5 | Screenshots | 60 of 63 | 12,821 | $1.34 |
| Claude Opus 5.6 | **Falling Fast** | 21 of 21 | **4,316** | **$18.68** |
| Claude Opus 5.6 | Screenshots | 21 of 21 | 10,249 | $42.80 |

That is **58% to 61% fewer tokens in**, with as many tasks done. A small model inside Falling Fast did nearly everything the big one did, for about a thirty-fifth of the price. Tokens are counted, not billed: live agents played the model, so a bill will differ, and times are not known yet. Haiku first passed 58 of 63. One new line in the app's instructions fixed most of that, so these tasks are no longer new to it. The screenshot loop is our own. [Every run and every turn](BENCHMARKS.md#live-cloud-models-against-plain-screenshots). **Dexter is not part of these numbers:** in the browser the model picks from the page's own list of controls. Voice with a paid model is not measured yet.

**The same tasks with a small model on your own computer.** Qwen3.5-4B, on 4 processor cores without a graphics card, no key, no cost (one run per task, 25 December 2026):

| | Small local model | Claude Haiku 5.5 |
|---|---|---|
| **Tasks passed** | 12 of 21 | 62 of 63 |
| **Good at** | Forms, settings, a fact on a long page, a dialog in the way | Nearly everything here |
| **Not good at** | Comparing pages, sorting and filtering, buying in several steps | |
| **Time per task** | 54 seconds | Not measured |
| **Price per 1,000 tasks** | Nothing | $0.54 at list price |

So let it do the simple things and name a stronger one under **Settings, Models, When it gets stuck, ask**. That one takes over when the small one gets stuck. It noticed that in 4 of its 9 failures. In the other 5 it stopped as if all was well, so check what it says. A larger local model on a graphics card should do better, which we have not measured. [Every number](BENCHMARKS.md#everyday-browser-tasks)

**A cloud model decides, Dexter clicks.** Seven tasks in desktop windows under Linux, where part of the window is drawn and somebody has to look (25 December 2026):

| Model | Who finds the place to click | Tasks passed | Tokens in per task | List price per 1,000 tasks |
|---|---|---:|---:|---:|
| Claude Haiku 5.5 | **Dexter, on this computer** | 28 of 28 | **5,343** | **$0.56** |
| Claude Haiku 5.5 | The cloud model | 42 of 42 | 7,364 | $0.76 |
| Claude Opus 5.6 | **Dexter, on this computer** | 7 of 7 | **6,056** | **$25.25** |
| Claude Opus 5.6 | The cloud model | 7 of 7 | 6,887 | $28.47 |

That is **27% fewer tokens in** for Haiku and 12% for Opus, which played one round each way. With Dexter the cloud model gets the list of controls and a small picture of what Dexter clicked. It asked for the whole screen in 3 of the 35 tasks. It costs time where Dexter is slow: 6.4 seconds a look on this processor, 0.7 on a new Intel laptop's graphics. The windows are ours, with large targets, so both ways got everything right. [Every run and every turn](BENCHMARKS.md#a-cloud-model-decides-dexter-clicks).

**Speed and weight**, measured on a 4 core cloud machine with no graphics card, with stand-in models (21 December 2026):

| What | Result |
|---|---|
| Processor use while idle, three assistants open | 0.02% |
| Screenshots while idle | 0 |
| Tap to the popover on screen | 10 ms (first tap after a start: 115 ms, the very first one ever: 395 ms) |
| Memory with three assistants busy | 305 MB drawn by software OpenGL, 95 MB without OpenGL. The brain adds 48 MB |

The 305 MB is over our own 200 MB target, and the 395 ms is over our 150 ms target. A computer with a real graphics card is not measured yet. The method and every number: [clients/tray/BENCH.md](clients/tray/BENCH.md).

## Safety

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/falling-fast-confirm-dark.png">
    <source media="(prefers-color-scheme: light)" srcset="assets/falling-fast-confirm-light.png">
    <img src="assets/falling-fast-confirm-light.png" alt="Falling Fast asks before deleting two archives, with a countdown and buttons to allow it or cancel." width="760">
  </picture>
</p>

| Mode | What it may do |
|---|---|
| **Dry run** | Plans and shows every step. Clicks nothing |
| **Guide** | Explains, points and draws on the screen. Never acts |
| **Background** | Works inside the app you chose, or on a desktop of its own (Linux). Your mouse stays yours |
| **Browser** | Works in tabs of its own in your browser. Your mouse stays yours. Needs the [extension](clients/browser/README.md) |
| **Drive** | Uses your real mouse and keyboard. **Locked for now** |

- **It asks before what you cannot undo:** sending, deleting, paying, entering passwords, and what is done in your name, like booking or reporting somebody. No answer never means yes.
- **It does not ask about ordinary work.** In office, text, paint, calculator and file apps, typing, clicking and Return just run. Send, delete, replace and print there still ask. [Which apps](docs/manual.md#apps-where-ordinary-work-does-not-ask).
- **You can turn that off** in Settings, under Safety. Then it does those things without asking. Quitting an app, closing a window and requests from other AIs still ask.
- **It refuses commands that can wipe or break your computer.** You can turn that off in the same place. Then it asks first, unless you turned asking off too.
- **Super+Esc stops everything** (Super+Alt+Esc on KDE Plasma). This one has no off switch.
- **Private** limits it to one app: it sees only that app's windows.
- **Apps you never want the model to see** (password managers to start with) are painted black in pictures of your screen, on Windows and X11. KDE Plasma 6.6 or later on Wayland leaves them out instead. Other Wayland desktops cannot, and Settings says so. [What it does not cover](docs/manual.md#apps-the-model-never-sees).
- **Your keys** stay in KWallet, GNOME Keyring or Windows Credential Manager, never in a file.
- **Password fields** are never read.
- **API keys and card numbers** an app lists in plain text are masked in the text and painted over in the picture. A secret inside a large text area still shows in the picture. [What it cannot find](docs/manual.md#keys-and-card-numbers-in-the-apps-it-does-see)

**What leaves your computer**

| Who gets it | What |
|---|---|
| The model you picked | Your request, screenshots, and the text of the app in use. DeepSeek also gets your voice if you have no OpenAI key |
| OpenAI, only if you saved an OpenAI key | Your voice when you hold to talk, and a screenshot for the safety check of an action. **Check for risk on this computer only**, in Settings, stops the second one and saves its tokens. That check cannot see the screen, so it can miss more |
| The model that takes over when yours gets stuck, only if you chose one | The same as the model you picked, only for the tasks it takes over |
| Nobody else | There is no telemetry |

With a local model, nobody chosen to take over, a speech model on your own computer (or typing only) and no OpenAI key, nothing leaves.

## Compared

There are many projects like this. These are the closest ones, read in December 2026. **Everything about the others comes from their own pages. We did not test them.**

| | Falling Fast | [Freefall](https://github.com/walidboulanouar/freefall) | [Airglide](https://github.com/castor639/airglide) | [OpenDive](https://github.com/elreco/opendive) | [OpenSky](https://github.com/saadkamal/opensky) | [Paraglide](https://github.com/priyanshusaini105/paraglide) |
|---|---|---|---|---|---|---|
| **License** | MIT | MIT | MIT | MIT | MIT | MIT or Apache 2.0 |
| **Made for** | KDE Plasma and Windows tray | Mac first, Windows and Linux previews | Mac menu bar | Windows, Mac, Linux | Mac, Windows, Linux | GNOME on Wayland first, Windows preview |
| **Models** | Any cloud or local | Any cloud or local | Cloud, local, own server | ChatGPT, Gemini Live, Ollama | ChatGPT, Gemini Live, OpenRouter, local | OpenRouter, others, local |
| **Commands with no main model** | Yes | Yes | Yes | Yes | Yes | Yes |
| **Replays your steps** | Learns them when you say so, and workflows you save | Routines | Not found | Not found | Not found | Learns them by itself |
| **Assistants at once** | 3 | 1 | 3 | Not found | Not found | Not found |
| **Usage shown per request** | Yes, voice and text apart | Yes | Not found | Yes | Cost table in its docs | Not found |
| **Published tests** | Speed, call counts, and [21 browser tasks with two live models and a local one](BENCHMARKS.md#live-cloud-models-against-plain-screenshots) on our own pages, and ten everyday Linux apps | Speed | One 10 request comparison | 10 and 50 task sets | Speed, with raw data | Click accuracy and speed |

**Also read, for ideas:** [localdive](https://github.com/EschatiaLabs/localdive), [Wingsuit](https://github.com/dalton-hq/wingsuit), [icode-dive](https://github.com/icodehq/icode-dive), [Actilo](https://github.com/HosniBelfeki/actilo), [Chute](https://github.com/RJ-14/chute), [SkydiveKit](https://github.com/weishuyue/SkydiveKit), [plonk](https://github.com/ppmpreetham/plonk), [another Freefall for Linux](https://github.com/colonelpanic8/freefall), [FastWinCUA](https://github.com/Bliggs1984/FastWinCUA), [agent-desktop](https://github.com/vercel-labs/agent-desktop) and [Magic Cursor](https://github.com/its-jani/magic-cursor).

**Where the others are ahead of us:**

- **Proof on real desktops.** OpenSky, OpenDive and Paraglide publish results from real runs. Ours come from test machines and a hidden desktop, not yet from a desktop somebody works on.
- **Easy install.** OpenSky has signed installers for all three systems.
- **Airglide's own test** of ten requests gave Freefall 0.3.0 3 out of 10 and Airglide 10 out of 10. It was one run, on their list. We share Freefall's brain, so we take it seriously and have not repeated it yet.

## For developers

| Want | Go to |
|---|---|
| Build and test the tray app | [clients/tray](clients/tray/README.md) |
| Install, build and test the browser extension | [clients/browser](clients/browser/README.md) |
| All commands, models, MCP setup, the brain | [The manual](docs/manual.md) |
| How to contribute | [CONTRIBUTING.md](CONTRIBUTING.md) |
| Report a security problem | [SECURITY.md](SECURITY.md) |

The programs are still called `fallingfast`, `fallingfast-brain` and `fallingfast-tray`, and data stays in the `fallingfast` folders. That keeps it easy to bring in fixes from the original project.

## Next

- [ ] Finish the real desktop checklist on KDE and Windows, then unlock Drive
- [ ] Sign the Windows installer
- [ ] Measure a real bill and real speed with a paid key, voice and text (tokens are counted, see [the numbers](BENCHMARKS.md#live-cloud-models-against-plain-screenshots))
- [ ] Browser extension: store packages
- [x] Measure how often a small local model needs the stronger one
- [ ] The same with a larger local model on a graphics card
- [x] Run a set of tasks with real models and publish how many succeed
- [x] Own desktop on Windows, and on KDE without extra packages (a hidden KWin)
- [x] Own desktop: ten everyday Linux apps, on a test machine
- [ ] Own desktop: everyday apps on a computer somebody uses, and on Windows
- [x] Own desktop: requests it learned open the app again and repeat the rest without a model
- [x] Keep small local models to valid commands while they write (llama.cpp and vLLM)
- [x] Start by voice without a key ("hey falling fast"), off by default. Still to be tried with real voices in real rooms
- [ ] Hide chosen apps from screenshots: written for Windows, X11 and KDE Plasma 6.6+, still to be seen working on a real Windows and Plasma desktop
- [x] Hide API keys and card numbers an app shows in plain text. [What it cannot find](docs/manual.md#keys-and-card-numbers-in-the-apps-it-does-see)
- [x] Undo the last request where the app allows it (so far only a ticked box and text typed into an empty field, in one app or page)

## Credits

- **[Freefall](https://github.com/walidboulanouar/freefall)** by walidboulanouar and contributors (MIT). The brain, the safety gate and the Windows and Linux base come from there. Falling Fast is a separate fork, not an official release of it.
- **[Airglide](https://github.com/castor639/airglide)** (MIT). The rules for running several assistants and parts of the drop's motion are ported from it. [Notice](clients/tray/THIRD_PARTY_NOTICES.md).
- **[Dexter-1](https://huggingface.co/SteelmanLabs/Dexter-1-0.8B)** by Steelman Labs (Apache 2.0). Optional, downloaded only when you ask.
- **[sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx)** by k2-fsa (Apache-2.0). The engine and model for the optional wake phrase, downloaded only when you ask.
- **[Paraglide](https://github.com/priyanshusaini105/paraglide)** showed that repeating what worked before is worth it. Our version is written from scratch.
- **OpenDive, OpenSky** and the other projects above, for ideas and for publishing how they measure.
- **[openSkydive](https://github.com/ThinkFlowLab/openSkydive), [Kelpie](https://github.com/HenriGrimm/Kelpie), [Hush](https://github.com/OgnjenAdzic28/hush)** and other projects from a wider search in December 2026, for ideas such as changing course while a task runs and a separate desktop for the assistant. [Magic Cursor](https://github.com/its-jani/magic-cursor) for asking about a box you drag. No code of theirs is in here.

## License

MIT. See [LICENSE](LICENSE).
