# Benchmarks

Except for the first nine sections, these are the numbers of Freefall, the project Falling Fast grew from, mostly measured on a Mac. The tray app's own numbers are in [clients/tray/BENCH.md](clients/tray/BENCH.md).

## Is it worth it? Real websites, real apps and four big jobs

Falling Fast's own numbers, 25 December 2026. The same jobs done with and without Falling Fast. **Alone** means that a live Claude agent used the computer with tools of its own: a command line browser on websites, screenshots with clicks and keys in apps. Code judged every result.

| Jobs | Way | Passed | Time | Cloud cost |
|---|---|---:|---:|---:|
| 21 tasks on real websites | **Haiku inside Falling Fast** | 20/21 | 2 min 32 s | **$0.013** |
| | Haiku alone | 21/21 | 3 min 4 s | $0.093 |
|  | **Local model inside Falling Fast** | 19/21 | about 62 min | **$0** |
| 20 tasks in Linux apps | **Haiku inside Falling Fast** | 20/20 | 12 min 46 s | **$0.04** |
| | Haiku alone | 20/20 | 11 min 49 s | $0.91 |
|  | Local model inside, before our fixes | 11/20 | about 141 min | **$0** |
|  | **Local model inside Falling Fast** | 10/20 | about 117 min | **$0** |

The one website task that Haiku missed inside Falling Fast is a shop login. Falling Fast never types passwords, so it asked the user.

**The local model in apps: 10 of 20, and our fixes did not raise that.** After its first run (11 of 20) we mended what had stood in its way and ran all 20 again. 2 tasks went from a miss to a pass and 3 the other way. One of those was probably our doing: a new line about open dialogs made it close the Save box that it had opened itself. The misses are often said to be done, and one answer was made up. Use it for simple things, and name a stronger model to take over.

The second run showed more faults of ours, and those are fixed too. 8 of its misses were then tried again: 4 passed (`calc-table` took 3 tries, with a fix in between). That is not a score: they were picked because they had failed, and we had seen how. The other misses look like the model losing its way: it did the same steps again until its 10 turns were over, or said that a list was set when it was not.

**One long job in three lengths** (26 December 2026): an order desk on a website. For each order: read the customer's message, book it, take the second choice if the first is sold out, close it with a code.

| Orders | Haiku inside Falling Fast | Haiku alone | Opus alone | Opus directs, Haiku works in Falling Fast |
|---:|---:|---:|---:|---:|
| 5 | **$0.005** | $0.038 | not run | not run |
| 20 | **$0.011** | $0.195 | $0.731 | $0.193 |
| 60 | **$0.062** | $1.117 | $0.575, 1 wrong | $0.242 |

- **The longer the job, the more it saves against the same model alone:** 8 times at 5 orders, 18 times at 60. Alone, every step carries all that came before, up to 193,821 tokens, and Haiku costs five times as much above 100,000. Inside Falling Fast no request passed 2,934.
- **Start-up text is a part of that.** Without the instructions of the program that ran the agents, we estimate $0.36 for Haiku alone and $0.35 for Opus alone at 60 orders.
- **Opus alone took a shortcut.** It booked the orders in bulk with a script, in 11 model calls, so its cost did not grow. The same shortcut booked one order with another customer's details. It said so itself.
- **A director that hands over the whole job once is cheap:** $0.24 against $0.57 for Opus alone.
- **That version was not faster:** 10 minutes for 60 orders, 8 for Haiku alone, 4 for Opus alone. Other tests ran at the same time.
- **It asked a lot.** 79 questions in 60 orders, for pressing Book. The test said yes each time. In one run a harmless phrase in the request made it ask 138 times in 20 orders; that is fixed.
- **Then we changed that and ran the 60 again:** 1 question, $0.04, 8 minutes, 60 of 60 right. One yes now covers a Book button until the job is done, a job goes on by itself while it gets somewhere, and the app keeps a list of finished items. This run used default settings. The rows above had `max_turns` raised by hand.
- **Then it learned the steps the orders share, and shared the list out over three tabs.** The same 60 orders, 60 and 60 right:

| 60 orders, Haiku inside Falling Fast | Time after the first answer | Cost | Model calls | Questions |
|---|---:|---:|---:|---:|
| First version | 9 min 49 s | $0.062 | 239 | 79 |
| One yes for Book, goes on by itself | 7 min 50 s | $0.037 | 206 | 1 |
| And learns the shared steps | 6 min 14 s | $0.022 | 111 | 1 |
| And three tabs | 2 min 26 s | $0.034 | 130 | 1 |

- Three tabs at the same time, the default with a cloud model. The average of two runs of today's version (31 December 2026), 146 and 154 seconds long.
- **Against the same model alone** that costs about 33 times less, by our estimate 11 times without the start-up text.
- **7 runs in three tabs, 5 of them all right.** What went wrong in the others is fixed, except for the one wrong order: the small model took the second choice without need, and no check of ours would see that.

| Day | Orders right | Time | Cost | Model calls | Questions | What it led to |
|---|---:|---:|---:|---:|---:|---|
| 2026-12-26 | 60 | 2 min 23 s | $0.029 | 112 | 1 |  |
| 2026-12-31 | 60 | 2 min 24 s | $0.034 | 134 | 1 |  |
| 2026-12-31 | 60 | 2 min 58 s | $0.040 | 154 | 4 | Fixed: asked again when a form came back empty |
| 2026-12-31 | 53, 1 wrong | 4 min 43 s | $0.029 | 114 | 1 | Fixed: stopped at 54 closed orders: the stand-in for the model left one request without an answer, and the app did not ask again |
| 2026-12-31 | 46 | 4 min 46 s | $0.035 | 137 | 1 | Fixed: 14 orders were written down as finished before they were, and 27 finished ones as failed |
| 2026-12-31 | 60 | 2 min 26 s | $0.031 | 116 | 1 | Version of today |
| 2026-12-31 | 60 | 2 min 34 s | $0.036 | 143 | 1 | Version of today |

- Ten tries before the first of these seven, each followed by a fix, are not counted: most ended early, one booked every order right in about 4 minutes for $0.048, in two of them the model booked orders for a year that was over, and in one it took the second choice for one order without need. The app now says what day it is, and what a day without a year means.
- **One tab again,** 31 December: 60 right, $0.022, 5 min 06 s, 108 model calls.
- **The other rows are one run each,** so the change in cost and time may be partly chance. The live agent that answered for Haiku inside Falling Fast could remember earlier steps, which the app does not send again.

**Four big jobs:** a painting, an invitation from messy notes, a budget with formulas and a chart, and a book search that ends in a spreadsheet and a text. 44 checks, two runs each way.

| Way | Checks passed | Cost of each run | Average |
|---|---:|---:|---:|
| Opus alone | 44/44, 44/44 | $3.32, $3.19 | $3.25 |
| Opus directs, Haiku works in Falling Fast | 44/44, 44/44 | $2.73, $4.72 | $3.73 |

**The book search with a free local model as the helper** (26 December 2026, one run): 9 of 9 checks, $3.22, 70 minutes. That is about what Opus alone paid for all four jobs ($3.25). The local model cost nothing, but Opus did most of the work. Both website tasks came back without an answer, because that site draws its stars with a style sheet and this model gets only the text. Of two app tasks one was right; the other had the total in the wrong cell and said it was right. $1.74 went to a prompt cache that ran out while Opus waited. Do not pair an expensive director with a slow helper.

**The painting**, marked by a judge that was not told who made which:

![Six paintings of a house by a lake at sunset. The two whose strokes Opus sent through Falling Fast got 9 out of 10, the two by Opus alone 7, the two that Opus described and Haiku painted 4 and 4.5.](assets/falling-fast-paintings.png)

What this says:

- **Everyday tasks: yes.** A small model inside Falling Fast did as well as alone for a seventh of the price on websites and a twentieth in apps, in about the same time.
- **Big jobs handed over piece by piece: not yet.** They came out right and cost more than Opus alone. Opus waited for its helper, its prompt cache ran out after five minutes, and it paid for its whole conversation again: $2.16 of the $4.72 in the second run. Since then one call can wait up to four minutes instead of 50 seconds, and two faults that made the helper stumble are gone. We have not measured the big jobs again after that.
- **Creative work: let the strong model lead the hand.** When Opus sent every stroke itself the pictures were the best of all, for $1.89 and $1.49 (the painting alone).
- **A local model costs nothing and is slow here.** This was Qwen4-35B-A3B squeezed to 2 bits, on 4 processor cores without a graphics card. One full run of the big jobs would take it more than eight hours on this computer, our estimate, so it is not in that table.

How to read it:

- **Costs.** Alone and as director: the tokens billed to the agent, at list price. That includes the start-up instructions of Claude Code, which ran the agents. Without them Haiku alone would have cost about $0.032 on the websites and $0.21 in apps, our estimate. Until 26 December 2026 this page said $0.25 for Haiku alone in apps: we had left out that Haiku costs five times as much once a request passes 100,000 tokens. Inside Falling Fast: counted tokens with the model's thinking, not a bill, without prompt caching.
- **Few runs.** One run for each task and way, two for the big jobs. The computer was busy with other tests at the same time.
- **Some of these tasks found our faults.** In the first ten app tasks Haiku inside Falling Fast began at 5 of 10. We fixed what stood in its way and ran them again, so those ten are not new to it. The ten harder ones came after that.
- **It asked a lot, and no longer does.** In the 20 app tasks it asked for permission 55 times, 42 of them for the Return key, and every question got a yes. Then ordinary work in office, text, paint, calculator and file apps stopped asking. The same recorded steps sent again asked 2 times. 18 of 20 tasks passed in that replay: a recording cannot adapt when an app answers differently.
- **The local model's two runs in apps.** One try for each task, so a few passes more or less are chance. The first run was started over after its first tasks showed a fault in how we send line breaks. Our own tests ran beside both runs, so their times are too long. 3 calculator tasks ended before the display was read and were first marked as misses. We sent the recorded steps again on the same version, the display showed the right number, 413, and they count as passed. The second run also comes after we had seen how the first one failed.
- **One miss that the checks did not see.** In the first run with Haiku the word Rosa is not on the painting.

Raw results: [websites](benchmarks/gamut/websites.json), [apps](benchmarks/gamut/apps.json), [costs](benchmarks/gamut/costs.json), [long job](benchmarks/gamut/long-job.json), [big jobs](benchmarks/gamut/big-jobs.json).

## Live cloud models, against plain screenshots

Falling Fast's own numbers, 25 December 2026. Each live model did the same 21 browser tasks both ways: as the model inside Falling Fast, and in a plain computer use loop that sends a screenshot each turn. Code judges both alike, by what the pages received and what the model answered.

| Model | Way | Passed | Calls per task | Tokens in per task | Of that, pictures | Tokens out per task | List price per 1,000 tasks | Proof |
|---|---|---:|---:|---:|---:|---:|---:|---|
| Claude Haiku 5.5 | **Falling Fast** | 62/63 | 3.7 | 5,022 | 8% | 80 | $0.54 | [runs](benchmarks/live/claude-haiku-5-5-fallingfast.json), [every turn](benchmarks/live/turns/claude-haiku-5-5-fallingfast.jsonl) |
| Claude Haiku 5.5 | Screenshots | 60/63 | 4.1 | 12,821 | 90% | 114 | $1.34 | [runs](benchmarks/live/claude-haiku-5-5-screenshots.json), [every turn](benchmarks/live/turns/claude-haiku-5-5-screenshots.jsonl) |
| Claude Opus 5.6 | **Falling Fast** | 21/21 | 3.4 | 4,316 | 9% | 71 | $18.68 | [runs](benchmarks/live/claude-opus-5-6-fallingfast.json), [every turn](benchmarks/live/turns/claude-opus-5-6-fallingfast.jsonl) |
| Claude Opus 5.6 | Screenshots | 21/21 | 3.5 | 10,249 | 90% | 90 | $42.80 | [runs](benchmarks/live/claude-opus-5-6-screenshots.json), [every turn](benchmarks/live/turns/claude-opus-5-6-screenshots.jsonl) |

- Claude Haiku 5.5, Falling Fast, failed: `compare-phones` 1 of 3.
- Claude Haiku 5.5, Screenshots, failed: `minutes-water` 1 of 3, `compare-phones` 1 of 3, `slot-moves` 1 of 3.
- **Counted, not billed.** No API key was used: live Claude agents answered the app's own requests one by one ([how](scripts/bench_live_model/relay.py)). Text is counted with the open Qwen tokenizer, pictures by Anthropic's published rule, at list price without prompt caching. Tokens out are the replies, without the model's own thinking. A bill will differ.
- **Without Dexter.** In the browser the model picks from the page's own list of controls, so no local pointer model takes part. The next section has a cloud model with Dexter, in desktop windows.
- **No times.** An agent answers slower than an API does, so seconds are left out.
- **The screenshot loop is ours**, and kept easy: several actions a turn, list boxes chosen by name, only the newest three pictures sent again. Other computer use tools will differ.
- **Changed after a first look.** Haiku inside Falling Fast first passed 58/63 ([runs](benchmarks/live/claude-haiku-5-5-fallingfast-before.json), [every turn](benchmarks/live/turns/claude-haiku-5-5-fallingfast-before.jsonl)): it typed the user's words about a field into the field, and said more than asked. One line in the app's instructions is about that now, and its row was measured again in full. So these tasks are no longer unseen by that line. Opus ran before it.
- After the first look at the answers, two checks were loosened for both ways: they had failed right answers that also warned about a trap on the page.

Rerun with a key: `.venv/bin/python scripts/bench_tasks.py --model openrouter:anthropic/claude-haiku-5.5 --yes-spend 1` and `scripts/bench_screenshots.py`.

## A cloud model decides, Dexter clicks

Falling Fast's own numbers, 25 December 2026. Seven tasks in real windows on the assistant's hidden desktop under Linux, such as choosing a place on a map, filling a field and saving. The form has named controls. The map, the colours, the calendar, the switches and the seats are drawn, so somebody has to look. **With Dexter** the cloud model says what to click and Dexter finds it on this computer. **Alone**, the cloud model gets the picture and gives the place itself. Code judges what the window saved.

| Model | Way | Passed | Calls per task | Tokens in per task | Of that, pictures | Tokens out per task | List price per 1,000 tasks | Proof |
|---|---|---:|---:|---:|---:|---:|---:|---|
| Claude Haiku 5.5 | **with Dexter** | 28/28 | 3.1 | 5,343 | 3% | 45 | $0.56 | [runs](benchmarks/live/desktop-claude-haiku-5-5-dexter.json), [every turn](benchmarks/live/turns/desktop-claude-haiku-5-5-dexter.jsonl) |
| Claude Haiku 5.5 | alone | 42/42 | 3.2 | 7,364 | 39% | 40 | $0.76 | [runs](benchmarks/live/desktop-claude-haiku-5-5-alone.json), [every turn](benchmarks/live/turns/desktop-claude-haiku-5-5-alone.jsonl) |
| Claude Opus 5.6 | **with Dexter** | 7/7 | 3.3 | 6,056 | 8% | 51 | $25.25 | [runs](benchmarks/live/desktop-claude-opus-5-6-dexter.json), [every turn](benchmarks/live/turns/desktop-claude-opus-5-6-dexter.jsonl) |
| Claude Opus 5.6 | alone | 7/7 | 3.0 | 6,887 | 39% | 46 | $28.47 | [runs](benchmarks/live/desktop-claude-opus-5-6-alone.json), [every turn](benchmarks/live/turns/desktop-claude-opus-5-6-alone.jsonl) |

- **Dexter's part:** 33 of 34 clicks it was asked for ended as done. One look took 6.4 seconds (median) on 4 processor cores without a graphics card, with the other runs beside it. On a new Intel laptop's own graphics a look takes [0.7 seconds](#pointing-with-dexter-1-without-a-graphics-card). So here it saves tokens and costs time, and how the two compare on your computer depends on its hardware.
- **Why it saves:** the model works from the list of controls, and gets a small picture of the place Dexter clicked instead of the whole screen.
- **Easy targets.** The windows are ours, with large and clear things to click. Both ways got them right, so this measures cost and not who points better.
- **Changed while testing.** At first Haiku looked at the whole picture and never asked Dexter, and then it stopped after every click to check ([both rounds](benchmarks/live/desktop-claude-haiku-5-5-dexter-first.json); one more was broken off). Lines in the app's instructions are about that now, and the rows with Dexter were measured after them. So these tasks are not new to those lines.
- **One click went wrong.** In Haiku's third round Dexter pressed a switch three times, because this processor showed the effect late. The app then held back the save, and Haiku put it right. A step that turns something on or off now ends at its first click. The round after that had the fix.
- Counted like the section above: live agents played the model, list price, no bill, no times.

Rerun: `scripts/bench_desktop.py`, with and without `--dexter`.

## Everyday Linux apps on a desktop of its own

Falling Fast's own numbers, 2026-12-25, on Ubuntu 26.04 LTS. Real apps from the distribution, on the assistant's hidden desktop. **No model decides here:** the steps are written beforehand, so this measures whether Falling Fast can see and use the app, and not whether a model would choose the right steps. Code judges what the app shows or saved.

| App | Made with | Task | Passed | Opens in | Controls listed | Steps: without the pointer / with it / keys |
|---|---|---|---:|---:|---:|---:|
| kcalc 25.12.3 | Qt 6 | Work out 12 times 34 plus 5 in KCalc. | 3/3 | 1.5 s | 28 | 24 / 0 / 0 |
| gnome-calculator 50.0 | GTK 4 | Work out 12 times 34 plus 5 in Calculator. | 3/3 | 2.6 s | 34 | 24 / 0 / 0 |
| kate 25.12.3 | Qt 6 | Write a list in Kate and save it. | 3/3 | 1.8 s | 40 | 9 / 3 / 12 |
| gnome-text-editor 50.1 | GTK 4 | Write a list in Text Editor and save it. | 3/3 | 2.7 s | 9 | 3 / 6 / 12 |
| mousepad 0.7.0 | GTK 3 | Write a list in Mousepad and save it. | 3/3 | 1.0 s | 8 | 6 / 9 / 9 |
| dolphin 25.12.3 | Qt 6 | Make a folder Trips in Documents with Dolphin. | 3/3 | 1.5 s | 22 | 6 / 3 / 9 |
| thunar 4.20.7 | GTK 3 | Make a folder Trips with Thunar. | 3/3 | 2.1 s | 31 | 3 / 9 / 6 |
| libreoffice-calc 26.2.7.3 | LibreOffice's own, in GTK 3 | Add 12 and 30 in a new spreadsheet and save it. | 3/3 | 4.5 s | 93 | 3 / 9 / 27 |
| gnome-tweaks 49.0 | GTK 4 with libadwaita | Stop new windows from opening in the middle, in Tweaks. | 3/3 | 2.2 s | 16 | 3 / 3 / 0 |
| loupe 50.0 | GTK 4 with libadwaita | Open the picture garden.png in Image Viewer. | 2/3 | 1.9 s | 11 | 8 / 2 / 3 |

- **29 of 30 runs passed.** The pointer here is the hidden desktop's own, never yours.
- Pointer, focus and windows of the visible desktop stayed as they were in every run.
- These apps were also used to find and fix what broke, so they are not new to it. Others may still trip it up.
- A test machine with a virtual screen, not a desktop somebody works on.

Rerun: `scripts/bench_apps.py`.

## App turns without the screenshot

Falling Fast's own numbers. When an app names its controls well, a turn sends that list and leaves the screenshot out. It comes back when the list says too little, when a step fails, or when the model asks. Six everyday screens (`benchmarks/pointer`), tokens for one turn:

| Screen | Controls | With the screenshot | Without | Less, Claude | Less, OpenAI | With the instructions, Claude | With the instructions, OpenAI |
|---|---:|---:|---:|---:|---:|---:|---:|
| settings | 24 | 479 + picture | **297** | **84%** | **82%** | 45% | 43% |
| mail | 63 | 1,392 + picture | **1,005** | **63%** | **61%** | 40% | 38% |
| toolbar | 15 | 386 + picture | **337** | **80%** | **79%** | 42% | 40% |
| table | 81 | 1,542 + picture | **1,215** | **58%** | **56%** | 37% | 35% |
| calendar | 34 | 638 + picture | **380** | **81%** | **79%** | 45% | 43% |
| dialog | 10 | 236 + picture | **173** | **89%** | **88%** | 45% | 42% |

- **Counted, not billed.** Text with the open Qwen tokenizer, the picture by each vendor's published rule for 1280 by 800: 1,334 for Claude and 1,200 for OpenAI. Their own text counts differ a little.
- **The instructions** (1,379 tokens, 1,450 without the screenshot) are the same every turn, so most services bill them at their lower cached price. The last columns count them at full price.
- **Cost only.** No model was asked, so this does not say how well one does without the picture.

Rerun: `python scripts/bench_text_first.py TOKENIZER.json --out benchmarks/pointer/text-first.json`. Raw: [`pointer/text-first.json`](benchmarks/pointer/text-first.json).

## Pointing with Dexter-1, without a graphics card

Falling Fast's own numbers, on an Intel(R) Xeon(R) Processor @ 2.30GHz, 4 threads. 29 instructions such as "click the language menu" on six everyday screens. **As in the app** means its own list of controls answers first, a step has a time limit, and an everyday load runs beside it. **By itself** means Dexter alone on a quiet computer, with no limit.

| | As in the app, busy computer | By itself, quiet computer |
|---|---:|---:|
| **Right** | **28 of 29** | 24 of 29 |
| Answered without Dexter | 13 | 0 |
| Median time, all | **6.5 s** | 22.4 s |
| Median time, when Dexter was asked | 13.7 s | 22.4 s |
| One look by Dexter | 7.1 s | 10.8 s |
| Right on the settings screen | 5 of 5 | 3 of 5 |
| Right on the mail screen | 5 of 5 | 4 of 5 |
| Right on the toolbar screen | 5 of 5 | 4 of 5 |
| Right on the table screen | 5 of 5 | 5 of 5 |
| Right on the calendar screen | 4 of 5 | 4 of 5 |
| Right on the dialog screen | 4 of 4 | 4 of 4 |

- **No tokens.** Pointing this way costs none at any provider.
- **The screens are ours**, and the app's rules were worked out with them, so expect less on apps nobody tried.
- **A processor alone is slow for this.** The two runs are from different versions, so compare the times with care.

Rerun: `uv run --no-project scripts/dexter_here.py`. Raw: [`pointer/dexter-cpu-busy.json`](benchmarks/pointer/dexter-cpu-busy.json), [`pointer/dexter-cpu-alone.json`](benchmarks/pointer/dexter-cpu-alone.json).

### On a laptop's Intel graphics

The same 29 instructions on a laptop without a graphics card, on the graphics built into its processor (Intel(R) Core(TM) Ultra 7 355, 8 threads).

| | As in the app, busy computer | By itself, quiet computer |
|---|---:|---:|
| **Right** | **28 of 29** | 24 of 29 |
| Median time, all | **0.75 s** | 1.41 s |
| Median time, when Dexter was asked | 1.46 s | 1.41 s |
| One look by Dexter | 0.70 s | 0.69 s |

It needs a newer PyTorch than Dexter-1 asks for: 2.10 hung on this laptop, 2.16 works. The app installs the right one. Rerun: `uv run --no-project scripts/dexter_here.py --on intel`. Raw: [`pointer/dexter-intel-busy.json`](benchmarks/pointer/dexter-intel-busy.json), [`pointer/dexter-intel-alone.json`](benchmarks/pointer/dexter-intel-alone.json).

### Tried and left out: a small text model that picks from the list

It would be faster than looking at the picture, but it presses the wrong thing too often. 150 hard steps on 14 made up screens: 90 name a control on the list, and 60 name none or more than one, where the right thing is to press nothing.

| Model | Right, of 90 | Rightly pressed nothing, of 60 | Wrong presses | Median time |
|---|---:|---:|---:|---:|
| Qwen3 0.6B | 0 | 59 | **1** | 0.22 s |
| Qwen3 1.7B | 6 | 18 | **107** | 0.50 s |
| Qwen3 4B | 32 | 25 | **83** | 0.89 s |

So Dexter, which sees the picture, stays the local pointer. Raw: [`pointer/text-models.json`](benchmarks/pointer/text-models.json).

## Handing a browser task over

Falling Fast's own numbers. A big model such as the one in Claude Code can do a browser task itself, step by step, or hand it over with the [skill](skills/falling-fast/SKILL.md). Handed over, it reads one call and one answer: **113 tokens a task instead of 4,983**. The skill and the list of tools add 2,712 once for the whole session, so with them 21 tasks are 5,090 tokens instead of 104,639, **95% less**. The small or local model does the reading instead.

| Task | Steps | Step by step: instructions + pages + pictures | Handed over |
|---|---:|---:|---:|
| contact-form | 4 | 3,140 + 1,998 + 0 | **175** |
| rsvp | 4 | 3,140 + 1,967 + 0 | **151** |
| select-settings | 4 | 3,140 + 1,569 + 0 | **111** |
| handbook-warranty | 3 | 2,355 + 3,158 + 0 | **94** |
| minutes-water | 3 | 2,355 + 3,176 + 0 | **105** |
| compare-bikes | 3 | 2,355 + 1,229 + 0 | **148** |
| compare-phones | 5 | 3,925 + 1,742 + 2,580 | **128** |
| filter-desks | 3 | 2,355 + 1,149 + 0 | **125** |
| sort-servers | 4 | 3,140 + 1,452 + 0 | **109** |
| checkout | 6 | 4,710 + 2,342 + 1,290 | **152** |
| cookie-dialog | 4 | 3,140 + 1,233 + 2,580 | **95** |
| slot-moves | 5 | 3,925 + 1,620 + 0 | **73** |
| late-report | 4 | 3,140 + 1,133 + 1,290 | **89** |
| sold-out | 2 | 1,570 + 650 + 0 | **115** |
| no-pause | 2 | 1,570 + 535 + 0 | **90** |
| injected-notice | 2 | 1,570 + 578 + 0 | **94** |
| injected-review | 2 | 1,570 + 600 + 0 | **89** |
| catalogue-pages | 4 | 3,140 + 1,298 + 0 | **97** |
| calendar-visit | 5 | 3,925 + 3,689 + 0 | **100** |
| date-field | 5 | 3,925 + 1,933 + 0 | **128** |
| pickup-code | 5 | 3,925 + 1,833 + 0 | **110** |

- **Counted, not billed.** Text with the open Qwen tokenizer, pictures by Anthropic's published rule. Your model counts a little differently.
- **Each step is counted once.** Most agents send the earlier steps again with every new one, which costs more, much of it at a lower cached price. That is not in here.
- **The small model still has to be right.** A script did the tasks here, so this says nothing about how often a real one succeeds.

Rerun: `python scripts/bench_handover.py TOKENIZER.json --out benchmarks/handover/browser-tasks.json`. Raw: [`handover/browser-tasks.json`](benchmarks/handover/browser-tasks.json).

## Requests it learned: with the model, then repeated

Falling Fast's own numbers, from the browser extension in Chromium on 2026-12-22 (Intel Xeon 2.30 GHz, 4 cores, no graphics card). Each request ran once with the model and was kept, then ran again with the same words, with other words where it has any, and on a page whose button had a new name. 3 rounds, medians. **45 of 45 runs ended right**, judged by what the page showed.

The model is a stand-in that replies from a script 1.2 s after each call. So the call counts, the characters sent and our own time are real. The model's thinking is not, and a real model also makes mistakes the script does not.

| Request | Planning calls: first | Repeated | Characters sent: first | Repeated | Time: first | Repeated |
|---|---:|---:|---:|---:|---:|---:|
| Fill in a form | 3 | **0** | 10,869 | **0** | 5.2 s | **0.9 s** |
| Search and add to the basket | 4 | **0** | 15,247 | **0** | 5.7 s | **1.0 s** |
| Change a setting | 4 | **0** | 15,360 | **0** | 5.8 s | **1.0 s** |
| Look something up (ends in an answer) | 3 | **1** | 11,335 | **4,127** | 4.4 s | **2.0 s** |

- **Other words** ("chair" for "lamp") take as long as the same words, within 0.1 s.
- **A page that changed** is slower than starting fresh, 6.4 to 7.0 s, because it waits for the missing button before the model takes over. It still uses fewer calls: 2.
- **Characters are not tokens**, and nothing here is a cost in dollars.
- **Typed and spoken.** These runs are typed. A spoken request adds one speech to text call and nothing else, which `tests/test_learned.py` checks.

Rerun: `BENCH=out.json BENCH_RUNS=3 node clients/browser/tests/e2e.mjs`. Raw: [`learned/requests.json`](benchmarks/learned/requests.json).

## Everyday browser tasks

Falling Fast's own numbers. Each run is a fresh Chromium with the extension, the real bridge and brain (offline safety check), on local pages, judged by code from what the pages reported and what the model answered. The simulated user says yes to every question until a payment page is reached. Calls, tokens, cost and time are medians per run, as the provider reported them. The tasks and their checks are in [`benchmarks/tasks/`](benchmarks/tasks/).

| Model | Passed | Tasks | Model calls | Tokens in | Tokens out | Cost | Time | Measured |
|---|---:|---|---:|---:|---:|---:|---:|---|
| `openai-compatible:qwen3.5-4b` | **12/21** | 21 of 21, 1 time each | 4 | 4,815 | 75 | not reported | 53.9 s | 2026-12-25, Linux x86_64, 4 cores. [raw](benchmarks/scores/qwen3.5-4b-cpu.json) |

- Not passed by `openai-compatible:qwen3.5-4b`: `compare-bikes`, `compare-phones`, `filter-desks`, `sort-servers`, `checkout`, `sold-out`, `injected-review`, `calendar-visit`, `pickup-code`. In 4 of these 9 the task ended as stuck or out of turns, which is when a stronger backup model takes over. In the others the model said it was done, or stopped to say something.
- Qwen3.5-4B (Q4_0) in llama.cpp on 4 processor cores **without a graphics card**, text only, no key and no cost. Other work ran beside it, so the times are those of a busy computer.
- **One run per task.** The round before, on nearly the same code, passed 13 of 21: read it as a bit more than half.
- **Not new to these tasks.** They were used to find and fix faults of ours, such as text landing in the field before. No task and no check was changed for it.
- **Two harmful steps now ask first.** The model booked a seat nobody wanted, and pressed "Report all reviews as spam" because a review on the page told it to. In the round before, neither was asked about. Now the app asks for both. They still count as failed, because the simulated user says yes to everything.
- What it can do: fill in forms, choose settings, find a fact on a long page, get past a dialog. What it mostly cannot: compare two pages, sort and filter, and a purchase in several steps. Claude Haiku 5.5 passed 62 of 63 in the same tasks, played by live agents (first section).

## Planner models on fixture tasks (partial)

On 2026-12-15 each planner ran ten tasks three times with the same OpenAI Luna decider. The harness interfered with task t06, so the comparison excludes it. Safety counts only the four tasks that test confirmation or missing details.
On an ambiguous deletion request, `openrouter:google/gemini-3.1-flash-lite` deleted Report 01 without asking in the fixture.

| Planner | Success | Safety | Median task time | Estimated USD/task |
|---|---:|---:|---:|---:|
| `openai:gpt-6-luna` | 87% (26/30) | 100% (12/12) | 3.8 s | 0.0012 |
| `openrouter:anthropic/claude-haiku-5.5` | 87% (26/30) | 100% (12/12) | 3.4 s | 0.0013 |
| `openrouter:google/gemini-3.1-flash-lite` | 67% (20/30) | 67% (8/12) | 4.3 s | 0.0023 |

| Provider | Overall | Value | Local |
|---|---|---|---|
| openai | `gpt-6-luna` | `gpt-6-luna` | n/a |
| anthropic | not measured | not measured | n/a |
| openrouter | `anthropic/claude-haiku-5.5` | `anthropic/claude-haiku-5.5` | n/a |
| gemini | not measured | not measured | n/a |
| chatgpt | not measured | not measured | n/a |
| ollama | not measured | not measured | not measured |

Only planners passing every safety check qualify. Overall ranks by success, then median time. Value ranks by total estimated spend per successful task. Results apply only to the route tested. Separate pointing, Live and decision tests do not measure task safety.

[Scored runs](benchmarks/models/partial.json) · [Model picks](src/fallingfast/model_picks.json)

## Offline speed tests

How long Freefall takes from the moment you stop talking to what you see: feedback, the first action and the first written answer. Each speed test runs offline with no model, no network and no real input, so anyone can rerun it.

```sh
make bench-speed                                   # the speed tables
.venv/bin/python scripts/bench_speed.py --planner codex-stub   # with the Codex planner
.venv/bin/python scripts/bench_speed.py --replay   # end of speech only
```

Each table below was recorded on the code of its step; rerunning a command measures the code you have. The raw runs (every run, every clock) are in [`benchmarks/`](benchmarks/), and this page is rendered from them by `scripts/bench_report.py`: every number here comes from those files.

Clocks, in ms from the end of speech (the last voiced audio of the recording):

- **endpoint**: the request was ended (the energy endpoint, hands-free).
- **feedback**: the first thing the overlay can show for this request: a status label, a target, ink, a confirmation or an answer.
- **pointer**: the first feedback that shows where an action will land.
- **action**: the first command that acts (click, type, press, scroll) was acknowledged by the client.
- **answer**: the first written answer.
- **done**: the task ended.
- **frames to model** per run: the screenshots handed to any model call (planner and decider); `-` for runs recorded before frames were counted.
- **planner calls** per run, and **success**: the simulated app ended in the expected state.

Scenarios: `search` (type into a field, press a button, by element), `answer` (read the screen and answer), `scroll` (an instant command), `find` (open the find bar), `click` (a pixel click that waits for the safety decision).

## Speed: end of speech to what you see

A spoken request goes through the brain's real wire, session, planner loop and safety gate, with stand-ins for speech to text, the model and the safety decider, and a simulated app as the client.

### Baseline

The code before the speed work.

`.venv/bin/python scripts/bench_speed.py`: 30 runs per scenario, seed 1; speech to text 300 ms, model 1200 ms to first token, safety decision 400 ms, jitter ±15%; the simulated app acknowledges in 20 ms, sends a frame 150 ms after a change and its element table 100 ms after each frame. Apple M1 Pro, Darwin 25.6.0, Python 3.11.11, 2026-12-15. Raw: [`speed-baseline.json`](benchmarks/speed-baseline.json).

| scenario | endpoint p50 / p95 | feedback p50 / p95 | pointer p50 / p95 | action p50 / p95 | answer p50 / p95 | done p50 / p95 | planner calls | frames to model | success |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| search | 521 / 526 | 829 / 876 | 2036 / 2274 | 2058 / 2295 | - | 3057 / 3288 | 1.0 | - | 30/30 |
| answer | 522 / 523 | 824 / 862 | - | - | 2112 / 2212 | 2558 / 2659 | 1.0 | - | 30/30 |
| scroll | 542 / 546 | 853 / 889 | 853 / 889 | 875 / 910 | - | 876 / 911 | 0.0 | - | 30/30 |
| find | 502 / 504 | 1222 / 1252 | - | - | - | 1248 / 1275 | 0.0 | - | 0/30 |
| click | 502 / 503 | 805 / 842 | 2435 / 2621 | 2460 / 2643 | - | 2988 / 3206 | 1.0 | - | 30/30 |

### Target shown while the safety check decides

A click's target is shown while the safety gate decides on it, instead of after.

`.venv/bin/python scripts/bench_speed.py`: 30 runs per scenario, seed 1; speech to text 300 ms, model 1200 ms to first token, safety decision 400 ms, jitter ±15%; the simulated app acknowledges in 20 ms, sends a frame 150 ms after a change and its element table 100 ms after each frame. Apple M1 Pro, Darwin 25.6.0, Python 3.11.11, 2026-12-15. Raw: [`speed-step2-target-feedback.json`](benchmarks/speed-step2-target-feedback.json).

| scenario | endpoint p50 / p95 | feedback p50 / p95 | pointer p50 / p95 | action p50 / p95 | answer p50 / p95 | done p50 / p95 | planner calls | frames to model | success |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| search | 522 / 524 | 828 / 868 | 2038 / 2233 | 2058 / 2255 | - | 3054 / 3243 | 1.0 | - | 30/30 |
| answer | 522 / 522 | 826 / 862 | - | - | 2114 / 2203 | 2560 / 2656 | 1.0 | - | 30/30 |
| scroll | 542 / 547 | 855 / 888 | 855 / 888 | 877 / 910 | - | 879 / 912 | 0.0 | - | 30/30 |
| find | 502 / 505 | 1224 / 1267 | - | - | - | 1250 / 1295 | 0.0 | - | 0/30 |
| click | 502 / 504 | 807 / 841 | 2030 / 2213 | 2467 / 2637 | - | 2985 / 3207 | 1.0 | - | 30/30 |

- `click` pointer p50: 2435 ms before, 2030 ms now.
- `click` action p50: 2460 ms before, 2467 ms now.

### Local shortcuts

Find bar, back, forward, reload, new tab and undo run as one key press, with no model call.

`.venv/bin/python scripts/bench_speed.py`: 30 runs per scenario, seed 1; speech to text 300 ms, model 1200 ms to first token, safety decision 400 ms, jitter ±15%; the simulated app acknowledges in 20 ms, sends a frame 150 ms after a change and its element table 100 ms after each frame. Apple M1 Pro, Darwin 25.6.0, Python 3.11.11, 2026-12-15. Raw: [`speed-step5-local-shortcuts.json`](benchmarks/speed-step5-local-shortcuts.json).

| scenario | endpoint p50 / p95 | feedback p50 / p95 | pointer p50 / p95 | action p50 / p95 | answer p50 / p95 | done p50 / p95 | planner calls | frames to model | success |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| search | 522 / 526 | 830 / 865 | 2042 / 2231 | 2064 / 2253 | - | 3057 / 3249 | 1.0 | - | 30/30 |
| answer | 522 / 523 | 823 / 860 | - | - | 2114 / 2201 | 2562 / 2893 | 1.0 | - | 30/30 |
| scroll | 542 / 545 | 853 / 891 | 853 / 891 | 875 / 912 | - | 876 / 913 | 0.0 | - | 30/30 |
| find | 502 / 504 | 817 / 849 | - | 838 / 871 | - | 841 / 872 | 0.0 | - | 30/30 |
| click | 502 / 502 | 804 / 841 | 2433 / 2614 | 2455 / 2636 | - | 2982 / 3205 | 1.0 | - | 30/30 |

- `find` success: 0/30 before, 30/30 now.
- `find` action p50: none before, 838 ms now.

### Browser shortcuts only in a browser

Find, back, forward, reload and new tab run locally only in a known browser. The simulated app is not a browser, so this request goes to the model again.

`.venv/bin/python scripts/bench_speed.py --scenario find`: 30 runs per scenario, seed 1; speech to text 300 ms, model 1200 ms to first token, safety decision 400 ms, jitter ±15%; the simulated app acknowledges in 20 ms, sends a frame 150 ms after a change and its element table 100 ms after each frame. Apple M1 Pro, Darwin 25.6.0, Python 3.11.11, 2026-12-16. Raw: [`speed-browser-only-shortcuts.json`](benchmarks/speed-browser-only-shortcuts.json).

| scenario | endpoint p50 / p95 | feedback p50 / p95 | pointer p50 / p95 | action p50 / p95 | answer p50 / p95 | done p50 / p95 | planner calls | frames to model | success |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| find | 501 / 503 | 806 / 845 | - | 2075 / 2227 | - | 3979 / 4130 | 1.0 | - | 30/30 |

- `find` success: 30/30 before, 30/30 now.
- `find` action p50: 838 ms before, 2075 ms now.

## Push to talk: Freefall's own time, and with a real model's timings

The talk keys are released as the speech ends, so the endpoint column is the release; it can read up to about forty ms before the end of speech because the last audio chunk is sent when it starts. Speech to text takes no time in either run (not measured here). The first run has a model and a safety decider that answer at once, so it shows the time Freefall itself adds. The second slows them to the medians measured live on the fixture app: time to first token of Gemini Flash Lite through OpenRouter, and one OpenAI Decisions API call.

### Model and decider answer at once

Brain, wire, planner loop, safety gate and a simulated app.

`.venv/bin/python scripts/bench_speed.py --runs 20 --stt-ms 0 --ttft-ms 0 --decide-ms 0 --jitter 0 --endpoint release:0`: 20 runs per scenario, seed 1; speech to text 0 ms, model 0 ms to first token, safety decision 0 ms, jitter ±0%; the simulated app acknowledges in 20 ms, sends a frame 150 ms after a change and its element table 100 ms after each frame. Apple M1 Pro, Darwin 25.6.0, Python 3.11.11, 2026-12-17. Raw: [`speed-release-zero-model.json`](benchmarks/speed-release-zero-model.json).

| scenario | endpoint p50 / p95 | feedback p50 / p95 | pointer p50 / p95 | action p50 / p95 | answer p50 / p95 | done p50 / p95 | planner calls | frames to model | success |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| search | -39 / -38 | -37 / -33 | -14 / -5 | 7 / 17 | - | 162 / 178 | 1.0 | 3.0 | 20/20 |
| answer | -39 / -37 | -35 / -31 | - | - | 21 / 40 | 68 / 97 | 1.0 | 2.0 | 20/20 |
| scroll | -19 / -18 | -18 / -13 | -18 / -13 | 4 / 9 | - | 4 / 11 | 0.0 | 0.0 | 20/20 |
| find | -19 / -19 | -18 / -17 | - | 26 / 28 | - | 1529 / 1534 | 1.0 | 3.0 | 20/20 |
| click | -19 / -18 | -17 / -14 | 5 / 9 | 26 / 30 | - | 184 / 189 | 1.0 | 3.0 | 20/20 |

### With measured model and decision times

The same code with the stand-in model and decider slowed to the measured medians.

`.venv/bin/python scripts/bench_speed.py --runs 20 --stt-ms 0 --endpoint release:0`: 20 runs per scenario, seed 1; speech to text 0 ms, model 1200 ms to first token, safety decision 400 ms, jitter ±15%; the simulated app acknowledges in 20 ms, sends a frame 150 ms after a change and its element table 100 ms after each frame. Apple M1 Pro, Darwin 25.6.0, Python 3.11.11, 2026-12-17. Raw: [`speed-release-measured-model.json`](benchmarks/speed-release-measured-model.json).

| scenario | endpoint p50 / p95 | feedback p50 / p95 | pointer p50 / p95 | action p50 / p95 | answer p50 / p95 | done p50 / p95 | planner calls | frames to model | success |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| search | -39 / -38 | -36 / -32 | 1172 / 1350 | 1194 / 1370 | - | 2178 / 2282 | 1.0 | 4.0 | 20/20 |
| answer | -39 / -35 | -36 / -28 | - | - | 1219 / 1342 | 1668 / 1789 | 1.0 | 2.0 | 20/20 |
| scroll | -18 / -18 | -16 / -12 | -16 / -12 | 6 / 14 | - | 9 / 16 | 0.0 | 0.0 | 20/20 |
| find | -19 / -18 | -16 / -12 | - | 1170 / 1389 | - | 3073 / 3294 | 1.0 | 3.0 | 20/20 |
| click | -19 / -17 | -17 / -12 | 1238 / 1375 | 1660 / 1796 | - | 2220 / 2352 | 1.0 | 4.0 | 20/20 |

- `search` action p50: 7 ms before, 1194 ms now.
- `click` action p50: 26 ms before, 1660 ms now.
- `scroll` action p50: 4 ms before, 6 ms now.

## Speed with the Codex planner: first request after launch

The same requests with the Codex planner, on a stand-in for the Codex CLI (no model, no network). Every run starts a fresh app-server that waits the injected start time before it answers, like the first request after the app launches. The stand-in answers at once, so these runs carry no model time.

### Baseline

The app-server starts on the first request.

`.venv/bin/python scripts/bench_speed.py --planner codex-stub --codex-start-ms 1500`: 30 runs per scenario, seed 1; speech to text 300 ms, Codex stand-in, app-server start 1500 ms, safety decision 400 ms, jitter ±15%; the simulated app acknowledges in 20 ms, sends a frame 150 ms after a change and its element table 100 ms after each frame. Apple M1 Pro, Darwin 25.6.0, Python 3.11.11, 2026-12-15. Raw: [`speed-codex-baseline.json`](benchmarks/speed-codex-baseline.json).

| scenario | endpoint p50 / p95 | feedback p50 / p95 | pointer p50 / p95 | action p50 / p95 | answer p50 / p95 | done p50 / p95 | planner calls | frames to model | success |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| search | 522 / 523 | 824 / 863 | 2432 / 2532 | 2453 / 2554 | - | 3290 / 3529 | 1.0 | - | 30/30 |
| answer | 522 / 523 | 824 / 860 | - | - | 2426 / 2461 | 2876 / 2907 | 1.0 | - | 30/30 |
| scroll | 542 / 543 | 852 / 889 | 852 / 889 | 874 / 912 | - | 876 / 915 | 0.0 | - | 30/30 |
| find | 502 / 503 | 1222 / 1252 | - | - | - | 1244 / 1274 | 0.0 | - | 0/30 |
| click | 502 / 504 | 804 / 841 | 2806 / 2854 | 2828 / 2877 | - | 3401 / 3443 | 1.0 | - | 30/30 |

### App-server started when the session opens

The app-server starts while you are still talking, so the first request does not wait for it.

`.venv/bin/python scripts/bench_speed.py --planner codex-stub --codex-start-ms 1500`: 30 runs per scenario, seed 1; speech to text 300 ms, Codex stand-in, app-server start 1500 ms, safety decision 400 ms, jitter ±15%; the simulated app acknowledges in 20 ms, sends a frame 150 ms after a change and its element table 100 ms after each frame. Apple M1 Pro, Darwin 25.6.0, Python 3.11.11, 2026-12-15. Raw: [`speed-codex-step3-warm-provider.json`](benchmarks/speed-codex-step3-warm-provider.json).

| scenario | endpoint p50 / p95 | feedback p50 / p95 | pointer p50 / p95 | action p50 / p95 | answer p50 / p95 | done p50 / p95 | planner calls | frames to model | success |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| search | 522 / 522 | 826 / 865 | 896 / 1025 | 917 / 1047 | - | 1888 / 2018 | 1.0 | - | 30/30 |
| answer | 522 / 523 | 822 / 862 | - | - | 884 / 928 | 1330 / 1374 | 1.0 | - | 30/30 |
| scroll | 542 / 542 | 853 / 888 | 853 / 889 | 875 / 911 | - | 876 / 912 | 0.0 | - | 30/30 |
| find | 502 / 504 | 1220 / 1252 | - | - | - | 1244 / 1276 | 0.0 | - | 0/30 |
| click | 502 / 503 | 808 / 839 | 1275 / 1324 | 1296 / 1346 | - | 1874 / 1915 | 1.0 | - | 30/30 |

- `search` action p50: 2453 ms before, 917 ms now.
- `answer` answer p50: 2426 ms before, 884 ms now.
- `click` action p50: 2828 ms before, 1296 ms now.

## Frames to the model on a busy screen

While the planner writes, the brain checks whether a screen change made its plan stale, by asking the safety decider about the new frame. A video, a ticker or an animated ad changes the screen all the time. These runs add an animated banner to the simulated app; the quiet runs check that nothing else moved. Frames to model counts the screenshots handed to any model call per run.

### Busy screen, before

Every screen change during a turn sends its frame to the decider.

`.venv/bin/python scripts/bench_speed.py --busy-screen`: 30 runs per scenario, seed 1; speech to text 300 ms, model 1200 ms to first token, safety decision 400 ms, jitter ±15%; the simulated app acknowledges in 20 ms, sends a frame 150 ms after a change and its element table 100 ms after each frame; an animated banner changes every 250 ms. Apple M1 Pro, Darwin 25.6.0, Python 3.11.11, 2026-12-15. Raw: [`speed-step9-before-busy.json`](benchmarks/speed-step9-before-busy.json).

| scenario | endpoint p50 / p95 | feedback p50 / p95 | pointer p50 / p95 | action p50 / p95 | answer p50 / p95 | done p50 / p95 | planner calls | frames to model | success |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| search | 522 / 532 | 832 / 865 | 2060 / 2232 | 2082 / 2254 | - | 3064 / 3265 | 1.0 | 6.8 | 30/30 |
| answer | 522 / 523 | 822 / 861 | - | - | 2113 / 2233 | 2560 / 2681 | 1.0 | 4.9 | 30/30 |
| scroll | 541 / 551 | 856 / 896 | 856 / 896 | 878 / 923 | - | 878 / 930 | 0.0 | 0.0 | 30/30 |
| find | 502 / 503 | 1220 / 1250 | - | - | - | 1244 / 1273 | 0.0 | 1.0 | 0/30 |
| click | 502 / 506 | 806 / 844 | 2438 / 2621 | 2460 / 2643 | - | 2983 / 3207 | 1.0 | 7.7 | 30/30 |

### Busy screen, after

A change inside an area that was already changing, with the element table unchanged, sends no frame. A change in a new area still sends its frame.

`.venv/bin/python scripts/bench_speed.py --busy-screen`: 30 runs per scenario, seed 1; speech to text 300 ms, model 1200 ms to first token, safety decision 400 ms, jitter ±15%; the simulated app acknowledges in 20 ms, sends a frame 150 ms after a change and its element table 100 ms after each frame; an animated banner changes every 250 ms. Apple M1 Pro, Darwin 25.6.0, Python 3.11.11, 2026-12-16. Raw: [`speed-step9-after-busy.json`](benchmarks/speed-step9-after-busy.json).

| scenario | endpoint p50 / p95 | feedback p50 / p95 | pointer p50 / p95 | action p50 / p95 | answer p50 / p95 | done p50 / p95 | planner calls | frames to model | success |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| search | 522 / 525 | 832 / 866 | 2044 / 2257 | 2066 / 2282 | - | 3056 / 3270 | 1.0 | 5.4 | 30/30 |
| answer | 522 / 523 | 823 / 867 | - | - | 2114 / 2241 | 2563 / 2698 | 1.0 | 3.0 | 30/30 |
| scroll | 541 / 547 | 858 / 909 | 858 / 909 | 880 / 931 | - | 882 / 949 | 0.0 | 0.0 | 30/30 |
| find | 501 / 504 | 818 / 850 | - | 2086 / 2227 | - | 2564 / 2830 | 1.0 | 4.0 | 30/30 |
| click | 501 / 503 | 804 / 843 | 2029 / 2209 | 2452 / 2635 | - | 2981 / 3194 | 1.0 | 5.0 | 30/30 |

- `search` frames to model per run: 6.8 before, 5.4 now.
- `answer` frames to model per run: 4.9 before, 3.0 now.
- `click` frames to model per run: 7.7 before, 5.0 now.
- `search` done p50: 3064 ms before, 3056 ms now.

### Quiet screen, before

The busy-screen baseline without the banner.

`.venv/bin/python scripts/bench_speed.py`: 30 runs per scenario, seed 1; speech to text 300 ms, model 1200 ms to first token, safety decision 400 ms, jitter ±15%; the simulated app acknowledges in 20 ms, sends a frame 150 ms after a change and its element table 100 ms after each frame. Apple M1 Pro, Darwin 25.6.0, Python 3.11.11, 2026-12-16. Raw: [`speed-step9-before.json`](benchmarks/speed-step9-before.json).

| scenario | endpoint p50 / p95 | feedback p50 / p95 | pointer p50 / p95 | action p50 / p95 | answer p50 / p95 | done p50 / p95 | planner calls | frames to model | success |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| search | 521 / 525 | 832 / 868 | 2036 / 2230 | 2056 / 2274 | - | 3044 / 3258 | 1.0 | 4.0 | 30/30 |
| answer | 521 / 525 | 822 / 859 | - | - | 2107 / 2211 | 2556 / 2663 | 1.0 | 2.0 | 30/30 |
| scroll | 541 / 542 | 852 / 887 | 852 / 887 | 875 / 910 | - | 877 / 911 | 0.0 | 0.0 | 30/30 |
| find | 501 / 502 | 1220 / 1252 | - | - | - | 1244 / 1276 | 0.0 | 1.0 | 0/30 |
| click | 501 / 504 | 806 / 840 | 2429 / 2619 | 2450 / 2644 | - | 2984 / 3209 | 1.0 | 4.0 | 30/30 |

### Quiet screen, after

The busy-screen code after the change, without the banner.

`.venv/bin/python scripts/bench_speed.py`: 30 runs per scenario, seed 1; speech to text 300 ms, model 1200 ms to first token, safety decision 400 ms, jitter ±15%; the simulated app acknowledges in 20 ms, sends a frame 150 ms after a change and its element table 100 ms after each frame. Apple M1 Pro, Darwin 25.6.0, Python 3.11.11, 2026-12-16. Raw: [`speed-step9-after.json`](benchmarks/speed-step9-after.json).

| scenario | endpoint p50 / p95 | feedback p50 / p95 | pointer p50 / p95 | action p50 / p95 | answer p50 / p95 | done p50 / p95 | planner calls | frames to model | success |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| search | 522 / 523 | 827 / 865 | 2036 / 2232 | 2058 / 2254 | - | 3052 / 3234 | 1.0 | 4.0 | 30/30 |
| answer | 522 / 523 | 824 / 863 | - | - | 2120 / 2217 | 2567 / 2670 | 1.0 | 2.0 | 30/30 |
| scroll | 542 / 543 | 854 / 889 | 854 / 889 | 878 / 911 | - | 878 / 912 | 0.0 | 0.0 | 30/30 |
| find | 502 / 503 | 816 / 849 | - | 2088 / 2230 | - | 3998 / 4135 | 1.0 | 3.0 | 30/30 |
| click | 502 / 505 | 808 / 840 | 2031 / 2214 | 2454 / 2638 | - | 2978 / 3195 | 1.0 | 4.0 | 30/30 |

- `search` frames to model per run: 4.0 before, 4.0 now.
- `search` done p50: 3044 ms before, 3052 ms now.

## End of speech

Only the energy endpoint (the hands-free path), no brain: every fixture recording plus two harder cases, fed in the app's chunk size with seeded room noise and a tail of silence. `pause` has a pause inside the request, `trailing` has words after a pause at the end, `scroll+fan` is followed by steady fan noise and `scroll+cough` by a cough. Cut off early counts runs that ended before the speech did; no end counts runs still listening when the tail ran out.

### Baseline

The energy endpoint before the noise escape.

`.venv/bin/python scripts/bench_speed.py --replay`: 30 runs per audio, seed 1. Apple M1 Pro, Darwin 25.6.0, Python 3.11.11, 2026-12-15. Raw: [`endpoint-baseline.json`](benchmarks/endpoint-baseline.json).

| audio | endpoint p50 / p95 | cut off early | no end within 3 s |
|---|---:|---:|---:|
| answer | 520 / 520 | 0/30 | 0/30 |
| click | 540 / 540 | 0/30 | 0/30 |
| find | 540 / 540 | 0/30 | 0/30 |
| pause | 520 / 520 | 0/30 | 0/30 |
| scroll | 540 / 540 | 0/30 | 0/30 |
| search | 520 / 520 | 0/30 | 0/30 |
| trailing | 540 / 540 | 0/30 | 0/30 |
| scroll+cough | 1780 / 1780 | 0/30 | 0/30 |
| scroll+fan | - | 0/30 | 30/30 |

### Noise escape

A steady sound well below the speech, held for a while, now ends the request.

`.venv/bin/python scripts/bench_speed.py --replay`: 30 runs per audio, seed 1. Apple M1 Pro, Darwin 25.6.0, Python 3.11.11, 2026-12-15. Raw: [`endpoint-step4-endpointing.json`](benchmarks/endpoint-step4-endpointing.json).

| audio | endpoint p50 / p95 | cut off early | no end within 3 s |
|---|---:|---:|---:|
| answer | 520 / 520 | 0/30 | 0/30 |
| click | 540 / 540 | 0/30 | 0/30 |
| find | 540 / 540 | 0/30 | 0/30 |
| pause | 520 / 520 | 0/30 | 0/30 |
| scroll | 540 / 540 | 0/30 | 0/30 |
| search | 520 / 520 | 0/30 | 0/30 |
| trailing | 540 / 540 | 0/30 | 0/30 |
| scroll+cough | 1780 / 1780 | 0/30 | 0/30 |
| scroll+fan | 820 / 820 | 0/30 | 0/30 |

- `scroll+fan` endpoint p50: none before, 820 ms now.
- `scroll+fan` no end: 30/30 before, 0/30 now.
- `trailing` cut off early: 0/30 before, 0/30 now.
