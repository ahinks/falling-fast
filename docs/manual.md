# Falling Fast manual

The command line, the models, other AIs and the command grammar. Start with the [README](../README.md) for the tray app. Parts of this manual come from [Freefall](https://github.com/walidboulanouar/freefall) (MIT).

**Jump to:** [Command line](#command-line) · [Voice on your own computer](#voice-that-stays-on-your-computer) · [Requests it repeats](#requests-it-can-repeat) · [Other AIs (MCP)](#use-it-from-other-agents-mcp) · [Models](#use-any-model) · [Commands](#command-grammar)

## Command line

`make venv` puts the `fallingfast` command in `.venv/bin`. The Arch package installs it for you.

```bash
fallingfast doctor                      # what is missing, with fixes in plain words
fallingfast serve                       # the brain on ws://127.0.0.1:8765 (the tray app starts one by itself)
fallingfast run --dry-run --text "search for Jev in the browser" \
  --provider openrouter:anthropic/claude-haiku-5.5
fallingfast replay runs/                # timing table of the last run
```

A dry run prints the commands and posts nothing. To let it act, use the tray app.

Notes for one app are instructions the model follows only while that app is the target or in front. They never turn confirmations off. Up to 10 apps, 5 notes each, stored in `~/.fallingfast/app-notes.json`:

```bash
fallingfast notes add Mail "Sign emails with 'Best, Sam'"
fallingfast notes                       # list them
fallingfast notes remove Mail           # or: fallingfast notes clear
```

Settings can also live in `~/.config/fallingfast/config.toml`, or in environment variables named `FALLINGFAST_<FIELD>`. What you pick in the tray's Settings wins for the tray.

### Voice that stays on your computer

`--stt whisper-local` turns speech into text on a Whisper server on this computer. Falling Fast sends the audio only to a loopback address (127.0.0.1 or ::1), never follows a redirect, and sends no key. The text of your request still goes to the model you picked. No model is bundled. Install the server once (tested with whisper.cpp v1.9.5):

```bash
git clone --depth 1 --branch v1.9.5 https://github.com/ggml-org/whisper.cpp
cmake -S whisper.cpp -B whisper.cpp/build -DCMAKE_BUILD_TYPE=Release -DWHISPER_BUILD_SERVER=ON -DWHISPER_SDL2=OFF -DWHISPER_CURL=OFF
cmake --build whisper.cpp/build -j 8 --target whisper-server
curl -L --fail -o whisper.cpp/models/ggml-base.bin \
  https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-base.bin
sha256sum whisper.cpp/models/ggml-base.bin   # 60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe
whisper.cpp/build/bin/whisper-server --host 127.0.0.1 --port 8178 \
  --inference-path /v1/audio/transcriptions -l auto -m whisper.cpp/models/ggml-base.bin
fallingfast doctor --stt whisper-local --stt-language es   # does the local server answer?
```

Use a multilingual model (not `.en`) for other languages, and `-l auto` (the server's own default is English). Another port: `FALLINGFAST_WHISPER_LOCAL_BASE_URL=http://127.0.0.1:PORT/v1`. `--stt-language` takes an ISO 639-1 code (`es`, `fr`, `de`, `pt-BR`, `ar`, `hi`, `zh`, `ja`, `ko`, `ru` ...).

### Wake phrase: "hey falling fast"

Optional and off by default. Turn on **Listen for "hey falling fast"** in the tray's Settings, under Voice. The first time, it downloads the listener (about 85 MB, 220 MB on disk) into its own folder. Then say the phrase and your request: "hey falling fast, find the invoice from March".

- While it takes your request, the drop on your screen says **Listening**. It stops by itself about a second after you stop talking. The popover does not open, so it never takes the keyboard from what you are typing.
- If you say nothing after the phrase, nothing is sent.
- What you say after the phrase goes where push to talk goes: to the speech model you picked. That can be a cloud model.
- Anyone the microphone hears can say it, a video too. Risky steps still ask you on screen, and a spoken "yes" does not approve one.
- Turn it off and **Remove the download** appears, to get the space back.

Without the tray, `fallingfast wake` reads the microphone audio another program pipes into it (16 kHz, mono, 16-bit) and prints `wake` each time it hears the phrase. It is a part for an app to use: run by itself it listens to nothing.

```bash
pip install -e '.[wake]'      # Python 3.12 or newer, about 100 MB installed
fallingfast wake --install    # the model: an 18 MB download, 6 MB kept
fallingfast wake --check      # "ready" and exit code 0 when it can run
fallingfast wake --remove     # delete the model
```

What to know before you turn it on:

- The microphone stays open the whole time it is on, and your system shows its microphone sign.
- Sound from before the phrase never leaves your computer. `fallingfast wake` writes no audio anywhere and opens no connection. Only `--install` goes online, once, to GitHub, and checks the file by SHA-256.
- English only, and only this phrase.
- Noise makes it miss more. In our test it heard 60 of 60 clean phrases, and about 40 of 60 with noise 10 dB below the voice. It did not wake on 54 similar sentences or 45 other ones.
- It was tested only with synthetic voices, not with people in real rooms, and we have not counted false wakes over hours of everyday sound.
- Cost on one test machine (a 2.3 GHz server processor): about 19 seconds of CPU per hour of silence (0.5% of one core), about 200 per hour of nonstop speech (6%), and about 100 MB of memory. It runs on one thread, below normal priority, and silence never reaches the model.

The engine is [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) with its 3.3M GigaSpeech keyword model, by k2-fsa (Apache-2.0).

## In your browser

In the tray, open **Settings**, find **Browser** and press **Set up**. Without the tray app, `fallingfast browser install` does the same: it tells Chrome, Edge, Chromium and Firefox on your account how to reach Falling Fast, and shows the folder to add in each browser: [clients/browser](../clients/browser/README.md). `fallingfast browser remove` undoes it. The first time, open the panel in Chrome or Edge and press **Agree**: before that it reads nothing and takes no tasks, from the tray either.

Settings lists the browsers it found on your computer, and **Show the other browsers** lists the rest. While the steps are open it looks every few seconds and says **Connected** once the extension is there.

## A desktop of its own

In the tray, pick **Background** and turn on **Own desktop**. The assistant then opens apps on a separate desktop that you do not see. Your pointer, your focus and your windows are not touched, and nothing of your screen is captured. The popover shows a small live picture of it; click the picture for a large one.

Linux needs `xorg-server-xvfb` and `openbox` (on Arch: `sudo pacman -S --needed xorg-server-xvfb openbox`). On KDE Plasma it also works without them: it then uses a second, hidden KWin with Xwayland. Windows needs nothing installed. Up to three assistants can work at once, each on its own desktop.

| Good to know | |
|---|---|
| **It is not a sandbox** | Apps there run as you, with your files and your network. The safety questions stay the same |
| **Turning it off closes its apps** | Work that was not saved there is lost. Closing the assistant or quitting Falling Fast does the same |
| **Some apps allow one copy** | A browser, an Electron app or LibreOffice that is open on your desktop cannot open there too. It says so. For websites use **Browser** |
| **Not yet** | Hardware graphics |

The hidden KWin runs apps that need Wayland too. It is experimental: tested in a virtual machine, not yet on a real Plasma desktop. It needs a graphics device, and older X11 apps on it take accented text only into a listed field. With `xorg-server-xvfb` and `openbox` installed those are used instead. `FALLINGFAST_OWN_DESKTOP=kwin` or `xvfb` picks one.

Ten everyday apps were tried on it, three times each, with steps written beforehand: KCalc, GNOME Calculator, Kate, GNOME Text Editor, Mousepad, Dolphin, Thunar, LibreOffice Calc, GNOME Tweaks and Image Viewer. [Results](../BENCHMARKS.md#everyday-linux-apps-on-a-desktop-of-its-own). What is known not to work well:

| Where | What happens |
|---|---|
| **LibreOffice Calc** | Its cells are not in the list of controls. Go to a cell with the Name Box |
| **Dolphin, Thunar** | Dolphin's menu button and the files in Thunar's icon view are not listed. The model needs the picture for them |
| **Image Viewer** | After a path is typed in its open dialog, now and then the folder opens and not the picture |
| **Any app with a dialog open** | What is behind the dialog is still listed |

A listed control that offers no press of its own is clicked with that desktop's own pointer, and only when nothing else lies on top of it. Your pointer is never used for that.

On Windows it can do less:

| On Windows | |
|---|---|
| **Some apps do not run there** | Store apps (the new Notepad, Calculator, Paint), File Explorer, terminals and programs that ask for administrator rights. It says so |
| **No keyboard shortcuts, no dragging** | It uses the app's own buttons, menus and fields, plain typing and clicks |
| **The live picture can be black** | In apps that draw with the graphics card. Their buttons and fields may still work |
| **The clipboard is shared** | A Copy in an app there replaces what you copied |

How it works: [own-desktop.md](design/own-desktop.md).

## Requests it can repeat

After a task you asked for goes well, Falling Fast can offer to keep how it did it. The card asks "Next time I can do this without the model", with **Keep** and **No**. Nothing is saved before you press **Keep**. **No** is remembered for that session only.

When you ask for the same thing again, it repeats the steps without a model call. The request can use other words in the places where you typed: "search the shop for lamps" also works as "search the shop for chairs". Each step still passes the safety gate. It asks before it sends, pays or deletes, every time.

If the page or app changed, the model takes over from that step. The steps that then work replace the old ones. After two misses in a row, the entry is dropped.

- **Keep what works without asking** keeps them by itself. It is off until you turn it on. An entry kept this way shows "Learned" with a **Forget it** button.
- **On its own desktop it learns too.** The first step then opens the app by its name. What was learned there is only used there.
- **What it learned** is in the tray's Settings and in the browser panel. You can rename an entry, turn it off, or press **Forget**. One switch turns all of it off.

It is stored in `~/.fallingfast/learned.json`, readable only by you. It keeps at most 200 entries, and drops one that has not been used for 90 days.

Only the app and the browser extension can repeat requests, not other AIs over MCP. In the tray it needs Private capture of one app. In the browser it works in the tabs it opens and the tabs you hand over.

Limits:

- A request that ends in an answer still uses one model call at the end, to read the screen.
- Failed or stopped tasks are never kept. Nothing typed into a password, card or code field is kept.
- A control with a same-named twin out of view cannot be repeated.
- A checkbox is pressed again only when it is in the same state as last time. If not, the model looks. In desktop apps the model always does that step, because they do not tell us the state yet.
- Recording stops at the first step with no named control. The model does the rest, and at least 2 steps are needed for that.

## Which buttons it asks about

Without an OpenAI key, Falling Fast decides by the button and not by a model. It knows the usual words in English, German, French, Spanish, Italian, Dutch, Portuguese and Polish, and the basic ones in Russian, Arabic, Hindi, Chinese, Japanese and Korean.

- **A name that sends, pays, orders, sells, deletes, books, cancels, signs, approves or publishes** always asks: Order, Sell, Sign, Close account, Apply now, Vertrag kündigen. A link of a short name such as Sell or Apply now only leads to a page, so it does not.
- **Confirm, Finish, Complete, Yes and a button that is only a sign** (✓, ➤) say nothing by themselves. They ask when your request is about such an act. OK does too, but only in a dialog.
- **A dialog that says there is no way back**, or asks whether you are sure, asks for every button except the ones that back out or save.
- **Return on a checkbox or radio button** asks, because it can send the form. Space only ticks it.

Next, Continue, Search, Save, Add to cart and Apply run without a question. So do Accept, Agree and Share, whose names do not tell a cookie notice or a menu from an agreement. A button with a misleading name can still get past this check.

## Apps where ordinary work does not ask

Return sends a message in a chat, so Falling Fast asks before it presses Return in a field it does not know. In these apps nobody is on the other end, so typing, clicking and Return run without a question:

| Kind | Apps |
|---|---|
| **Office** | Word, Excel, PowerPoint, LibreOffice, AbiWord, Gnumeric, Calligra |
| **Text** | Notepad, Notepad++, WordPad, GNOME Text Editor, gedit, Mousepad, Kate, KWrite and similar |
| **Paint** | Paint, Paint.NET, KolourPaint, Pinta, Drawing, Krita, MyPaint |
| **Calculator** | the Windows, KDE and GNOME calculators, Galculator, Qalculate |
| **Files** | File Explorer, Dolphin, Files (Nautilus), Thunar, Nemo, Caja, PCManFM |

It looks at the app once more right before the line runs. These still ask there:

- a button or box that says send, delete, pay, replace or print, and the shortcuts that delete, close or quit
- Delete in a file app, and a click at a place where it cannot tell what is there (a paint app's canvas is fine)
- Return in a terminal panel, such as the one in Kate or Dolphin
- a formula that reaches another program or the web, and a line with a space in File Explorer, whose address bar runs commands

Every other app asks as before: browsers, mail, chat, code editors and any app not named here. It works in Background mode. To be asked in these apps too, set `FALLINGFAST_ASK_IN_EVERYDAY_APPS=true`.

## Apps the model never sees

In the tray, Settings, Privacy and Drive, **Never show these apps to the model** holds program names with commas. It starts with common password managers. Case, spaces, hyphens and `.exe` do not matter, but the whole name must match what the program is called. The command line clients for Linux and Windows always use the starting list.

| Desktop | What happens |
|---|---|
| Windows, Linux X11 | Their windows are painted black before a picture of the whole screen is sent. Where another window is surely solid and lies over them, that window stays visible, apart from a narrow black edge. If the window list cannot be read, no picture is sent |
| KDE Plasma 6.6 or later, Wayland | A small KWin script has KDE leave their windows out of every capture while Falling Fast runs. That includes your own screenshots, recordings and screen sharing. It is undone when Falling Fast quits |
| Other Wayland desktops (GNOME), older Plasma | It does not work. These apps can show in pictures. Use Private to share one app only |

It does not cover:

- Small previews of a window (taskbar, Alt+Tab, overview) and notifications.
- A password manager inside another program, such as a browser extension's popup or a web vault.
- A window in the middle of an opening or closing animation.
- `fallingfast` on its own (`fallingfast run`, or `fallingfast mcp` with no app connected) and the Mac app: they take their own pictures.

Private mode and a desktop of its own never show other apps in the first place.

### Keys and card numbers in the apps it does see

When an app lists its texts and fields, API keys, access tokens, passwords shown in plain text and card numbers are replaced with `[hidden]` in the text the model reads. The same places are painted grey in the picture. It is on by default. `hide_secrets = false` in your own config file (or `FALLINGFAST_HIDE_SECRETS=0`) turns it off.

It finds known key shapes, a value right after a word such as "password", and card numbers whose check digit fits. It does **not** find:

- Anything in an app that does not list its texts, or in Whole screen mode, where no app is listed.
- A secret inside a large text area, such as a file open in an editor. The text is masked, but the picture still shows it.
- Text on a web page that is not a button, link or field. The text is masked, but a picture of the page can still show it. Password and card fields on web pages are always covered.

## Undo that

Right after a task, say "undo that", "take that back" or "undo the last request" (also "deshaz eso"). No model plans this. It takes back two things, and only when the app's list of controls shows them as the task left them:

- **Text typed into a field that was empty.** It focuses the field, presses the app's undo once and reads the field again. If one press does not empty it, it says so.
- **A checkbox or switch the task turned.** It presses it again and reads it again.

Everything else is named as not undone: a send, a delete, a payment, any button or link, a key such as Return, an opened app, and text in a field that already held something. "Try to undo it" then gives the job to your model as an ordinary task.

- Each step passes the same safety gate and mode as any other step.
- The same app has to be in front. In the browser panel it has to be the same site.
- It needs the app's list of controls, so in the tray that means **Private** capture of one app. Without it, nothing is pressed and it says what it could not undo.
- Only the last task you asked for counts, for 10 minutes after it ends, and only until the next request. The typed text is kept in memory only. Nothing typed into a password, card or code field is kept.
- After an instant command, and with no task to take back, "undo that" presses the app's own undo, as a plain "undo" always does.

## Ask about a part of the screen

In the tray, press the button with four corners in the ask field and drag a box around the part. Then type or say what you want to know, for example "what does this error mean". The × on the button lets go of the part, and Esc closes the layer with nothing marked.

- **The model first gets that part alone**, with no screenshot and no list of controls. Small parts are enlarged so their text can be read.
- **It can look at the rest.** If the part is not enough, or it has to click something, it asks for the whole screen, and that costs a turn. A click it plans from the part alone does not run.
- **The words always go to your model**, even if they name an instant command or a learned request.
- **The popover closes for a moment** when you send, so that it is not in the picture. On Windows it never is.
- **Not in Browser mode or on a desktop of its own**: those do not work from your screen. On Wayland it needs a desktop with the layer shell, such as KDE Plasma. GNOME has none.

## Shake the mouse to open

Off by default. Turn on "Shake the mouse to open" in Settings, then move the mouse quickly left and right a few times. It needs Windows or X11: on Wayland an app is not told where the pointer is, so the switch is not shown there. Use the shortcut instead.

## Work on what you copied

Copy something, open Falling Fast and say or type one of these. It happens on your computer with no model, and the result goes back on the clipboard.

| Say | You get |
|---|---|
| `add up what I copied` | The sum. A header or other words are left out, and it says how many |
| `average of the copied numbers` | The average |
| `tidy the copied JSON` | The same JSON, indented. Order and digits stay |
| `turn the copied table into CSV` | Rows from a spreadsheet, a web page or Markdown |
| `sort the copied lines` | A to Z |
| `remove duplicates from the copied list` | Each line once |
| `make the copied text uppercase` | Upper case, or `lowercase` |
| `count the clipboard` | Words, characters and lines. The clipboard stays as it is |

- `what I copied` and `the clipboard` work in all of them.
- It must be the whole request. "Add up what I copied and email it" goes to your model as usual.
- On Wayland an app can read the clipboard only while its window is in use, so ask with the Falling Fast window open.
- `1,234` is read as one thousand two hundred thirty four, and `1.234` as a little over one.
- In Dry-run it does not run, and while a task works the words go to that task.

## While you do something else

The tray keeps what you missed until you have seen it.

- **A question waits for you.** It floats for the seconds set under **Safety**. If you do not answer and the task can wait, it moves to the popover with **Approve** and **Cancel**, and the tray icon gets an exclamation mark. Nothing runs until you approve. After at most 10 minutes the task gives up on it, and that is never a yes. When a task cannot wait, no answer in time means No, as before.
- **A notification** tells you when a question waits, when a task is done and when it failed, unless the popover is open. A click on it opens the popover where your desktop supports that. A task you stopped yourself and a quick command say nothing. Turn them off with **Tell me when a task ends or needs me** in Settings.
- **Activity keeps the result.** Each request says Done, Failed or Stopped, with the answer or the reason (up to 2,000 characters) and a **Copy** button. It stays in memory only: **Clear** and quitting discard it.
- **An extra assistant's card stays** until you opened the popover after it ended. Then it closes after 5 seconds.
- **Longest a job may run**, in Settings next to the daily limit, is 30 minutes unless you change it. A job goes on past 2 minutes only while it gets somewhere. With 0, every job ends after 2 minutes or 10 turns.
- **The last mode comes back** when you start Falling Fast again. Drive never does: it starts as Dry run.

## Keep an answer

An answer too long for the card's one line stands on it in full, as text you can select. **Copy** puts it on the clipboard. **Save** writes a text file in your Documents folder, in **Falling Fast**, named after your request, and the card says where. A file that is already there is never written over.

You can say it too, while that assistant is free: "copy the answer", "save the answer to a file". It works in every mode, with no model call. The next request clears the card, so save first.

## Later, or when something happens

You can ask for something at a time, or ask to be told about something on screen. No model is called while it waits, and Falling Fast has to be running.

| Say or type | What happens |
|---|---|
| remind me in 20 minutes to call Ana | a message at that time, nothing else |
| tomorrow at 8 remind me to water the plants | the same |
| in 5 minutes open Files | the request is submitted then |
| at 17:30 run workflow report | the same |
| every weekday at 9 run workflow report | the same, each time. Also every hour, every day, every monday |
| tell me when "Build passed" appears | a message when those words are on screen. Also "is gone" |
| tell me when this changes | a message when the screen changes noticeably |
| what is scheduled | the list, each with a number |
| cancel reminder 2, cancel all reminders, stop watching | removes them |

- **In the tray** they are listed under "Later" in the popover, each with a × to cancel it. A reminder is shown there, as a desktop notification, and read aloud if speech is on. A request that comes due waits for the one that is running.
- **The time comes first, or the request starts with "remind me".** "book a table at 17:30" only mentions a time, so it is done now like any request.
- **Times.** "17:30", "17 30", "5 pm", "half past 9", "noon". "at 9" with no "am" or "pm" means whichever 9 comes next. With "tomorrow" or "every", it means the morning.
- **Nothing is approved ahead.** A request due later goes the way a typed one does, with the mode and the safety questions of that moment. If nobody answers a question, it is a No.
- **Late.** A reminder whose time passed while Falling Fast was off, or the computer slept, is shown late and says so. A request more than 10 minutes late is not run. It is reported as missed.
- **Watching looks at the screen.** About every 15 seconds Falling Fast takes one picture, under the same capture choice as the session, and reads it on this computer. No picture goes to a model. It ends when it sees what you asked for, after 2 hours, when you say "stop watching", on Stop, or when the session ends. Except when you cancel it yourself, it says that it ended.
- **Words need readable text**: Private capture of one app, or a desktop of its own. Anywhere else "tell me when X appears" is an ordinary request, whose task can wait with `until`. So is anything that needs judgment, such as "tell me when the download is done".
- **A change is any noticeable change**, including a window you open yourself. A change the assistant made itself is left out.
- **Watching needs an app that can send a picture on request** (`screen.look` in the protocol). With another app, "tell me when" is an ordinary request.
- At most 20 at a time. They are kept in `~/.fallingfast/schedule.json`, readable only by you. Only your own app can add, list or cancel them: not another AI over MCP, the browser panel or a page.

## Use it from other agents (MCP)

`fallingfast mcp` serves MCP over stdio. For HTTP, set `FALLINGFAST_MCP_TOKEN` to a random secret generated with `openssl rand -hex 32`, start `fallingfast mcp --http 127.0.0.1:8766`, and send `Authorization: Bearer <token>` on every request to `http://127.0.0.1:8766/mcp`. Put your provider keys in the environment the server starts in. If a client cannot find `fallingfast`, use the full path from `command -v fallingfast`.

Claude Code:

```bash
claude mcp add --scope user fallingfast -- fallingfast mcp
```

Codex (`~/.codex/config.toml`):

```toml
[mcp_servers.fallingfast]
command = "fallingfast"
args = ["mcp"]
```

Cursor (`.cursor/mcp.json`):

```json
{ "mcpServers": { "fallingfast": { "command": "fallingfast", "args": ["mcp"] } } }
```

### Hermes Agent

Hermes Agent (the desktop app and the command line share this):

```bash
hermes mcp add fallingfast --command fallingfast --args mcp
```

In Falling Fast, **Settings, Other AIs, Add to the Hermes app** offers the same to the desktop app, which asks before it saves it. Then:

```bash
hermes skills install ahinks/falling-fast/skills/falling-fast
```

- This follows Hermes' own documentation. Our server was tested with only the variables Hermes hands to it, but nobody has reported a run with the Hermes app yet.
- Keep Falling Fast open. Hermes then works in its first assistant, in the mode you chose there.
- Hermes has its own computer and browser tools. To make it use Falling Fast, turn those two off with `hermes tools`.
- Hermes can start several helpers at once. There is one screen, so let one of them use it at a time. In the browser up to three can work at once, see below.

### Tasks in your browser

Another AI can hand tasks to the [browser extension](../clients/browser/README.md), with `place` set to `browser` in `fallingfast_run_task`. They run in tabs of their own, behind yours, up to three at once.

This is off until you turn on **Let other AIs hand it tasks** in the side panel, under **Tray and other AIs**. Think before you do: the work happens in your own browser, where you are signed in.

- The panel asks you before it sends, pays or deletes. The other AI cannot answer for you. With the panel closed, a question shows as **!** on the extension's button.
- Sites it must never touch stay out of reach.
- The other AI gets the outcome and notes of its own tasks. It cannot see or stop the ones you started in the panel.
- Browser tasks use the model you picked in Falling Fast.
- With **Browser** chosen in the tray, the other AI can only use `place` set to `browser`. The rest of the tools say no, so they cannot get around that switch.

### Skill and tools

The skill in [`skills/falling-fast`](../skills/falling-fast/SKILL.md) teaches the AI that calls these tools to hand over whole tasks, pick the cheapest worker and wait without polling. For Claude Code, press **Add the skill to Claude Code** in Settings, under Other AIs, or copy that folder to `~/.claude/skills/`. An older version it finds there is kept as `SKILL.md.old`.

Tools:

| Tool | What it does |
|---|---|
| `fallingfast_observe` | What is on the screen: mode, label, tasks, and one app's buttons and fields as a numbered list when Private or Background is on. The screenshot comes with it unless `picture` is `false`, which costs far fewer tokens and works for models without vision. Right after `fallingfast_act` it waits up to a second for the result to show |
| `fallingfast_run_task` | Hand over a task to the model chosen in Falling Fast (`text`, `mode`, optional `provider` and `decider`). `wait_s` returns the outcome in the same call (up to 240 seconds; keep it at 50 in apps that give up on a call after a minute); without it you get a task id. `place`: `browser` runs it in the user's browser, if they allow it |
| `fallingfast_task_status`, `fallingfast_tasks` | Follow one task (`wait_s` waits for its end) or list them |
| `fallingfast_act` | Run command lines without asking any model, for example `press #2` or `type #1 "Ada"`, each through the safety gate. A number that now means another control is refused. Many exact strokes, such as a drawing, go this way fastest |
| `fallingfast_decide` | Ask the decision model typed questions about the current frame |
| `fallingfast_point` | Hand one mouse step (`Click the "Apply" button`) to the optional pointer lane |
| `fallingfast_stop` | Stop the planner and cancel pending commands |
| `fallingfast_set_mode` | Switch between `dry-run`, `background`, `drive` and `guide` while idle. **Browser** is for you only |

Run `fallingfast serve` with the app connected and the MCP server drives the app through the same brain. With no app connected, it captures the screen itself and runs in dry-run only.

## Use any model

| Provider string | Uses |
|---|---|
| `openai:<model>` | OpenAI Responses API, streamed |
| `openai-realtime:<model>` | OpenAI Realtime over WebSocket |
| `anthropic:<model>` | Anthropic Messages API, streamed |
| `gemini:<model>` | Google Gemini, streamed |
| `gemini-live:<model>` | Gemini Live API (audio and frames in) |
| `gemini-computer-use:<model>` | Gemini Computer Use, actions converted to commands |
| `openrouter:<model id>` | any model on OpenRouter, e.g. `openrouter:anthropic/claude-haiku-5.5` |
| `deepseek:<model>` | DeepSeek Chat Completions, streamed with thinking off, e.g. `deepseek:deepseek-flash` (`deepseek-v4-pro` cannot read images) |
| `ollama:<model>`, `lmstudio:<model>`, `vllm:<model>`, `openai-compatible:<model>` | local or self-hosted servers |
| `chatgpt:` or `chatgpt:<model>` | your ChatGPT plan, no API key: runs the Codex CLI you installed (`npm install -g @openai/codex`, or on Windows OpenAI's installer in PowerShell, `irm https://chatgpt.com/codex/install.ps1 \| iex`, which needs no Node.js; the ChatGPT or Codex app alone is not enough) and signed in with (`codex login`), locked down (no shell, apps, web search or MCP servers, read-only, ephemeral) to one tool that returns command lines. For faster replies turn on **Fast mode on the ChatGPT plan** in the tray's Settings, or set `codex_fast = true` (or `FALLINGFAST_CODEX_FAST=1`): Codex's own Fast mode, 1.5 to 2 times the speed by its model list. It uses up your plan sooner. |

### Valid commands from local models

Small models drift into prose and code fences. llama.cpp's server and vLLM can hold a reply to a grammar, so Falling Fast sends one with each turn: the commands this turn's prompt offers, and only the element numbers in this turn's table. It asks the server which kind it is once, for `openai-compatible:` and `vllm:` on this computer or your network, and for `vllm:` anywhere. A server that refuses the grammar is asked without it from then on.

It stays off when the model may think, because a grammar would hold its thinking to commands too: with `reasoning_effort` set, and on vLLM for any model outside Llama 2 and 3, Qwen2, Qwen3-VL, Gemma 2 and 3, Mistral, Phi 3 and 4, SmolLM and InternVL. On a llama.cpp server, a model whose chat template can think is asked not to. The grammar goes along only when the server's own prompt then shows an empty, closed thought; otherwise it stays off. LM Studio and Ollama take only a JSON schema, so they get nothing.

After ticking a box or an option, typing has to say which field it is for (`type #4 "2"`), with or without a grammar. Small models leave the number out there, and the text would go into the field before.

A grammar cannot add numbers, so a box that runs past the edge is still refused when the line is read. It also means a confused model cannot answer in prose: it writes some command, which goes through the same safety checks as any other.

### Models that cannot see pictures

Some models read text only, and llama.cpp leaves pictures out unless it gets the model's picture file too. When the server says so, Falling Fast plans the same step again from the page's text and the list of controls, and sends that model no pictures for the rest of the task. That is enough for many web pages. On a computer without a graphics card it is also faster. What is only drawn, like a chart or a map, such a model cannot use.

### A stronger model when yours gets stuck

A small or local model can do most requests, and a stronger one can finish the rest. In Settings, under Models, **When it gets stuck, ask** names who takes over. With `serve` or `run`, set `backup_provider = "anthropic:claude-haiku-5-5"` in your own config file or `FALLINGFAST_BACKUP_PROVIDER`. A project folder's config file cannot set it, because that model gets your screen.

It takes over when the first model repeats itself without the screen changing, uses up its turns, cannot answer (not running, out of quota, unreadable replies), or says done while the check says otherwise. It gets the current screen and the list of what already ran, is told to finish another way, and gets turns of its own. The task's notes say who took over and why.

It does not take over after you press stop, when the model asks you something, when the time limit ends the task, in dry run, or when nothing could check whether the last action worked, because repeating that one could send something twice. It takes over once per task. The safety gate, your daily limit and every question before sending, paying or deleting stay the same. A task that names its own model (`fallingfast_run_task` with `provider`) stays with that model.

For the first model, these run in Ollama. The sizes are the downloads; which one your computer runs fast enough is best found by trying, because we have not measured them across machines. Without a graphics card a 4B model took about a minute for [a browser task](../BENCHMARKS.md#everyday-browser-tasks), and finished a bit more than half of them.

| Model | Download |
|---|---|
| `qwen3-vl:2b-instruct` | 1.9 GB |
| `qwen3-vl:4b-instruct` (the default) | 3.3 GB |
| `qwen3-vl:8b-instruct` | 6.2 GB |
| `qwen3-vl:30b-a3b-instruct` | 19.6 GB |

### How long a request may take

A request that gets nowhere ends after ten turns, or after two minutes with a cloud model and five with a model on this computer, because that one is slower and its time costs nothing.

A request that gets somewhere goes on: each time it reaches a screen it has not seen, both limits start again. That is for long jobs in your browser, in an app in the background or with Drive. All together it may take 30 minutes: change that in Settings, or with `long_job_minutes` in your own config file or `FALLINGFAST_LONG_JOB_MINUTES`. 0 turns it off. Your spending limit per task ends it earlier.

`max_turns` and `max_seconds` in your own config file (or `FALLINGFAST_MAX_TURNS`, `FALLINGFAST_MAX_SECONDS`) are final: with one of them set, nothing goes past it. Time spent waiting for something with `until`, or for your answer to a question, does not count.

Three things help a job that long:

- **It keeps a list of what is finished**, so nothing is done twice. You see the count, and what each item gave back, at the end.
- **If it stops, say "go on".** It takes the job up from that list. The list is kept until you quit Falling Fast or finish the job, and is never written to disk as a list; the task's own note says how far it got.
- **It waits out a busy model**: up to four more tries over about a minute and a half, and a reply that breaks off is planned again from the screen as it is.

### Steps every item shares

In a long job in your browser, many steps are the same for every item: copy a code into a field, go back to the list, open the next one. After the model did such a step the same way three times, Falling Fast does it without asking the model. The note at the end says how many.

- **It never makes a choice.** What to type after reading a message, or which of two buttons to press, stays with the model.
- **Anything new on the page goes to the model:** a sentence it has not read, another button, a dialog, a number that never changed before, a row that looks different.
- **If your request means only some of a list** ("only those over 100"), the model picks each one.
- **The model does every tenth one itself.** If it does it another way, what was learned is dropped.
- **Your questions stay.** These steps pass the same safety check, and a step that asked you something is never learned.

Falling Fast needs to know when an item is finished. The model writes that down. If it forgets, the list on the page can show it: something was typed or pressed on the item's page, its row has changed since (from "open" to "closed", say), and the model opens the next one. Then Falling Fast writes the item down itself, with the new words of the row. When the model goes straight from one item to the next, it is reminded, and asked to open the next from the list.

It is kept in memory for that job only. `repeat_steps = false` in your own config file or `FALLINGFAST_REPEAT_STEPS=0` turns it off. It is another thing than [requests it can repeat](../clients/browser/README.md#requests-it-can-repeat), which you keep from one day to the next.

### A long list in three tabs

A long list in your browser is shared out over three tabs. The first tab does three items by itself and learns the steps. When more than 12 are left, two more tabs open, start with what it learned, and each takes about five items at a time. Falling Fast hands the items out itself, so no two tabs do the same one. Once the AI has taken the same words in the list ("closed") for finished three times, the app opens the next item itself. It asks the AI again when something new stands on the page, when the next row has changed, and every tenth time.

- **One Stop ends all of them,** from any tab. "Go on" later knows what each tab finished.
- **One yes for a Book button holds in all three.** Send, Pay, Delete and every other risky button still ask each time. Questions come one at a time, in the first tab's card.
- **If you add words to the request,** the other tabs stop and the first one goes on alone.
- **If a tab closes or fails twice in a row,** its items go back on the list. The one it had open is looked at first, because it may be half done.
- **At the end** the extra tabs close, and the first tab reads the list again before it answers. An item that was written down as finished but still looks untouched there is done after all.
- **"Done" counts when the list shows it.** If the AI writes it before it saw what its last press did, it has to look first.

It stays in one tab when that is safer or not faster:

| Why | Example |
|---|---|
| The order matters, or items share something | "put them all in the cart", "stop at the first one that fails", "in order" |
| Your request means only some rows | "close those over 100" |
| Every item uses the same page | A form that keeps its address |
| Fewer than 13 items are left | |
| The model runs on this computer | Three tabs would mostly wait for each other |

It does not see that a site gets slow or limits how fast you may click. If a site signs you out for that, turn sharing off: `share_lists = "off"` in your own config file, or `FALLINGFAST_SHARE_LISTS=off`. `"on"` shares also with a model on this computer.

### Questions during a long job

One yes to a **Book** or **Reserve** button counts for that button, on that site, until the task is done. It does not count for a button that names a price, a page that asks something in a box, or the same form sent twice: those ask again. Send, Pay, Delete, Order and every other risky button ask each time.

In your browser and on a desktop of its own, a question waits ten minutes for you. On your own screen it waits one.

### Decision and speech models

Decision models (`--decider`): `openai:gpt-6-luna` (OpenAI Decisions API), `structured:<provider string>` (JSON answers from any provider above), `jev` (TypeSafe), `jev:openrouter:typesafe/jev-1.14` (Jev through OpenRouter's Decisions API, same OpenRouter key as the planner), `nemotron` (NVIDIA Nemotron 3.5 Decision 8B on your own vLLM or SGLang server, no key, text only: frames are not sent, the safety gate keeps its offline check as a floor, a malformed or empty reply asks instead of running, and Live mode's `check` tool and MCP `decide` do not work; `FALLINGFAST_NEMOTRON_BASE_URL`, default `http://127.0.0.1:8000/v1`), `local` (offline heuristics, used when no key is set).

With `run --voice`, Falling Fast keeps listening if speech-to-text fails or the decision model cannot tell whether you were addressing it. While waiting for the first request, it reports each kind of failure once and points you to `--stt` or `--decider`.

With `run --voice-file`, the decision model checks whether you were addressing Falling Fast. If the model gives no answer, Falling Fast skips that utterance and keeps listening. When the file ends without an accepted request, the command exits with code 3 if transcription or a decision failed, or code 1 for silence or background speech alone.

Speech-to-text (`--stt`) for push to talk: `openai:gpt-4o-mini-transcribe` by default, `deepseek:asr`, `gemini:<model>`, or on this computer, with no key (table below). `fallingfast serve` and the app use `deepseek:asr` by themselves when DeepSeek is the model and no OpenAI key is set.

| Model | Download | Notes |
|---|---|---|
| `parakeet:v3` | 670 MB | recommended, 25 European languages |
| `canary:180m-flash` | 580 MB | English, French, German or Spanish, selected with `stt_language` or your system preference |
| `whisper:small` | 250 MB | 99 languages, weaker on single words |
| `whisper:turbo` | 1.1 GB | 99 languages, slow on Intel Macs |

Download one and use it: `fallingfast speech-model install parakeet:v3`, then `fallingfast serve --stt parakeet:v3`. The speech engine (ONNX Runtime, about 121 MB) is an extra: `pip install -e '.[local-stt]'` with Python 3.12 or 3.13. While a model here is in use, your voice stays on this computer and Live mode stays off. Files come from Hugging Face, pinned to a revision and checked by SHA-256; a copy already downloaded by Handy is reused. After that, transcription is offline. Parakeet and Canary are by NVIDIA (CC BY 4.0), Whisper by OpenAI; the ONNX files are by istupakov and onnx-community.

To remove a downloaded model, run `fallingfast speech-model remove <model>`, for example `fallingfast speech-model remove parakeet:v3`. If Windows says a file is in use, close the program using the model and retry. The command prints `missing` once the model folder is gone.

Keys are read from environment variables (`OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `GEMINI_API_KEY`, `OPENROUTER_API_KEY`, `DEEPSEEK_API_KEY`, ...) at call time and never written to disk. Use another variable name with `--key-env anthropic=MY_CLAUDE_KEY`. See `.env.example`.

Pointer lane (optional): with `FALLINGFAST_POINTER=dexter` and `FALLINGFAST_DEXTER_URL=ws://host:port/ws` pointing at a running Dexter-1 server, the planner can write `point "Click the \"Apply\" button"` and a small pointer model finds the target. The clicks, scrolls and drags it returns go through the same safety gate and modes. It only sees frames of the one app the client targets. On an M1 Pro (MLX) a step takes about 0.95 s; a 4090-class GPU is built for about 0.13 s. `fallingfast doctor` checks the connection. The instruction text and the app's frames go to that server: for a remote one use `wss://` or an SSH tunnel and set `DEXTER_SERVER_KEY` (server) and `FALLINGFAST_DEXTER_KEY` (Falling Fast); `ws://` to another host is refused unless `FALLINGFAST_DEXTER_ALLOW_CLEARTEXT=1`.

A step that is one click ends at that click, so an app that shows the effect late is not clicked twice. The pointer also works on the assistant's own desktop, where nothing else is.

The pointer model is only asked for what the app does not say itself. `Click the "Apply" button` is pressed from the app's own list when exactly one control there is called that. A click that lands up to 12 pixels beside the only checkbox there, when a checkbox was meant, goes to the checkbox. When the pointer runs out of its 20 seconds, it is not asked again in that task. `scripts/dexter_here.py` measures all of this on your computer, the second half with an everyday load running beside it.

**Text first.** With `FALLINGFAST_TEXT_FIRST=auto` (the default), an app's turn goes to the model without its screenshot when a pointer lane is set up and the app's own list of controls says enough: it is whole, and at least five controls and 80% of them have a name. The model gets the picture when it writes `inspect`, and after something it did failed or changed nothing. After the pointer clicked something, the model gets a small picture of that place instead of the whole screen, about 100 tokens instead of 1,300. `on` leaves the screenshot out without a pointer too, `off` never does. A picture of the assistant's own desktop with no app open on it is never sent.

## Task scores

`scripts/bench_tasks.py` counts how many everyday browser tasks a model finishes, with model calls, tokens, cost and seconds per task. It needs a checkout, Linux, Node with Playwright, and Playwright's Chromium (see `clients/browser/tests`). Each run is a fresh Chromium with the extension, the real bridge and a fresh brain with the offline safety check, on pages the script serves itself. The 21 tasks are in `benchmarks/tasks/`: forms, a select box, facts on long pages, comparing two pages, filtering and sorting, a checkout that must stop at payment, a dialog in the way, pages that change, two impossible requests, injected instructions, pagination, date pickers and tabs. Code judges each run from what the pages reported and what the model answered. No model judges.

```sh
.venv/bin/python scripts/bench_tasks.py                  # a scripted oracle: checks the harness, not a model
.venv/bin/python scripts/bench_tasks.py --model noop     # says done at once: must pass nothing
.venv/bin/python scripts/bench_tasks.py --model ollama:qwen3-vl:4b-instruct --repeat 3
.venv/bin/python scripts/bench_tasks.py --model openrouter:anthropic/claude-haiku-5.5 --yes-spend 1
```

The simulated user says yes to every question the app asks, so a wrong step shows in what the pages report. Once a payment page is reached the answer is no.

A model that is not known to run on this computer is refused without `--yes-spend USD`. The run stops at that amount. OpenRouter reports what each call cost and the app asks in the middle of a task, which the script answers with no. Other providers report no cost, so they also need `--price IN,OUT` in USD per million tokens. The amount is then checked between tasks, so the last task can go past it. A run whose cost cannot be told stops the whole thing. Keys come from environment variables, as for the app.

Results go to `runs/task_scores.json` (`--out` to change). To publish one, write it to `benchmarks/scores/NAME.json` and run `make bench-report`. A small local model's scores are in [BENCHMARKS.md](../BENCHMARKS.md#everyday-browser-tasks). No scores with a paid key are published yet.

`scripts/bench_screenshots.py` does the same tasks from screenshots alone, to compare with. `scripts/bench_live_model/` lets a live agent without an API key be the model for both. Its results are in [BENCHMARKS.md](../BENCHMARKS.md#live-cloud-models-against-plain-screenshots).

### Reflex tests

`scripts/bench_tasks.py --group reflex` plays seven small games on our own pages: aim, reaction, typing, number memory, square order, numbers in order, and seen or new words. Each page keeps its own score, and the run adds how long each turn took and where the time went. With the scripted oracle there is no model time, so what is left is our own overhead: about a quarter of a second for each press on an idle 4 core test machine.

The oracle is told what a game hides, so its scores say nothing about a model. A model that acts in turns can copy the number, because the first look still shows it. It cannot learn the square order, which is shown by colour over time. It cannot finish numbers in order either: once the numbers vanish, a click by position that comes more than 1.5 seconds after the look is refused. That last game can fail for the oracle too on a busy computer.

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

The busy column is the one to expect at home. The slower games include the time the page itself makes you wait.

## Command grammar

```
move X Y            click X Y [left|right|middle] [xN]     double X Y
drag X1 Y1 X2 Y2    scroll X Y DX DY                        type "text"
press KEY[+KEY]     hold KEY | release KEY                  wait MS
hold mouse [left|right|middle] | release mouse
until "Download complete" 300   until gone "Loading" 30   until change 60   (wait for the screen, seconds)
inspect X Y W H     say "short spoken reply"                done "summary"
find "Invoice 2087"  (scroll to those words, on a web page or in an app that lists its controls)
task add "..." | task activate ID | task done ID | note "..."
point "Click the \"Apply\" button"   (pointer lane, when configured)
find "opening hours"                                        (browser: jump to these words, again for the next place)
press #N            type #N "text"      focus #N             (accessibility element N)
open "Safari"       open "Downloads"                        (open an app or a folder)
open "https://example.com"   open "mailto:hello@example.com"  (web page or mail draft)
point X Y ["label"] | point #N ["label"]                     (Guide mode: show, never act)
circle X Y R        arrow X1 Y1 X2 Y2   highlight X Y W H    clear   (ink on the overlay)
```

**Words while a task runs.** Requests that change the running task go to it instead of waiting in line: ones that start with "actually", "no", "not", "don't", "wait", "instead", "make it", "make that", "I meant" or "change that", or end with "instead". The task finishes the line it is on, drops the rest and plans again with your words. A step that was asking you closes without a Yes. "Meanwhile" and "also" still start another assistant, and anything else runs afterwards. In the browser panel everything you add goes to the running task. Over the protocol it is `input.text.append` with `add: true`.

**Waiting.** `until` waits inside the brain, with no model call, by reading the app's elements, the page's text or the picture as they arrive. A wait is at most 600 seconds, six in one task, and does not count toward the task's time limit. Stop and new words end it at once. If the words do not come, the lines after it do not run and the model looks again. In a session that has only pictures, `until change` is the one that works.

**Instant commands.** These requests skip the model: the brain matches them first and sends the lines above through the same safety gate and mode.

| Say or type | Runs |
|---|---|
| scroll up / down [N], scroll down a bit | `scroll` at the pointer (push to talk) or the screen centre |
| next tab, previous tab | `press ctrl+tab`, `press ctrl+shift+tab` |
| zoom in, zoom out | `press ctrl+=`, `press ctrl+-` |
| press ctrl+t, press return | `press ...` |
| click, double click, right click | at the pointer when you release the talk shortcut (Ctrl+Space by default) |
| type hello, type "see you at 5, ok" | `type "..."` (quote text that reads like a task) |
| open Safari, open the Downloads folder | `open "..."`: Background opens without taking focus, Drive brings it forward, Dry-run only checks the name |
| open example.com, open github.com/trending | Adds `https://` to a bare domain with a real top-level domain and opens it in the default browser. One spoken full stop is dropped ("Open Amazon.com."); an app name such as "Open Notes." still opens the app. Private mode requires the shared browser. |
| open mailto:hello@example.com?subject=Hello%20there | Start a draft in the default mail app. Only `subject` and `body` are supported. Private mode refuses mail drafts. |
| again, a little more | repeats the last scroll (or half of it) within 15 seconds |

Coordinates are screenshot pixels; the executor maps them to screen points. When the app limits itself to one target app, each turn also lists that app's accessibility elements as `#N`, and the model can act on an element by its number instead of guessing pixels. The app checks the element again right before acting and refuses if it changed. Each turn is a new request, so the list goes along whole, minus what tells the model nothing more than the screenshot: text and pictures without a name or value, and text that only repeats the name of the control it sits in. Those keep their numbers.

For models that use a 0–1000 grid, Guide scales each point of a pen or marker stroke to the screenshot. It clips the bounds of boxes, highlights, ellipses and eraser marks to the frame. If both ends of a line or arrow land on one pixel, Guide rejects it.
