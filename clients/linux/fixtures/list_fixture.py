"""GTK 3 list for the Linux end-to-end test: 200 rows, of which a few show."""

import gi
from gi.repository import GLib

GLib.set_prgname("list-fixture")
gi.require_version("Gtk", "3.0")
from gi.repository import Gtk  # noqa: E402

win = Gtk.Window(title="List Fixture")
scroller, rows = Gtk.ScrolledWindow(), Gtk.ListBox()
for i in range(200):
    rows.add(Gtk.Label(label=f"Invoice {i}"))
scroller.add(rows)
win.add(scroller)
win.connect("destroy", Gtk.main_quit)
win.show_all()
Gtk.main()
