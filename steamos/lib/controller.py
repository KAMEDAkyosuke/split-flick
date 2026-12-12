"""Read Valve's new Steam Controller from /dev/hidraw* alongside Steam.

While Steam runs, the kernel's hid-steam driver hides its evdev gamepad, so
the controller is read from hidraw instead (hidraw allows several readers and
nothing is written to the device). The report layout follows SDL's driver
(src/joystick/hidapi/SDL_hidapi_steam_triton.c and steam/controller_structs.h,
TritonMTUNoQuat_t), which was checked against this controller.
"""

import glob
import os
import select
import struct
from dataclasses import dataclass

VALVE = 0x28DE
# Triton (wired / BLE) and its two wireless dongles
TRITON_PRODUCTS = {0x1302, 0x1303, 0x1304, 0x1305}
REPORT_STATE = 0x42

# Bits of the 32-bit "buttons" field (TritonButtons in SDL).
A = 0x00000001
B = 0x00000002
X = 0x00000004
Y = 0x00000008
QAM = 0x00000010
R3 = 0x00000020
VIEW = 0x00000040
R4 = 0x00000080
R5 = 0x00000100
R1 = 0x00000200
DPAD_DOWN = 0x00000400
DPAD_RIGHT = 0x00000800
DPAD_LEFT = 0x00001000
DPAD_UP = 0x00002000
MENU = 0x00004000
L3 = 0x00008000
STEAM = 0x00010000
L4 = 0x00020000
L5 = 0x00040000
L1 = 0x00080000
RIGHT_STICK_TOUCH = 0x00100000
RIGHT_PAD_TOUCH = 0x00200000
RIGHT_PAD_CLICK = 0x00400000
R2_CLICK = 0x00800000
LEFT_STICK_TOUCH = 0x01000000
LEFT_PAD_TOUCH = 0x02000000
LEFT_PAD_CLICK = 0x04000000
L2_CLICK = 0x08000000
RIGHT_GRIP_TOUCH = 0x10000000
LEFT_GRIP_TOUCH = 0x20000000

BUTTON_NAMES = {v: k for k, v in globals().items()
                if k.isupper() and isinstance(v, int) and k not in
                ("VALVE", "REPORT_STATE") and v and not v & (v - 1)}

# report id, seq, buttons, triggers L/R, sticks LX LY RX RY,
# left pad X Y pressure, right pad X Y pressure
_STATE = struct.Struct("<BBIhhhhhhhhHhhH")


@dataclass
class State:
    buttons: int = 0
    lt: int = 0       # triggers, -32768..32767 as sent (SDL rescales)
    rt: int = 0
    lx: int = 0       # sticks, -32768..32767, Y positive = up
    ly: int = 0
    rx: int = 0
    ry: int = 0
    lpad_x: int = 0
    lpad_y: int = 0
    rpad_x: int = 0
    rpad_y: int = 0

    def pressed(self, mask):
        return self.buttons & mask == mask

    def names(self):
        return [n for b, n in sorted(BUTTON_NAMES.items()) if self.buttons & b]


def parse(report):
    """State from a 0x42 report, or None for anything else."""
    if len(report) < _STATE.size or report[0] != REPORT_STATE:
        return None
    (_, _, buttons, lt, rt, lx, ly, rx, ry,
     lpx, lpy, _, rpx, rpy, _) = _STATE.unpack_from(report)
    return State(buttons, lt, rt, lx, ly, rx, ry, lpx, lpy, rpx, rpy)


def find_devices():
    """hidraw nodes that belong to a Triton controller or its dongle."""
    found = []
    for node in sorted(glob.glob("/sys/class/hidraw/hidraw*")):
        try:
            with open(os.path.join(node, "device", "uevent")) as f:
                uevent = dict(line.rstrip("\n").split("=", 1) for line in f if "=" in line)
        except OSError:
            continue
        # HID_ID=0003:000028DE:00001304
        parts = uevent.get("HID_ID", "").split(":")
        if len(parts) != 3:
            continue
        vendor, product = int(parts[1], 16), int(parts[2], 16)
        if vendor == VALVE and product in TRITON_PRODUCTS:
            found.append("/dev/" + os.path.basename(node))
    return found


class Reader:
    """Polls every Triton hidraw node; each dongle exposes one node per slot,
    and only nodes with a connected controller send state reports."""

    def __init__(self, paths=None):
        self.fds = {}
        for p in paths or find_devices():
            try:
                self.fds[os.open(p, os.O_RDONLY | os.O_NONBLOCK)] = p
            except OSError:
                pass
        self.states = {}

    def fileno_list(self):
        return list(self.fds)

    def read(self, timeout=None):
        """Wait up to timeout seconds; returns [(path, State)] that arrived."""
        out = []
        ready, _, _ = select.select(list(self.fds), [], [], timeout)
        for fd in ready:
            while True:
                try:
                    data = os.read(fd, 64)
                except BlockingIOError:
                    break
                except OSError:
                    # controller/dongle went away
                    os.close(fd)
                    self.states.pop(self.fds.pop(fd), None)
                    break
                st = parse(data)
                if st:
                    self.states[self.fds[fd]] = st
                    out.append((self.fds[fd], st))
        return out

    def close(self):
        for fd in self.fds:
            os.close(fd)
        self.fds.clear()


if __name__ == "__main__":
    # python3 controller.py : print button changes and coarse stick moves
    import sys
    import time
    r = Reader()
    print("devices:", ", ".join(r.fds.values()) or "none")
    seconds = float(sys.argv[1]) if len(sys.argv) > 1 else 20
    last = {}
    end = time.time() + seconds
    while time.time() < end:
        for path, st in r.read(0.2):
            ignore = LEFT_GRIP_TOUCH | RIGHT_GRIP_TOUCH
            key = (st.buttons & ~ignore,
                   *(round(v / 16384) for v in (st.lx, st.ly, st.rx, st.ry, st.lt, st.rt)))
            if last.get(path) != key:
                last[path] = key
                print(f"{path}: {' '.join(st.names()) or '-'} "
                      f"L({st.lx},{st.ly}) R({st.rx},{st.ry}) LT {st.lt} RT {st.rt}", flush=True)
    r.close()
