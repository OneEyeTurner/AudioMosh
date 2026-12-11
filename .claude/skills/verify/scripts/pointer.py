#!/usr/bin/env python3
"""pointer.py <x> <y>: puts the display's pointer at <x>,<y> in screen pixels, so the page under it
sees a real hover, and prints where the pointer was as "<x> <y>". The display is $DISPLAY."""
import ctypes
import sys

x11 = ctypes.CDLL("libX11.so.6")
x11.XOpenDisplay.restype = ctypes.c_void_p
x11.XDefaultRootWindow.argtypes = [ctypes.c_void_p]
x11.XDefaultRootWindow.restype = ctypes.c_ulong
display = x11.XOpenDisplay(None)
if not display:
    sys.exit("pointer.py: no display")
root = x11.XDefaultRootWindow(display)
window = ctypes.c_ulong()
x, y, in_x, in_y = ctypes.c_int(), ctypes.c_int(), ctypes.c_int(), ctypes.c_int()
mask = ctypes.c_uint()
x11.XQueryPointer(ctypes.c_void_p(display), ctypes.c_ulong(root), ctypes.byref(window), ctypes.byref(window),
                  ctypes.byref(x), ctypes.byref(y), ctypes.byref(in_x), ctypes.byref(in_y), ctypes.byref(mask))
x11.XWarpPointer(ctypes.c_void_p(display), ctypes.c_ulong(0), ctypes.c_ulong(root), 0, 0, 0, 0,
                 int(float(sys.argv[1])), int(float(sys.argv[2])))
x11.XSync(ctypes.c_void_p(display), 0)
x11.XCloseDisplay(ctypes.c_void_p(display))
print(x.value, y.value)
