# Falling Fast protocol

`fallingfast-protocol.v1.json` is the client-brain wire contract as JSON Schema
(draft 2020-12). One WebSocket per session at `ws://127.0.0.1:8765/v1/session`.
Each text frame is one JSON envelope `{type, id, session, ts, data}` and
validates against the schema; binary frames carry media with a 13-byte header
(`x-media`).

## What the file holds

- `$defs/Envelope`: the envelope, the list of event types, and which `data`
  schema each type uses. Brain frames always carry `id`, `session` and `ts`.
- One `$defs` entry per payload, with `x-events` (the event names that use it),
  `x-direction` (`client-to-brain` or `brain-to-client`), `x-swift` (the
  Swift type) and `examples`.
- `x-media`, `x-modes` (`dry-run` is the default), `x-capabilities`,
  `x-client-errors` and `x-observed-via`: the enumerations clients share.
- `x-draw`: drawing on screen (shapes, ink, the answer card): the lines, options,
  limits and user controls. The macOS client implements it; Windows and Linux
  are marked TODO there and do not send the `draw` capability yet.

Unknown fields are rejected (`additionalProperties: false`), so a field added
on one side and not here fails the tests.

## Who checks it

| Implementation | Test |
|---|---|
| Python brain | `tests/test_protocol_spec.py`: the events the brain receives and emits match the spec, emitted keyword fields are known, every frame of a fake dry-run session validates, the media header and modes match |
| Swift client | `tests/test_protocol_spec.py` reads `Protocol.swift` (events, fields, JSON types, what may be null); `ProtocolSpecTests.swift` decodes every example into the Swift types |
| Rust clients | `clients/core/tests/spec.rs`: events, media header, modes, client payload keys, brain examples parse |
| Rust brain | `clients/protocol/tests/spec.rs`: every client example decodes for each of its events, every payload accepts all of its schema's properties and rejects unknown ones |

`make test-protocol` runs all four.

## Changing the protocol

1. Edit the schema first, with an example for any new payload.
2. Update the brain, the Swift client and `clients/protocol/src/` (`lib.rs`
   for the clients, `brain.rs` for what the brain receives).
3. `make test-protocol`. A new optional field keeps v1; removing or renaming a
   field, or changing what a field means, needs v2 at a new path.

## Rules every client keeps

- Dry-run is the default mode: plan every event, post nothing.
- Guide mode never acts: the client itself refuses every input-posting line
  (click, press, type, element lines) in a guide session, whatever the brain sends.
- `session.create.platform` (`macos`, `windows`, `linux`; absent: the brain
  assumes its own OS) tells the brain which keyboard to plan for: ctrl
  shortcuts on Windows and Linux, where `cmd` is the Windows or Super key.
- Full-screen capture is the default; Private mode binds to one app instance
  (pid plus start time) and fails closed (no window, no frame; a foreign frame
  or a reused pid stops capture for good).
- Accessibility reads only the bound target. Secure text fields and everything
  under them are never read or listed. Another app's name never goes to the
  brain (`client.state.frontmost_app` is the target's name or null).
- Esc twice stops everything (`computer.input.nack` with scope `escape`). A client
  that draws clears its drawings on one Esc and says so (`draw.event` cleared).
- Drawings never post input and are never drawn over a password field.
- A client without UI denies every `confirm.request`.
- The brain listens on loopback only unless the user opts into a remote brain.

## Saved routines

A client that owns local routines advertises `routines` in `session.create`.
Wait for `session.created.routines == true` before sending `routines.set`.
That message replaces the named plans in this session only. An empty list
clears them. Registration never starts a task or reads another client's files.

In Private mode, the last `task.updated` for a successful, user-started
planner task can include a `routine` candidate. Offer it for review before
saving. A done status alone is insufficient. Each step names a role and
label, or explicitly returns control to the planner. A search step references
a one-based word in the original request. No element numbers, coordinates,
field values or raw typing commands belong in a routine. A single left click
can become a press on the named element under it. For other gestures the
element, when known, is only a hint for the planner.

The user can type or say `run <name>` in the same target app. An explicit Run
button sets `input.text.append.routine_only` to reject a missing routine
instead of treating the stale name as a new request. A unique,
enabled target in the current table goes through normal safety checks,
confirmation and client acknowledgment. An unresolved step passes the
original request and progress to the configured planner. A denial, a stop
or an uncertain acknowledgment ends the run. Guide never acts. Clients
without this capability keep the ordinary task flow.

## Learned requests

A client advertises `learned` in the `capabilities` of `session.create`.
The brain then sets `session.created.learned` to `true`. That happens only
for the user's own app or the browser extension, and never for a local
session. Without it, the brain refuses `learned.set`. The entries live in
`learned.json` in the brain's data folder, readable only by the user.

`learned.set` (client to brain) never starts a task. It has these fields,
and each one is optional:

- `task_id` with `keep`: answers the offer on that task. `keep: true` saves
  the steps. `keep: false` declines for this session, and removes the entry
  if it was already kept without asking. When `task_id` is set, the other
  fields are not used.
- `id` with `on`, `name` or `remove`: changes one entry. `name` is one line
  of at most 80 characters. An empty name shows the request again.
- `on` alone: turns repeating on or off for all entries.
- `auto` alone: turns Keep what works without asking on or off. It is off
  until the user turns it on.
- No fields: only asks for the list.

`learned.list` (brain to client) answers every `learned.set`. It has `on`,
`auto` and `learned`. Each entry in `learned` has `id`, `request`, `name`,
`where` (the app or site), `on`, `ends`, `steps` (sentences for the user),
`uses`, `used` (the last replay, as a Unix time; 0 before the first one) and
`saved_tokens`. `ends` is
`""` when the steps are all of it, `answer` when the model reads the screen
at the end, and `rest` when the model does the rest. `saved_tokens` is the
first run's tokens, less each clean replay's tokens, never below zero per
replay. The list is sorted by the last time each entry was kept or used,
newest first.

`task.updated.learned` appears on a task when it is offered or replayed. Its
`state` is one of:

- `offer`: the task went well and could be repeated. The client asks the
  user, then sends `learned.set` with `task_id` and `keep`. Has `steps`,
  `ends` and `plan` (sentences for the user).
- `kept`: the same as `offer`, but the entry was saved without asking.
- `replayed`: the kept steps ran and the screen was as expected. Has `steps`
  (done) and `of` (in total).
- `took_over`: some kept steps ran, then the model went on. Has `steps` and `of`.

## Scheduled requests and watches

Only for the app that proved the owner token. The grammar lives in the brain:
the app sends requests as before and gets `say`, `error` (code `schedule`) and
a task that ends at once. Two capabilities in `session.create` change what else
it gets.

`schedule`, for a client with a list of rows and notifications:

- `schedule.list` (brain to client): `items`, next first. Each has `id`
  (integer, never reused), `kind` (`remind`, `run`, `watch`), `text` (message,
  request or watched words; empty for a change), `what` (watches only:
  `appear`, `gone`, `change`), `when` (ready for the row, brain's local time),
  `due` (Unix seconds of the next run; for a watch, when it gives up) and
  `repeat` (`""`, `hour`, `day`, `weekdays`, or a lower case day name). Sent on
  connect when there is something, after every change, and in answer to
  `schedule.set` without `run`.
- `schedule.set` (client to brain): `{}` asks for the list, `{"cancel": 2}`
  removes a row (`"all"` removes every row), `{"run": 3}` answers
  `schedule.due`. At most one field.
- `schedule.notice` (brain to client): `id`, `entry` (the row's kind), `state`
  (`due`, `late`, `missed`, `failed`, `seen`, `ended`) and `text`, a full
  sentence to show as a notification. It goes to one session.
- `schedule.due` (brain to client): `id` and `text`. The client treats it as
  the person's request typed now: queue it behind the running one, take input
  for the mode as for any request, keep sending frames while its task runs,
  then send `{"run": id}`. The brain starts the text it kept, with that
  session's mode and switches. No answer within ten minutes of the due time
  reports it as missed. While the brain is busy it asks again.

Without `schedule`, notices arrive as `say`, and the brain starts a due request
by itself in a session that is free: the client sees a `task.updated` it did
not ask for, as for a task from MCP. A client that grants input per request
(the tray) refuses that task's actions, so it must use `schedule`.

`find`, for apps: the client answers `find "words"` as the browser extension
does. It looks through the elements of the app it is bound to, those scrolled
out of sight included and secret fields left out, scrolls the first place that
says the words into view, and reports
`observed.found` (how many places) and `observed.place` (which one is shown).
The same words again go to the next place. `words_not_found`: none says them.
`cannot_scroll_to`: the app does not scroll to an item when asked. It never
presses anything. On the assistant's own desktop, and where it may take the
mouse and keyboard, it may move the focus or turn the wheel to get there.

`screen.look`, for watches: the brain sends `screen.look` (`{}`) about every
15 s while a watch is on, to the session that asked. Capture once and send it
as during a task (the frame, `media.frame.meta`, `ax.elements`). Do not mark
the assistant busy. Without this capability "tell me when" stays an ordinary
request. Words can only be watched in a session with a `target_app` or
`own_desktop` and the `ax.elements` capability.

A watch belongs to its session. It ends with it, and on `computer.input.nack`
with scope `escape`. A client that sends that only while a task runs should
send it, or `{"cancel": id}`, when the person presses Stop on a watch.

## Tasks in the browser from other AIs and from the tray

A session of the browser extension advertises `handover`. When another AI asks
for a browser task over MCP, the brain sends `handover.request` with
`request_id` and `text` (for display). The extension answers with
`handover.reply`:

- Without `reason`, from the session that will do it, after it sent a frame of
  its own tab. The brain then starts the task in that session.
- With `reason`: `off` (the user has not allowed it), `busy` or `failed`.

The brain gives up after 20 s. It refuses `handover.reply` from any session
that is not the browser extension's.

In mode `browser` a request of the user goes the same way. The app then sends
no frame and gets no command: it gets the helper's `say`, labels, errors and
questions, and one `task.updated` of its own with the notes and usage. A user's
`handover.request` has two more fields:

- `sender`: `user`, only for the app that proved the owner token. Any other
  client is treated like another AI.
- `again`: true for the session that did the app's last task, so it can go on
  in the same tabs.

`confirm.request` then reaches both the app and the extension. The first answer
counts, and `confirm.closed` with its `confirm_id` takes the question down in
both. A task ends with the browser session that does it, and the other way
round. MCP cannot act, look or start tasks in a session in mode `browser`.
