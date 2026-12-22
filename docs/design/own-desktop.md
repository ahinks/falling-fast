# A desktop of its own (Linux)

Background mode works in one app on the person's own desktop. Some apps need a
real pointer or the focus, and then the two get in each other's way. With **Own
desktop** on, the assistant opens apps on an X server nobody sees and uses a
real pointer there.

## Decisions

| Question | Choice | Why |
|---|---|---|
| Which mode | Background, with the capability `own_desktop` | It is not Drive: nothing reaches the person's desktop, so Drive's lock and consent stay as they are |
| How many | One per assistant | No input lease, no waiting, no assistant sees another's windows |
| What runs | Xvfb 1280x800, openbox, a private D-Bus session, a private runtime folder | Apps that ask the session bus for a running copy must not find the person's |
| When | It starts with the first `open`, click or picture | An assistant that never needs it costs nothing |
| When it ends | Switch off, assistant closed, app quit, app killed (`setpriv --pdeathsig`) | No apps left behind that nobody can see |
| Sandbox | No | The point is to work with the person's files and apps. The interface says so |
| Default | Off | It runs apps where the person is not looking, so it is their choice |

## Parts

- `clients/linux/src/desk.rs`: starts and ends the desktop, and gives its
  capture, accessibility and input.
- `clients/linux/src/installed.rs`: finds an app by the name people use, from
  the `.desktop` files, and tells when it cannot run twice.
- `clients/core`: a session with `own_desktop` has no target app. It reads the
  elements of the app in front there, and may focus and click.
- `clients/tray/src/desks.rs`: which assistant has which desktop.
- The brain: the prompt says that the desktop is empty and has no app search,
  and that `open "Name"` starts apps.

## Limits

- **One copy apps.** Browsers, Electron apps, LibreOffice and Thunderbird lock
  their profile. While one runs on the person's desktop, `open` is refused with
  `open_in_use`. Removing the lock could damage the profile.
- **Wayland only apps** cannot run there.
- **Elements** need the accessibility bus. If it does not start, the assistant
  works from pictures.
- **Learning and replay** work here: the first step opens the app again by its name. What was learned here is not used anywhere else.
- **Windows** has no simple equal. A second desktop session is possible but large.

## Tested

`clients/linux/tests/own_desktop_e2e.rs` runs it for real: an app opens (about
0.3 s with its desktop in our test container), is read, clicked and typed into,
passwords stay unread, the pointer and windows of the first desktop do not
change, two desktops do not see each other, and closing leaves no process and
no folder.

Ideas from Hush (MIT) and opendyv (Apache 2.0). No code of theirs is in here.
