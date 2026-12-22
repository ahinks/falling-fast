# Learn and replay: design

Status: approved on 22 December 2026. Built.

## Goal

When you ask for something it has done before, Falling Fast repeats the steps
that worked, without asking a model. It checks every step, and hands over to the
model the moment the screen is not what it expects.

That should save the most tokens of anything left to build, because a repeated
request costs none at all. How much depends on how often people repeat
themselves, which we have not measured.

Paraglide does this today and gave us the idea.

## What is already there

The brain has the core of it, from the Mac app (`tasks/routines.py`,
`server/routines.py`):

- **Recording.** After a finished task it can turn the steps into a plan of
  roles and names ("press the button Export"), never positions, screen text or
  what the model typed.
- **Replay.** It finds each control again by role and name in the live window. If
  there is not exactly one, it stops there.
- **Handover.** The model gets the request plus what was already done, and goes on.
- Replayed steps pass the same safety gate as any other step.

The tray app and the browser extension do not use it. It runs only when you say
"run" and a name you gave it, and the only typing it knows is a word from your
request in a search field.

## What it feels like

1. You ask: "export the sales report". The model does it, as today.
2. The card says "Next time I can do this without the model", with **Keep** and
   **No**.
3. Next time it runs at once, and the card says "Replayed, no model used".
4. If a button moved to another window or has a new name, the card says "The page
   changed, so the model took over", and the new steps replace the old ones when
   it works.

A list in Settings shows what it has learned. Each entry can be read, renamed,
turned off or deleted, and there is one switch for all of it.

## How it works

    request -> known request? -> no  -> model, record the steps
                              -> yes -> next step -> find the control
                                          ^             | one match -> gate -> act -> check
                                          |             | none, or several -> model takes over
                                          +-------------+

**Recognising a request.** In this order, all on this computer:

1. The same words, ignoring capitals, spaces and a full stop.
2. The same sentence with other words in the places that were typed: "search the
   shop for *lamps*" also answers "search the shop for *chairs*". The place is
   known because the word in the request was the text typed.
3. Nothing else at first. A fuzzy match that does the wrong thing costs more trust
   than it saves tokens. Later, a small local model may propose a match, and then
   it asks.

**Checking a step.** The honest verdicts instant commands already use: happened,
did not happen, cannot tell. "Did not happen" stops the replay. "Cannot tell"
goes on only while the next control is found.

**Never recorded:** anything in a password, card or code field; the whole task when
the request reads like it holds a secret; tasks that failed or were stopped; steps
the gate asked about, unless you keep them, and then it asks again every time.

**Where it is kept:** `~/.fallingfast/learned.json`, readable only by you. Request,
app or site, steps, dates and counts. No pictures and no page text. An entry not
used for 90 days goes, and so does one that failed twice in a row.

**In the browser** the site takes the place of the app, and the address opened is a
step. Only the site and path are kept; anything after a `?` is dropped, because it
can hold private things.

## Approaches considered

| Approach | For | Against |
|---|---|---|
| **Named steps, checked one by one (chosen)** | survives a moved window or new layout; readable; private | needs apps that name their controls |
| Record positions and keys, as a macro tool | works in any app | breaks when anything moves, and clicks the wrong thing |
| Keep the model's old answers and reuse them | simple | the same as positions, and it holds screen content |
| Let a model write a script for each task | flexible | runs generated code, hard to check |

## Your call

| Question | Suggested |
|---|---|
| When may it replay by itself? | After you press **Keep** once. Not silently |
| Does a replay still ask before send, pay and delete? | Yes, every time |
| On when you install? | Offering is on. Nothing is kept until you press Keep |

## Build order

1. Turn the engine on in the browser extension and the tray: Keep, replay, handover,
   the list in Settings. Exact requests only.
2. Typed words as places to fill in, in any ordinary field and not only search.
3. Verdict per step, replacing steps after a handover, expiry.
4. Measure it: the benchmark's tasks run twice, counting tokens and seconds the first
   and second time, voice and text apart, with how often a replay was right.

It is right when a replay uses no model tokens, never acts on a control it did not
match, and takes over cleanly when a page changed. Tests cover each: a renamed
button, two buttons with one name, a dialog in the way, a slow page.

## Where the build differs from this proposal

- The tray app and the browser extension both use it now. The proposal said they did not.
- A replay without a press on Keep happens only when the user turns on **Keep what
  works without asking**. The switch is off until the user turns it on. It was added
  at the user's request.
- "No" is remembered for that session only.
- A request that ends in an answer still uses one model call at the end, to read the
  screen.
- Other words take the places of typed words only when at least 3 words of the request
  stay the same.
- Anything after a `?` in an address is kept only when its values are words from the
  user's request. Otherwise recording stops at that step, and the model does the rest.
- Keys (Return, Tab, Escape, arrows, page keys) are kept only right after a press, focus
  or typing step, or after another key. Scrolls are stored as screenfuls of the page.
- A control with a same-named twin out of view is not repeatable.
- A checkbox, or a button that opens or stays pressed, is pressed again only from the
  state it was in. If the box is already ticked, the model takes over. Where an app does
  not report the state (desktop apps today), recording stops before a checkbox.
- Recording stops at the first step without a named control of its own. The model does
  the rest. At least 2 steps are needed to offer that.
- The card wording is close to the proposal but not the same. The browser says
  "Replayed. No model used." and "The page changed after N of M steps, so the model
  took over."
