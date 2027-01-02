# Real desktop checklist

What only a real desktop can prove. Tests in CI use fakes and an offscreen
screen, so nothing below counts as working until someone has ticked it.

**How to use it**

- Do one part at a time. Parts 1 to 7 never take over your mouse.
- Tick a line only when you saw it happen. If not, write what happened under it.
- Start in **Dry run**. It plans every click and posts nothing.
- Use a scratch document and a test folder, never real mail or real files.
- If anything runs away: **Super+Esc** (Windows: Win+Esc) stops everything. On Plasma it is **Super+Alt+Esc**, since Plasma keeps Super+Esc for System Monitor.

**Results:** desktop, Plasma or Windows version, screens and scaling, date:

## 1. Start and look (10 minutes)

- [ ] Open **Falling Fast** from the app menu. Expect: a tray icon, no terminal or console window.
- [ ] The very first start. Expect: **Get started** opens by itself. Skip it, quit and start again: it stays away, and Settings, Is it ready?, **Get started** brings it back.
- [ ] Click the tray icon, then click it again. Expect: the popover opens, then closes and stays closed.
- [ ] Right click the tray icon. Expect: the menu, with Quit. Quit also ends the brain (`ss -ltn | grep 8765` shows nothing).
- [ ] Put a busy photo behind the popover. Expect: every word is easy to read. Plasma blurs behind the glass; on Windows the glass is nearly solid, with a soft shadow and no box around it.
- [ ] Switch the desktop between light and dark. Expect: Liquid Glass in light, Smoked glass in dark, without a restart.
- [ ] Turn animations off (Plasma: Animation speed instant; Windows: Animation effects off). Expect: the app stops moving too.
- [ ] Turn on Start at login, log out and in. Expect: it starts once, quietly.

## 2. Keys and voice (10 minutes)

- [ ] First start on Plasma. Expect: one dialog that lists both "Falling Fast: tap to open, hold to talk" and "Stop Falling Fast".
- [ ] Tap **Ctrl+Space**. Expect: the popover opens and you can type at once.
- [ ] Hold **Ctrl+Space**, speak, let go. Expect: "Listening", then your words as a request.
- [ ] Hold it, switch windows, then let go. Expect: listening still ends.
- [ ] Hold it for more than two minutes. Expect: it stops at 120 seconds by itself.
- [ ] Settings, turn on **Listen for "hey falling fast"** and wait for the download. Say "hey falling fast, what is on my screen" from where you usually sit. Expect: the drop says "Listening", stops about a second after you do, and the request has no "hey falling fast" in it. Say it ten times and note how many it heard. Leave it on for an hour with music or a call and note any false starts. Turn it off: the desktop's microphone sign goes away.
- [ ] Turn spoken replies on and ask something. Expect: the desktop's voice reads the reply; Stop silences it.
- [ ] Save a key in Settings, quit, start again. Expect: the key is still there (KWallet or Windows Credential Manager) and never appears in `~/.fallingfast` or the settings file.

## 3. A first request, Dry run and Guide (10 minutes)

- [ ] Wayland: send a request that needs the screen. Expect: Plasma's screen sharing dialog, once.
- [ ] Quit, start, ask again. Expect: no dialog. Delete `~/.config/fallingfast/portal-tokens.toml` and the dialog comes back.
- [ ] Revoke the share in Plasma's settings, ask again. Expect: the dialog, not an error.
- [ ] Guide: "show me where to change the wallpaper". Expect: the drop flies to the right spot; ink lands where it should on **each** screen, also with mixed scaling.
- [ ] Click through the drop and the ink. Expect: the window underneath gets the click.
- [ ] Take a screenshot while the drop shows. Windows: it is not in the picture, also right after you clicked the pill.
- [ ] X11: put a window over the overlay. Expect: the overlay stays on top.

## 4. The confirm pill (10 minutes)

Use a scratch document that has a button named Delete or Send that does no harm.

- [ ] Ask for a risky step and approve it. Expect: it runs once.
- [ ] Ask again and let the countdown end. Expect: **it does not run**. The pill leaves, the tray icon gets an exclamation mark, and the question waits in the popover. Approve it there: it runs once. Ask again, let it end and press Cancel: it does not run.
- [ ] Ask again, let the countdown end and leave it for 10 minutes. Expect: the question is gone everywhere and nothing ran.
- [ ] Ctrl+Enter approves and Esc cancels from the popover.
- [ ] Settings, Safety: turn **Ask before risky steps** off, ask for the same harmless step. Expect: no question. Turn it on again: it asks. Quitting an app asks either way. (Do not test **Block dangerous commands** on a computer you care about.)
- [ ] Turn **Check for risk on this computer only** on, ask for a click. Expect: Activity shows no safety check.
- [ ] Turn a screen reader on during a countdown. Expect: the clock stops.

## 5. Background, Private and three assistants (15 minutes)

- [ ] Private: pick one app. Expect: only that app is seen. Open a second window of the same app and one of another app: neither is acted on.
- [ ] Open a password manager (in the default list) with another window half over it, then ask "what is on my screen" without Private. Expect: the model cannot read any of the password manager, and does read the window over it. Drag, minimize and restore it and ask again. Repeat with a see-through terminal over it, maximized windows, two screens and scaling. On Plasma 6.6+ Wayland: your own screenshot also lacks it, and has it again within a few seconds of Quit (and after `kill -9` of the tray). On GNOME: Settings says it does not work.
- [ ] Press the four corners in the ask field, drag a box around some text and ask "what does this say". Expect: the dim layer covers every screen and its panels, Esc closes it, the answer is about the box alone. Repeat on the second screen and with a scaled one, by voice, and with the popover over the box.
- [ ] Wayland Private: pick an app with one window, then an XWayland app, then a HiDPI screen. Expect: every listed place matches the picture, or no element list at all.
- [ ] Background: change a text field while you type elsewhere. Expect: your pointer and focus never move.
- [ ] Lock the screen (Plasma and Windows), then have another device or a schedule send a request. Expect: nothing is typed or clicked and the answer says the screen is locked. Unlock: it works again.
- [ ] Restart. Expect: the app you picked is remembered.
- [ ] Give a request, then "meanwhile" and a second and a third. Expect: three cards, each with its own reply, and no two using the input at once.
- [ ] Stop one card. Expect: the other two go on. Super+Esc stops all three.
- [ ] Close the popover and let a model request end. Expect: a notification says Done with your request, a click on it opens the popover, and Activity has the answer with a Copy button. Do the same with "meanwhile ...": its card is still there when you open the popover, and goes 5 seconds later.
- [ ] Choose Guide, quit and start. Expect: Guide. Choose Drive, quit and start. Expect: Dry run.
- [ ] Settings, Browser, Set up (also on Windows). Expect: only the browsers you have; "Connected." within a few seconds of adding the extension.
- [ ] Run one instant command ("scroll down") and one model request, then open Activity. Expect: the instant one has an **Instant** badge and says "Done", "Sent" or "Not checked", never more than it knows; the model one shows its tokens.
- [ ] Save a workflow and run it. Expect: it runs, and a risky step in it still asks.

- [ ] Load the [browser extension](../browser/README.md), pick **Browser**, close its panel and ask for something on a website. Expect: a tab opens behind yours, your own tab stays in front, no screen sharing dialog, and the answer shows in the tray.
- [ ] Ask it to press a harmless button named Delete. Expect: the question shows in the tray and in the panel; answering one closes the other.

- [ ] Linux, with `xorg-server-xvfb` and `openbox` installed: Background, **Own desktop** on, then "open KCalc and add 12 and 30" while you type in another window. Expect: nothing opens on your desktop, your pointer and focus never move, no screen sharing dialog, and the popover shows a picture of its desktop. Turn it off. Expect: KCalc is gone (`pgrep kcalc` finds nothing).
- [ ] The same with an app that is already open on your desktop and allows one copy, such as Firefox. Expect: it says so and opens nothing.
- [ ] KDE Plasma, own desktop on a hidden KWin: start Falling Fast with `FALLINGFAST_OWN_DESKTOP=kwin`, then the KCalc item above again, and one with Kate ("write a list of five fruits"). Expect the same: nothing on your desktop moves, the popover shows the picture, and clicks land. Then "find" something far down a long list in Dolphin.
- [ ] Own desktop: open Chromium, then an Electron app (VS Code, say) that is not running on your desktop. Expect: each request lists the app's controls and presses them by number.
- [ ] Windows, Background with **Own desktop** on: "open Notepad++" (or another classic app you have, not running yet), then ask it to type two lines while you type elsewhere. Expect: nothing opens on your desktop, your pointer and focus never move, and the popover shows a picture of it. Then "open Calculator". Expect: it says that Store apps cannot run there.
- [ ] Windows Private: start Edge or an Electron app fresh, pick it and ask for something on its page at once. Expect: the first answer already uses the page's controls.

- [ ] Background with no app picked and Own desktop off: say "open KCalc" (Windows: "open Calculator"). Expect: it opens on your own desktop with no model call and becomes the app to work in. Then "open Downloads" opens the folder, and "open the March invoice" is an ordinary request.

- [ ] "in 2 minutes remind me to stretch". Expect: it is listed under Later in the popover, then a desktop notification comes. Do it again and press ×. Expect: nothing comes.
- [ ] "in 1 minute open Files", then start a longer request. Expect: Files opens when that one ends.
- [ ] Private with a text editor: "tell me when "done" appears", then type done. Expect: a notification within about 15 seconds.

## 6. Local models and other AIs (20 minutes, plus downloads)

- [ ] Settings, Local model: Ollama on this PC. Expect: a request works with no key and the network unplugged.
- [ ] The same model on the home box through an SSH tunnel. Expect: it works; a plain http address on the network shows a warning.
- [ ] Install Dexter from the tray. Expect: progress, then a measured time per step. The processor version installed on one Windows laptop, and its Intel graphics version was tried there by hand, not from the tray. Write down the PC, the time and any error (AMD ROCm on the Ryzen AI Max is untried).
- [ ] Pointer on Auto. Expect: Settings says which pointer was picked and its time, or Off with the reason.
- [ ] Private mode: "click the search box" with Dexter, then with the small pointer through Ollama. Expect: both land on it.
- [ ] Quit while Dexter runs. Expect: no Dexter, Ollama or uv process stays that the app started.
- [ ] Copy the Claude Code line from Settings, run it, and let Claude Code do a step. Expect: its request and its pill show in the tray.
- [ ] Turn the HTTP switch on, call it without the token, then with it. Expect: refused, then allowed. Turn it off: the port closes.

## 7. Efficiency on your hardware (15 minutes)

The limits are guesses until measured on a real desktop.

- [ ] Popover closed for a minute: under 1% CPU.
- [ ] Ctrl+Space tap: the popover shows in under 150 ms.
- [ ] Three assistants open: under 200 MB for the app.
- [ ] Your own providers: `python clients/tray/scripts/bench.py --real --report clients/tray/BENCH-real.md`. It spends real tokens. The report keeps voice and text apart.

## 8. Drive: the real mouse and keyboard

**Drive is locked in every build until this part passes.** Each desktop has
its own switch in `clients/tray/src/platform_flags.rs`. Turn on only yours,
in a local build, and run the lines for it. Close everything you care about
first. When every line for a desktop is ticked, its switch can be committed.

| Desktop | Switch | Lines that unlock it |
|---|---|---|
| Plasma Wayland | `DRIVE_ENABLED_WAYLAND` | All desktops, Wayland |
| X11 | `DRIVE_ENABLED_X11` | All desktops, X11 and Windows |
| Windows | `DRIVE_ENABLED_WINDOWS` | All desktops, X11 and Windows, Windows only |

### All desktops

- [ ] Pick Drive the first time. Expect: the consent sheet. Not now and Esc keep Drive locked.
- [ ] Allow Drive. Then turn it off in Settings. Expect: Drive is locked again.
- [ ] A request with a click, a drag and some typing in a scratch document. Expect: every one lands, also on a second screen with other scaling.
- [ ] Stop, Super+Esc, a takeover and quitting, each in the middle of a drag and of a held Shift. Expect: **no key or button stays down**. Type a few letters to check.
- [ ] While it acts, take over with the mouse. Expect: it stops before the next command.

### Wayland

- [ ] First Drive request. Expect: one Plasma dialog for remote control and the screen; none the next time.
- [ ] The sheet says to move the mouse or press Super+Esc, and that typing does not stop Drive. Check that both are true.
- [ ] Let Drive do ten moves and two fast drags without touching anything. Expect: it never stops itself.
- [ ] Move the mouse a little (a few pixels), then more than about 24. Expect: only the second stops it.
- [ ] Keep the screen still and move the mouse. Expect: it still notices.
- [ ] Move the mouse on a screen that is not shared. Known limit: it may not notice. Write down what happens.
- [ ] Decline the dialog. Expect: that request fails, and the next one asks again.
- [ ] Wait a minute after the last request. Expect: Plasma's recording indicator goes off.
- [ ] Clicks still land well: the pointer is not drawn in Drive's pictures here.

### X11 and Windows

- [ ] Settings, "Shake the mouse to open" on. Shake quickly: it opens. Work normally for ten minutes, also in a drawing app. Expect: it never opens by itself.

- [ ] Typing stops Drive, and so does Esc twice.
- [ ] X11 with two keyboard layouts (say English and Russian) and Caps Lock on: let Drive type "Hello". Expect: exactly that in both layouts, with Caps Lock and the layout left as they were.
- [ ] A held Shift that Drive pressed itself does not make its next step fail.

### Windows only

These are the open points of `TODO(drive)` in `clients/core/src/runner.rs`.

- [ ] Take over in the middle of a long typed text. Expect: typing is cut short and nothing stays held.
- [ ] Private with Drive: a click outside the chosen app. Expect: refused.
- [ ] Private with Drive: bring another app to the front while it types. Expect: refused, not typed into the other app.
- [ ] An app that runs as administrator. Expect: a plain refusal, not silence.
