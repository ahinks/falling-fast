"""The desktop app scripts/bench_desktop.py is about (GTK 3, needs PyGObject).

    python3 bench_desktop_app.py SCENE STATE_FILE

A form whose controls have names, beside a picture whose parts have none: they
are drawn, as in a map, a photo editor or a game, so only looking finds them.
Every change goes to STATE_FILE, which is how a task is judged.
"""

import json
import math
import os
import sys

import gi
from gi.repository import GLib

SCENE, STATE = sys.argv[1:3]
GLib.set_prgname(f"bench-{SCENE}")
gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
from gi.repository import Gdk, Gtk  # noqa: E402

DAYS = {str(d): (60 + (d % 7) * 96, 120 + (d // 7) * 84, 80, 68) for d in range(1, 31)}  # 1 is a Monday
# Drawn parts: name -> x, y, width, height.
PARTS = {
    "map": {
        "Harbour": (110, 330, 110, 60),
        "Old Mill": (330, 120, 110, 60),
        "Station": (520, 260, 110, 60),
        "Quarry": (260, 440, 110, 60),
        "Lighthouse": (590, 470, 110, 60),
    },
    "paint": {
        "red": (60, 90, 56, 56),
        "orange": (136, 90, 56, 56),
        "yellow": (212, 90, 56, 56),
        "green": (288, 90, 56, 56),
        "blue": (364, 90, 56, 56),
        "purple": (440, 90, 56, 56),
        "black": (516, 90, 56, 56),
    },
    "calendar": DAYS,
    "switches": {
        "Night mode": (480, 100, 72, 36),
        "Sounds": (480, 180, 72, 36),
        "Automatic backup": (480, 260, 72, 36),
        "Share location": (480, 340, 72, 36),
    },
    "seats": {f"{row}{n}": (70 + n * 76, 110 + i * 86, 56, 56) for i, row in enumerate("ABCDE") for n in range(1, 8)},
}[SCENE]
TAKEN = {"A3", "B4", "B5", "C2", "D6", "E1"}
COLOURS = dict(
    red="#d62828",
    orange="#f3722c",
    yellow="#f9c74f",
    green="#43aa8b",
    blue="#277da1",
    purple="#7b2cbf",
    black="#222222",
)
state = {"picked": [], "name": "", "note": "", "remind": False, "saved": None}


def save():
    with open(STATE + ".tmp", "w") as f:
        json.dump(state, f)
    os.replace(STATE + ".tmp", STATE)


def text(cr, x, y, words, size=18, colour="#222222"):
    Gdk.cairo_set_source_rgba(cr, rgba(colour))
    cr.set_font_size(size)
    cr.move_to(x, y)
    cr.show_text(words)


def rgba(colour):
    c = Gdk.RGBA()
    c.parse(colour)
    return c


def box(cr, x, y, w, h, colour):
    Gdk.cairo_set_source_rgba(cr, rgba(colour))
    cr.rectangle(x, y, w, h)
    cr.fill()


def draw(area, cr):
    box(cr, 0, 0, area.get_allocated_width(), area.get_allocated_height(), "#dfeee6" if SCENE == "map" else "#fafafa")
    title = dict(map="Delivery map", paint="Colours", calendar="June", switches="Options", seats="Pick a seat")[SCENE]
    text(cr, 40, 50, title, 26)
    for name, (x, y, w, h) in PARTS.items():
        on = name in state["picked"]
        if SCENE == "map":
            Gdk.cairo_set_source_rgba(cr, rgba("#7b2cbf" if on else "#d62828"))
            cr.arc(x + w / 2, y + 18, 14, 0, 2 * math.pi)
            cr.fill()
            text(cr, x + 12, y + 54, name)
        elif SCENE == "paint":
            box(cr, x, y, w, h, COLOURS[name])
            if on:
                box(cr, x, y + h + 6, w, 6, "#222222")
        elif SCENE == "switches":
            text(cr, 60, y + 25, name, 20)
            box(cr, x, y, w, h, "#43aa8b" if on else "#bbbbbb")
            box(cr, x + (w - 34 if on else 4), y + 4, 30, h - 8, "#ffffff")
        else:
            box(cr, x, y, w, h, "#7b2cbf" if on else "#999999" if name in TAKEN and SCENE == "seats" else "#d9e6f2")
            text(cr, x + 14, y + 36, name, 20, "#ffffff" if on else "#222222")


def pressed(area, event):
    for name, (x, y, w, h) in PARTS.items():
        if x <= event.x <= x + w and y <= event.y <= y + h and not (SCENE == "seats" and name in TAKEN):
            if SCENE != "switches":
                state["picked"] = [name]
            elif name in state["picked"]:
                state["picked"].remove(name)
            else:
                state["picked"].append(name)
            save()
            area.queue_draw()


win = Gtk.Window(title=f"Planner {SCENE}")
win.set_default_size(1200, 760)
row, form = Gtk.Box(spacing=12), Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10)
form.set_border_width(16)
area = Gtk.DrawingArea()
area.set_size_request(780, 640)
area.add_events(Gdk.EventMask.BUTTON_PRESS_MASK)
area.connect("draw", draw)
area.connect("button-press-event", pressed)
status = Gtk.Label(label="Not saved yet")


def entry(label, key):
    form.pack_start(Gtk.Label(label=label, xalign=0), False, False, 0)
    e = Gtk.Entry()
    e.get_accessible().set_name(label)
    e.connect("changed", lambda w: (state.update({key: w.get_text()}), save()))
    form.pack_start(e, False, False, 0)


def button(label, run):
    b = Gtk.Button(label=label)
    b.connect("clicked", lambda _: (run(), save()))
    form.pack_start(b, False, False, 0)


def keep():
    state["saved"] = {k: v for k, v in state.items() if k != "saved"} | {"picked": sorted(state["picked"])}
    status.set_text("Saved")


entry("Name", "name")
entry("Note", "note")
remind = Gtk.CheckButton(label="Remind me")
remind.connect("toggled", lambda w: (state.update(remind=w.get_active()), save()))
form.pack_start(remind, False, False, 0)
button("Clear choice", lambda: (state["picked"].clear(), area.queue_draw()))
button("Print", lambda: None)
button("Save", keep)
form.pack_start(status, False, False, 0)
row.pack_start(area, True, True, 0)
row.pack_start(form, False, False, 0)
win.add(row)
win.connect("destroy", Gtk.main_quit)
win.show_all()
save()
Gtk.main()
