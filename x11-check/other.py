import json, gi
gi.require_version("Gtk", "3.0")
from gi.repository import Gtk

window = Gtk.Window(title="Other app")
window.set_default_size(280, 110)
window.move(960, 640)
entry = Gtk.Entry()
entry.connect("changed", lambda one: print(json.dumps({"text": one.get_text()}), flush=True))
window.add(entry)
window.connect("map-event", lambda *_: print(json.dumps({"ready": True}), flush=True))
window.show_all()
Gtk.main()
