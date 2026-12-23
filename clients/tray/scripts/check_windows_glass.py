"""Windows: nothing is painted around the glass.

    python check_windows_glass.py fallingfast-tray.exe picture.png

The popover's window is larger than its glass, for the shadow. Whatever
Windows itself paints behind a window (a backdrop, a frame) fills all of it:
a box around the glass. This opens the real popover over a magenta screen and
looks at the screen: magenta at the window's edges, glass in its middle.
Needs pillow. The app runs on core's fake desktop.
"""

import ctypes
import os
import subprocess
import sys
import tempfile
import time
import tkinter
from ctypes import wintypes

from PIL import Image, ImageGrab

MAGENTA = (255, 0, 255)
user32, gdi32 = ctypes.windll.user32, ctypes.windll.gdi32
for f in (user32.GetDC, user32.WindowFromPoint, user32.GetWindowDC):
    f.restype = wintypes.HWND
gdi32.CreateCompatibleDC.restype = gdi32.CreateCompatibleBitmap.restype = wintypes.HANDLE
gdi32.CreateCompatibleDC.argtypes = [wintypes.HANDLE]
gdi32.CreateCompatibleBitmap.argtypes = [wintypes.HANDLE, ctypes.c_int, ctypes.c_int]
gdi32.SelectObject.argtypes = [wintypes.HANDLE, wintypes.HANDLE]
gdi32.GetPixel.argtypes = [wintypes.HANDLE, ctypes.c_int, ctypes.c_int]
user32.PrintWindow.argtypes = [wintypes.HWND, wintypes.HANDLE, wintypes.UINT]
user32.WindowFromPoint.argtypes = [wintypes.POINT]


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


def title(hwnd) -> str:
    text = ctypes.create_unicode_buffer(200)
    user32.GetWindowTextW(hwnd, text, 200)
    return text.value


def printed(hwnd, w: int, h: int) -> list[int]:
    screen = user32.GetDC(None)
    dc = gdi32.CreateCompatibleDC(screen)
    gdi32.SelectObject(dc, gdi32.CreateCompatibleBitmap(screen, w, h))
    ok = user32.PrintWindow(hwnd, dc, 2)
    return [ok, *(hex(gdi32.GetPixel(dc, x, y)) for x, y in ((3, 3), (w // 2, h // 2), (w // 3, h // 3)))]


def look(name: str, rect, picture: str) -> int:
    """How many of nine points are not as they should be."""
    left, top, right, bottom = rect
    image: Image.Image = ImageGrab.grab(all_screens=True, include_layered_windows=True).convert("RGB")
    image.save(picture.replace(".png", f"-{name}.png"))
    bad, seen = 0, []
    for i, x in enumerate((left + 3, (left + right) // 2, right - 4)):
        for j, y in enumerate((top + 3, (top + bottom) // 2, bottom - 4)):
            if not (0 <= x < image.width and 0 <= y < image.height):
                continue
            color, middle = image.getpixel((x, y)), (i, j) == (1, 1)
            bad += near_magenta(color) == middle
            seen.append(color)
    print(name, "bad", bad, seen)
    return bad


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
    results = {}
    for name, env in {
        "default": {},
        "software": {"QT_QUICK_BACKEND": "software"},
        "opengl": {"QSG_RHI_BACKEND": "opengl"},
        "warp": {"QSG_RHI_PREFER_SOFTWARE_RENDERER": "1"},
        "nodcomp": {"QT_D3D_NO_DCOMP": "1", "QT_QPA_DISABLE_REDIRECTION_SURFACE": "0"},
    }.items():
        log = tempfile.TemporaryFile()  # noqa: SIM115
        app = subprocess.Popen(
            [exe, "--fake", "--bench"],
            stdin=subprocess.PIPE,
            stdout=log,
            stderr=log,
            env={**os.environ, "QSG_INFO": "1", **env},
        )
        try:
            wait(6)
            app.stdin.write(b"tap\n")
            app.stdin.flush()
            for _ in range(20):
                wait(0.5)
                if shown := windows_of(app.pid, "Falling Fast"):
                    break
            else:
                print(name, "did not open")
                continue
            wait(2)
            hwnd = shown[0]
            r = wintypes.RECT()
            user32.GetWindowRect(hwnd, ctypes.byref(r))
            rect = (r.left, r.top, r.right, r.bottom)
            middle = wintypes.POINT((r.left + r.right) // 2, (r.top + r.bottom) // 2)
            top = user32.WindowFromPoint(middle)
            style = user32.GetWindowLongW(hwnd, -20) & 0xFFFFFFFF
            print(f"--- {name}", rect, "visible", user32.IsWindowVisible(hwnd), "exstyle", hex(style))
            print("at the middle:", repr(title(top)), "ours" if top == hwnd else "another", "windows", len(shown))
            print("printed:", printed(hwnd, r.right - r.left, r.bottom - r.top))
            results[name] = look(name, rect, picture)
            backdrop, whole = ctypes.c_int(3), (ctypes.c_int * 4)(-1, -1, -1, -1)
            dwm = ctypes.windll.dwmapi
            took = dwm.DwmSetWindowAttribute(hwnd, 38, ctypes.byref(backdrop), 4)
            took |= dwm.DwmExtendFrameIntoClientArea(hwnd, whole)
            wait(1)
            look(name + "-acrylic", rect, picture)
        finally:
            app.kill()
            app.wait()
            log.seek(0)
            print(log.read().decode("utf-8", "replace")[-2500:])
    print(results)
    return 1 if results.get("default", 1) else 0


if __name__ == "__main__":
    sys.exit(main())
