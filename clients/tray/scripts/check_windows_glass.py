"""Windows: nothing is painted around the glass.

    python check_windows_glass.py fallingfast-tray.exe picture.png

The popover's window is larger than its glass, for the shadow. Whatever
Windows itself paints behind a window (a backdrop, a frame) fills all of it:
a box around the glass. This opens the real popover over a magenta screen and
looks at the screen: magenta at the window's edges, glass in its middle.
Needs pillow. The app runs on core's fake desktop.
"""

import ctypes
import subprocess
import sys
import time
import tkinter
from ctypes import wintypes

from PIL import ImageGrab

MAGENTA = (255, 0, 255)
user32 = ctypes.windll.user32


def windows_of(pid: int, title: str) -> list[int]:
    found = []

    @ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
    def each(hwnd, _):
        owner, text = wintypes.DWORD(), ctypes.create_unicode_buffer(200)
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
        user32.GetWindowTextW(hwnd, text, 200)
        if owner.value == pid and text.value == title and user32.IsWindowVisible(hwnd):
            found.append(hwnd)
        return True

    user32.EnumWindows(each, 0)
    return found


def near_magenta(color) -> bool:
    return all(abs(a - b) <= 40 for a, b in zip(color[:3], MAGENTA, strict=True))


def main() -> int:
    exe, picture = sys.argv[1:]
    ctypes.windll.shcore.SetProcessDpiAwareness(2)
    screen = tkinter.Tk()
    screen.configure(background="#ff00ff")
    screen.attributes("-fullscreen", True)
    screen.update()

    def wait(seconds: float) -> None:
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            screen.update()
            time.sleep(0.02)

    wait(1)
    app = subprocess.Popen([exe, "--fake", "--bench"], stdin=subprocess.PIPE, stdout=subprocess.DEVNULL)
    try:
        wait(6)
        app.stdin.write(b"tap\n")
        app.stdin.flush()
        for _ in range(40):
            wait(0.5)
            if shown := windows_of(app.pid, "Falling Fast"):
                break
        else:
            print("the popover did not open")
            return 1
        wait(2)
        r = wintypes.RECT()
        user32.GetWindowRect(shown[0], ctypes.byref(r))
        image = ImageGrab.grab(all_screens=True).convert("RGB")
        image.save(picture)
        xs, ys = (r.left + 3, (r.left + r.right) // 2, r.right - 4), (r.top + 3, (r.top + r.bottom) // 2, r.bottom - 4)
        print("window", (r.left, r.top, r.right, r.bottom), "screen", image.size)
        bad = 0
        for i, x in enumerate(xs):
            for j, y in enumerate(ys):
                if not (0 <= x < image.width and 0 <= y < image.height):
                    continue
                color, middle = image.getpixel((x, y)), (i, j) == (1, 1)
                ok = near_magenta(color) != middle
                bad += not ok
                print("ok  " if ok else "BAD ", "glass" if middle else "edge ", (x, y), color)
        return 1 if bad else 0
    finally:
        app.kill()


if __name__ == "__main__":
    sys.exit(main())
