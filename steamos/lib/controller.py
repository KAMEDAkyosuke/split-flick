"""Read Valve's new Steam Controller or the Steam Deck's controls from
/dev/hidraw* alongside Steam.

While Steam runs, the kernel's hid-steam driver hides its evdev gamepad, so
the controller is read from hidraw instead (hidraw allows several readers and
nothing is written to the device). Both report layouts follow SDL's drivers
(src/joystick/hidapi/SDL_hidapi_steam_triton.c, SDL_hidapi_steamdeck.c and
steam/controller_structs.h: TritonMTUNoQuat_t, SteamDeckStatePacket_t) and
were checked against the devices.

States use the Steam Controller's button bits for both; the Steam Deck's
buttons are mapped to the ones in the same place.

Reader.haptic() makes a trackpad tick or click. On a Steam Deck this is the
ID_TRIGGER_HAPTIC_CMD feature report (MsgTriggerHaptic in SDL), whose left and
right are swapped (as in the kernel's hid-steam for the haptic pulse report);
on a Steam Controller it is the ID_OUT_REPORT_HAPTIC_COMMAND output report
(MsgHapticCommand), sent as SDL defines it but not yet tried on a controller.
"""

import fcntl
import glob
import os
import select
import struct
from dataclasses import dataclass

VALVE = 0x28DE
# Triton (wired / BLE) and its two wireless dongles
TRITON_PRODUCTS = {0x1302, 0x1303, 0x1304, 0x1305}
# The Steam Deck's built-in controls (Jupiter)
DECK_PRODUCTS = {0x1205}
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

# Haptics (SDL: controller_constants.h, controller_structs.h)
ID_TRIGGER_HAPTIC_CMD = 0xEA              # Steam Deck, feature report
ID_OUT_REPORT_HAPTIC_COMMAND = 0x82       # Steam Controller, output report
HAPTIC_TICK, HAPTIC_CLICK = 1, 2          # haptic_type_t
# side for each, by the pad that is felt; checked on a Deck, which swaps them
_DECK_SIDE = {"left": 0x02, "right": 0x01}
_TRITON_SIDE = {"left": 0x01, "right": 0x02}
# MsgTriggerHaptic: side, cmd, ui_intensity, dBgain, freq, dur_ms,
# noise_intensity, lfo_freq, lfo_depth, rand_tone_gain, script_id,
# lss_start_freq, lss_end_freq
_TRIGGER_HAPTIC = struct.Struct("<BBBbHhHHBBBHH")
FEATURE_REPORT_BYTES = 64


def _hidiocsfeature(length):
    return (3 << 30) | (length << 16) | (ord("H") << 8) | 0x06


BUTTON_NAMES = {v: k for k, v in globals().items()
                if k.isupper() and isinstance(v, int) and k not in
                ("VALVE", "REPORT_STATE", "DECK_REPORT_TYPE", "ID_TRIGGER_HAPTIC_CMD",
                 "ID_OUT_REPORT_HAPTIC_COMMAND", "HAPTIC_TICK", "HAPTIC_CLICK",
                 "FEATURE_REPORT_BYTES") and v and not v & (v - 1)}

# report id, seq, buttons, triggers L/R, sticks LX LY RX RY,
# left pad X Y pressure, right pad X Y pressure
_STATE = struct.Struct("<BBIhhhhhhhhHhhH")

# Steam Deck: report version 1, type 9, then SteamDeckStatePacket_t.
DECK_REPORT_TYPE = 0x09
# packet number, buttons low/high, left pad X Y, right pad X Y,
# accel XYZ, gyro XYZ, quaternion WXYZ, triggers L/R (0..32767),
# sticks LX LY RX RY, pad pressure L/R
_DECK_STATE = struct.Struct("<HBBIIIhhhh6h4hHHhhhhHH")

# Steam Deck button bits (low, high 32 bits) -> Steam Controller bit. Only
# buttons checked on a Deck are listed; Y of sticks and pads grows upwards,
# as on the Steam Controller.
_DECK_LOW = {
    0x00000080: A,
    0x00000020: B,
    0x00000040: X,
    0x00000010: Y,
    0x00000008: L1,
    0x00000004: R1,
    0x00000002: L2_CLICK,
    0x00000001: R2_CLICK,
    0x00000100: DPAD_UP,
    0x00000200: DPAD_RIGHT,
    0x00000800: DPAD_DOWN,
    0x00000400: DPAD_LEFT,
    0x00001000: MENU,        # left small button (two squares)
    0x00004000: VIEW,        # right small button (three lines), where VIEW is
    0x00008000: L5,
    0x00010000: R5,
    0x00080000: LEFT_PAD_TOUCH,
    0x00100000: RIGHT_PAD_TOUCH,
}
_DECK_HIGH = {
    0x00000200: L4,
    0x00000400: R4,
    0x00004000: LEFT_STICK_TOUCH,
    0x00008000: RIGHT_STICK_TOUCH,
}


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
    """State from a Steam Controller or Steam Deck state report, or None for
    anything else."""
    if len(report) >= _STATE.size and report[0] == REPORT_STATE:
        (_, _, buttons, lt, rt, lx, ly, rx, ry,
         lpx, lpy, _, rpx, rpy, _) = _STATE.unpack_from(report)
        return State(buttons, lt, rt, lx, ly, rx, ry, lpx, lpy, rpx, rpy)
    if len(report) >= _DECK_STATE.size and report[0] == 1 and report[1] == 0 \
            and report[2] == DECK_REPORT_TYPE:
        f = _DECK_STATE.unpack_from(report)
        low, high = f[4], f[5]
        lpx, lpy, rpx, rpy = f[6:10]
        lt, rt = f[20:22]
        lx, ly, rx, ry = f[22:26]
        buttons = 0
        for table, bits in ((_DECK_LOW, low), (_DECK_HIGH, high)):
            for deck_bit, bit in table.items():
                if bits & deck_bit:
                    buttons |= bit
        return State(buttons, lt, rt, lx, ly, rx, ry, lpx, lpy, rpx, rpy)
    return None


def find_devices():
    """hidraw nodes of a Steam Controller (or its dongle) or a Steam Deck."""
    return list(find_products())


def find_products():
    """{hidraw node: USB product id} of Steam Controllers and Steam Decks."""
    found = {}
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
        if vendor == VALVE and product in TRITON_PRODUCTS | DECK_PRODUCTS:
            found["/dev/" + os.path.basename(node)] = product
    return found


class Reader:
    """Polls every matching hidraw node; a dongle exposes one node per slot
    and a Steam Deck three, and only some of them send state reports."""

    def __init__(self, paths=None):
        self.fds = {}
        self.products = find_products()
        for p in paths or list(self.products):
            # Writing is only needed for haptics; read-only still works.
            for flags in (os.O_RDWR, os.O_RDONLY):
                try:
                    self.fds[os.open(p, flags | os.O_NONBLOCK)] = p
                    break
                except OSError:
                    pass
        self.states = {}

    def haptic(self, path, side, kind, gain_db=-12):
        """Tick or click ("tick" / "click") the "left" or "right" trackpad of
        the device at path. Returns False if it could not be sent."""
        fd = next((f for f, p in self.fds.items() if p == path), None)
        product = self.products.get(path)
        cmd = {"tick": HAPTIC_TICK, "click": HAPTIC_CLICK}[kind]
        try:
            if product in DECK_PRODUCTS:
                payload = _TRIGGER_HAPTIC.pack(_DECK_SIDE[side], cmd, 0, gain_db,
                                               0, 0, 0, 0, 0, 0, 0, 0, 0)
                # report id 0, then the header (type, length) and the message
                msg = bytes([0, ID_TRIGGER_HAPTIC_CMD, len(payload)]) + payload
                buf = msg + bytes(FEATURE_REPORT_BYTES + 1 - len(msg))
                fcntl.ioctl(fd, _hidiocsfeature(len(buf)), buf)
            elif product in TRITON_PRODUCTS:
                os.write(fd, struct.pack("<BBBb", ID_OUT_REPORT_HAPTIC_COMMAND,
                                         _TRITON_SIDE[side], cmd, gain_db))
            else:
                return False
        except (OSError, TypeError):
            return False
        return True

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
