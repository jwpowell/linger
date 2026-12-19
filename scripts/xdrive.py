#!/usr/bin/env python3
"""Real X input (XTest) for driving the windowed game on a nested X server, so an agent's keys and
clicks never reach Jeremy's desktop. No system package needed:

  Xwayland :7 -geometry 1600x900 -decorate &                       # a nested X server in a window
  env -u WAYLAND_DISPLAY DISPLAY=:7 linger --size 1600x900 --link 127.0.0.1:0 &
  DISPLAY=:7 scripts/xdrive.py key l                               # then drive it
  DISPLAY=:7 import -window root shot.png                          # what the window shows, text included

Under Xwayland one wheel notch arrives as two.

  xdrive.py key NAME [hold_s]      press and release a keysym (e.g. l, Page_Up, Home, h, Return, 5)
  xdrive.py type TEXT              type characters
  xdrive.py move X Y               pointer to (X, Y) on the root window
  xdrive.py drag X0 Y0 X1 Y1 [steps]
  xdrive.py wheel N [X Y]          N notches (positive zooms in: button 4)
  xdrive.py shift-key NAME [hold_s]  the key with Shift held (e.g. w 30: fly at full speed)
"""
import ctypes, os, sys, time

x11 = ctypes.CDLL("libX11.so.6")
xt = ctypes.CDLL("libXtst.so.6")
x11.XOpenDisplay.restype = ctypes.c_void_p
x11.XOpenDisplay.argtypes = [ctypes.c_char_p]
x11.XStringToKeysym.restype = ctypes.c_ulong
x11.XStringToKeysym.argtypes = [ctypes.c_char_p]
x11.XKeysymToKeycode.restype = ctypes.c_ubyte
x11.XKeysymToKeycode.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
x11.XFlush.argtypes = [ctypes.c_void_p]
xt.XTestFakeKeyEvent.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_int, ctypes.c_ulong]
xt.XTestFakeButtonEvent.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_int, ctypes.c_ulong]
xt.XTestFakeMotionEvent.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_ulong]

disp_name = os.environ.get("DISPLAY", "")
if disp_name in (":0", ""):
    sys.exit("refusing to send input to the main display; set DISPLAY to the nested server")
d = x11.XOpenDisplay(disp_name.encode())
if not d:
    sys.exit(f"cannot open {disp_name}")


def code(name):
    ks = x11.XStringToKeysym(name.encode())
    if not ks:
        sys.exit(f"unknown keysym {name}")
    return x11.XKeysymToKeycode(d, ks)


def key(name, hold=0.05, shift=False):
    sc = code("Shift_L")
    if shift:
        xt.XTestFakeKeyEvent(d, sc, 1, 0)
    c = code(name)
    xt.XTestFakeKeyEvent(d, c, 1, 0)
    x11.XFlush(d)
    time.sleep(hold)
    xt.XTestFakeKeyEvent(d, c, 0, 0)
    if shift:
        xt.XTestFakeKeyEvent(d, sc, 0, 0)
    x11.XFlush(d)
    time.sleep(0.03)


NAMES = {" ": "space", "-": "minus", ".": "period", ",": "comma", "/": "slash", "'": "apostrophe", ":": "colon"}


def move(x, y):
    xt.XTestFakeMotionEvent(d, -1, int(x), int(y), 0)
    x11.XFlush(d)


cmd, a = sys.argv[1], sys.argv[2:]
# No window manager on the nested server: give the keyboard to the window under the pointer.
x11.XSetInputFocus.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.c_ulong]
x11.XDefaultRootWindow.restype = ctypes.c_ulong
x11.XDefaultRootWindow.argtypes = [ctypes.c_void_p]
x11.XQueryTree.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.POINTER(ctypes.c_ulong), ctypes.POINTER(ctypes.c_ulong),
                           ctypes.POINTER(ctypes.POINTER(ctypes.c_ulong)), ctypes.POINTER(ctypes.c_uint)]
root = x11.XDefaultRootWindow(d)
r_, p_, ch, n = ctypes.c_ulong(), ctypes.c_ulong(), ctypes.POINTER(ctypes.c_ulong)(), ctypes.c_uint()
x11.XQueryTree(d, root, ctypes.byref(r_), ctypes.byref(p_), ctypes.byref(ch), ctypes.byref(n))
if n.value:
    x11.XSetInputFocus(d, ch[n.value - 1], 2, 0)  # topmost child, RevertToParent, CurrentTime
x11.XFlush(d)
if cmd == "key":
    key(a[0], float(a[1]) if len(a) > 1 else 0.05)
elif cmd == "shift-key":
    key(a[0], float(a[1]) if len(a) > 1 else 0.05, shift=True)
elif cmd == "type":
    for ch in a[0]:
        key(NAMES.get(ch, ch.lower()), shift=ch.isupper())
elif cmd == "move":
    move(a[0], a[1])
elif cmd == "drag":
    x0, y0, x1, y1 = map(float, a[:4])
    steps = int(a[4]) if len(a) > 4 else 30
    move(x0, y0)
    time.sleep(0.05)
    xt.XTestFakeButtonEvent(d, 1, 1, 0)
    x11.XFlush(d)
    for i in range(1, steps + 1):
        time.sleep(1 / 60)
        move(x0 + (x1 - x0) * i / steps, y0 + (y1 - y0) * i / steps)
    time.sleep(0.05)
    xt.XTestFakeButtonEvent(d, 1, 0, 0)
    x11.XFlush(d)
elif cmd == "wheel":
    n = int(a[0])
    if len(a) >= 3:
        move(a[1], a[2])
        time.sleep(0.05)
    b = 4 if n > 0 else 5
    for _ in range(abs(n)):
        xt.XTestFakeButtonEvent(d, b, 1, 0)
        xt.XTestFakeButtonEvent(d, b, 0, 0)
        x11.XFlush(d)
        time.sleep(1 / 30)
else:
    sys.exit(__doc__)
