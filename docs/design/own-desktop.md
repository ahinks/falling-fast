# A desktop of its own (Linux, Windows)

Background mode works in one app on the person's own desktop. Some apps need a
real pointer or the focus, and then the two get in each other's way. With **Own
desktop** on, the assistant opens apps on an X server nobody sees and uses a
real pointer there. Windows has one too, made differently: see
[Windows](#windows). The tables and parts above that section are the Linux one.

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

## Tested

`clients/linux/tests/own_desktop_e2e.rs` runs it for real: an app opens (about
0.3 s with its desktop in our test container), is read, clicked and typed into,
passwords stay unread, the pointer and windows of the first desktop do not
change, two desktops do not see each other, and closing leaves no process and
no folder.

## Windows

`clients/windows/tests/own_desktop_e2e.rs` shows it on a real Windows (GitHub's
Windows Server machine) in every CI run. Everyday apps on a real Windows 11 are
still to be tried by hand.

A Win32 desktop object (`CreateDesktopExW`) in the user's window station and
session, never switched to. It needs no administrator rights and no Pro
edition, unlike a second session.

| Job | How |
|---|---|
| Start apps | `CreateProcessW` with `STARTUPINFO.lpDesktop`, in a job object that ends everything when Falling Fast closes it or dies |
| Touch windows | One thread per desktop that called `SetThreadDesktop` |
| Picture | `PrintWindow` of each visible top level window, put together at 1280x800 |
| Elements | UI Automation from that thread |
| Raw input | Posted window messages. `SendInput` only reaches the desktop on screen |
| Close | `WM_CLOSE`, one second, then the job ends |

Code: `clients/windows/src/desk.rs` (decisions, tested on any OS) and
`clients/windows/src/win/desk.rs` (Win32 calls). `clients/tray/src/desks.rs`
uses either OS through the same names.

What the documentation says:

- [SetThreadDesktop](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setthreaddesktop)
  fails for a thread that has windows or hooks, so a new thread does it.
- [Window messages](https://learn.microsoft.com/en-us/windows/win32/winstation/desktops)
  go only between processes on the same desktop.
- [UI Automation](https://learn.microsoft.com/en-us/windows/win32/winauto/uiauto-threading)
  wants an MTA thread without windows. It says nothing about other desktops.
- [PrintWindow](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-printwindow)
  has the app draw itself. It says nothing about other desktops, and
  `PW_RENDERFULLCONTENT` is not documented.

### Limits on Windows

- **Store apps** (the new Notepad, Calculator, Paint) start through a broker
  that takes no desktop. They, File Explorer, terminals and programs that ask
  for administrator rights are refused with `open_not_here`.
- **One copy apps.** Browsers, Office, LibreOffice and Electron apps are
  refused with `open_in_use` while they run elsewhere. The list is by name and
  by the files beside the program, so an app it misses can still hand over to
  the copy on the person's desktop and open a window there.
- **No shortcuts** with ctrl, alt, shift or win: posted messages do not change
  the key state. Attaching to the app's input thread and writing its key state
  (`AttachThreadInput`, `SetKeyboardState`) has no documented promise for
  posted messages and could not be tried here, so the refusal stays.
- **No dragging.** Title bars and menu bars do not take posted clicks either;
  menus are used through their elements.
- **Pictures** of apps that draw with the graphics card (Chromium, WPF, games)
  may be black there.
- **A screen smaller than 1280x800** may keep windows from filling the picture.
- **The clipboard is shared** with the person, so Copy in an app there
  replaces theirs.

### What the test showed

The documentation leaves these open. On the CI machine all of them hold:

- UI Automation reads and acts across to that desktop from a thread in a
  process that lives on another, so no helper process is needed.
- `PrintWindow` draws windows that are never on screen.
- Posted clicks press buttons in windows that were never active.
- The window in front and the pointer of the person's desktop do not change.

| Step | Time there |
|---|---:|
| Start the desktop and open the test app | 55 ms |
| Open Notepad by name | 295 ms |
| Read the elements | 46 ms |
| Picture | 120 ms |
| Click | 51 ms |
| Find a row far down a list of 200 | 79 ms |

Ideas from Hush (MIT) and opendyv (Apache 2.0). No code of theirs is in here.
