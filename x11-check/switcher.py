import json, subprocess, sys, time
from Xlib import X, XK, display, error
from Xlib.ext import xtest
from Xlib.protocol import event

d = display.Display()
d.set_error_handler(lambda *_: None)
root = d.screen().root
atom = d.intern_atom
own = root.create_window(-10, -10, 1, 1, 0, X.CopyFromParent, X.InputOnly, X.CopyFromParent, event_mask=X.PropertyChangeMask, override_redirect=1)
d.sync()


def prop(window, name):
    try:
        found = window.get_full_property(atom(name), X.AnyPropertyType)
        return found.value if found else None
    except error.XError:
        return None


def number(window, name):
    found = prop(window, name)
    return int(found[0]) if found is not None and len(found) else None


def clients(name="_NET_CLIENT_LIST"):
    return [int(one) for one in (prop(root, name) if prop(root, name) is not None else [])]


def named(window):
    raw = prop(window, "_NET_WM_NAME") or prop(window, "WM_NAME") or b""
    kind = prop(window, "WM_CLASS") or b""
    text = lambda one: one.decode("utf-8", "replace") if isinstance(one, bytes) else str(one)
    return text(raw), text(kind).replace("\0", " ").strip()


def top_of(ident, known):
    window = d.create_resource_object("window", ident)
    for _ in range(12):
        if window.id in known:
            return window.id
        try:
            parent = window.query_tree().parent
        except error.XError:
            return None
        if not parent or getattr(parent, "id", 0) == root.id:
            return None
        window = parent
    return None


def focus():
    held = d.get_input_focus().focus
    return held if isinstance(held, int) else held.id


def server_time():
    own.change_property(atom("ARDIA_TEST_CLOCK"), atom("CARDINAL"), 32, [0])
    d.flush()
    for end in [time.monotonic() + 2]:
        while time.monotonic() < end:
            if d.pending_events():
                one = d.next_event()
                if one.type == X.PropertyNotify:
                    return one.time
            time.sleep(0.001)
    return X.CurrentTime


def holder(held, known):
    if held < 2:
        return ["nobody", "PointerRoot"][held]
    if held == root.id:
        return "the root window"
    top = top_of(held, known)
    if top:
        return "in"
    for ident in known:
        window = d.create_resource_object("window", ident)
        try:
            while True:
                window = window.query_tree().parent
                if not window or getattr(window, "id", 0) in (0, root.id):
                    break
                if window.id == held:
                    return f"the window manager's frame of {ident}"
        except error.XError:
            continue
    return "a window outside the list"


def look():
    known = clients()
    rows = []
    for ident in known:
        window = d.create_resource_object("window", ident)
        title, kind = named(window)
        try:
            shape, spot = window.get_geometry(), root.translate_coords(window, 0, 0)
            place = [spot.x, spot.y, shape.width, shape.height]
        except error.XError:
            place = None
        rows.append({"id": ident, "title": title, "class": kind, "place": place})
    held = focus()
    return {"active": number(root, "_NET_ACTIVE_WINDOW"), "holder": holder(held, known), "focus": held, "focusTop": top_of(held, known) if held > 1 else None, "front": next((one for one in reversed(clients("_NET_CLIENT_LIST_STACKING")) if one in known), None), "windows": rows, "supporting": number(root, "_NET_SUPPORTING_WM_CHECK")}


def key(name, press):
    xtest.fake_input(d, X.KeyPress if press else X.KeyRelease, d.keysym_to_keycode(XK.string_to_keysym(name)))


def chord(names):
    for one in names:
        key(one, True)
    d.sync()
    time.sleep(0.05)
    for one in reversed(names):
        key(one, False)
    d.sync()


def press(x, y):
    xtest.fake_input(d, X.MotionNotify, x=x, y=y)
    d.sync()
    time.sleep(0.03)
    xtest.fake_input(d, X.ButtonPress, 1)
    xtest.fake_input(d, X.ButtonRelease, 1)
    d.sync()


def ask(target, stamp):
    window = d.create_resource_object("window", target)
    root.send_event(event.ClientMessage(window=window, client_type=atom("_NET_ACTIVE_WINDOW"), data=(32, [2, stamp, 0, 0, 0])), event_mask=X.SubstructureRedirectMask | X.SubstructureNotifyMask)
    d.sync()


MODES = ["Normal", "Grab", "Ungrab", "WhileGrabbed"]
DETAILS = ["Ancestor", "Virtual", "Inferior", "Nonlinear", "NonlinearVirtual", "Pointer", "PointerRoot", "None"]


def told(kept, since):
    while d.pending_events():
        one = d.next_event()
        if one.type in (X.FocusIn, X.FocusOut):
            kept.append([round((time.monotonic() - since) * 1000), "in" if one.type == X.FocusIn else "out", one.window.id, MODES[one.mode], DETAILS[one.detail]])


def switch(way, target, point):
    known = clients()
    told([], 0)
    events, start = [], time.monotonic()
    tool = None
    if way in ("xdotool", "xdotool after a mouse move"):
        if way != "xdotool":
            xtest.fake_input(d, X.MotionNotify, detail=1, x=1, y=0)
            xtest.fake_input(d, X.MotionNotify, detail=1, x=-1, y=0)
            d.sync()
            time.sleep(0.05)
        tool = subprocess.Popen(["xdotool", "windowactivate", str(target)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    elif way == "wmctrl":
        tool = subprocess.Popen(["wmctrl", "-i", "-a", hex(target)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    elif way == "request without a time":
        ask(target, X.CurrentTime)
    elif way == "request with the current time":
        ask(target, server_time())
    elif way == "Alt+Tab":
        key("Alt_L", True)
        d.sync()
        time.sleep(0.08)
        key("Tab", True)
        key("Tab", False)
        d.sync()
        time.sleep(0.12)
        key("Alt_L", False)
        d.sync()
    else:
        press(*point)
    began, steps, last, clock = time.monotonic(), [], None, time.time() * 1000
    shift = round((began - start) * 1000)
    while time.monotonic() - began < 1.0:
        told(events, began)
        held = focus()
        now = (number(root, "_NET_ACTIVE_WINDOW"), held)
        if now != last:
            steps.append([round((time.monotonic() - began) * 1000), now[0], held, top_of(held, known) if held > 1 else None])
            last = now
        time.sleep(0.008)
    done = look()
    return {"steps": steps, "events": events, "clock": clock, "shift": shift, "active": done["active"], "focus": done["focus"], "focusTop": done["focusTop"], "front": done["front"], "tool": tool.wait() if tool else None}


print(json.dumps({"ready": True}), flush=True)
for line in sys.stdin:
    asked = json.loads(line)
    try:
        what = asked["do"]
        answer = look() if what == "look" else switch(asked["way"], asked["target"], asked.get("point")) if what == "switch" else {}
        if what == "chord":
            chord(asked["keys"])
        if what == "point":
            xtest.fake_input(d, X.MotionNotify, x=asked["x"], y=asked["y"])
            d.sync()
        if what == "watch":
            for ident in asked["windows"]:
                d.create_resource_object("window", ident).change_attributes(event_mask=X.FocusChangeMask)
            d.sync()
        if what == "atom":
            answer = {"atom": atom(asked["name"])}
        if what == "press":
            press(asked["x"], asked["y"])
        if what == "move":
            d.create_resource_object("window", asked["target"]).configure(x=asked["x"], y=asked["y"], width=asked["width"], height=asked["height"])
            d.sync()
    except Exception as problem:
        answer = {"problem": repr(problem)}
    print(json.dumps(answer), flush=True)
