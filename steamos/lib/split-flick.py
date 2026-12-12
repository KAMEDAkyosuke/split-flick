#!/usr/bin/env python3
"""Japanese keyboard for Game Mode, typed with a Steam Controller or a Steam
Deck's own controls.

Opened and closed with L4+R4. While open it is drawn over the game as a
gamescope external overlay (like mangoapp), and Steam's virtual gamepads are
grabbed so the game does not see the controller. Text goes straight into the
game through the split-flick engine of the running game (over XIM) as soon
as it is finished; kana being converted stay on the keyboard, together with
Mozc's candidates, until the conversion is committed.

Layout:
  left trackpad   touch (no click) to choose the row, laid out like a phone
                  keypad; the row stays chosen after the thumb lifts:
                      あ か さ
                      た な は
                      ま や ら
                      ゛ わ 、
  right trackpad  flick, as on a phone: tap あ, slide ← い ↑ う → え ↓ お;
                  the character is typed when the thumb lifts
  right stick     or: hexagon, clockwise from up: あ い う え お (upper left
                  is empty); the character is typed when the stick returns
  L1 (hold)       symbols (tap = digit, as on a phone keypad)
  L2 (hold)       alphabet (phone keypad letters, a/A key)
                  A character takes the mode that was held at any point
                  while it was being typed, so letting go of L1/L2 a little
                  before lifting the right thumb is fine.
  X               cycle ゛ ゜ small kana / upper and lower case of the last
                  character (also one already typed into the game)
  B               backspace (in the game when nothing is being converted)
  Y               space
  R2              Enter in the game

Conversion (Mozc, kana mode): kana go into a preedit first.
  Y               convert, then next candidate
  左スティック    ← → move between segments, ↑ ↓ previous / next candidate
  十字キー ← →    make the focused segment one character shorter / longer
  R2              commit the conversion
  B               delete a kana, or cancel the conversion

  right menu btn  commit any conversion and close
  L4+R4           close (a conversion in progress is kept)

Usage: split-flick.py   (run in Game Mode; DISPLAY defaults to :0)
"""

import errno
import fcntl
import glob
import math
import os
import socket
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import controller as sc  # noqa: E402
import mozc_client  # noqa: E402

import gi  # noqa: E402

gi.require_version("Gtk", "3.0")
gi.require_version("GdkX11", "3.0")
from gi.repository import GdkX11, GLib, Gtk  # noqa: E402,F401

NAME = "split-flick"
RUNTIME_DIR = os.path.join(os.environ.get("XDG_RUNTIME_DIR", f"/run/user/{os.getuid()}"), NAME)

DEBUG = bool(os.environ.get("SPLIT_FLICK_DEBUG"))
TOGGLE = sc.L4 | sc.R4
SEND = sc.VIEW          # the right-hand small button (☰ on a Steam Deck)
EVIOCGRAB = 0x40044590

# Left trackpad keypads, one per mode. Each key holds five entries for the
# right-hand input: tap (or up on the hexagon), ← い, ↑ う, → え, ↓ お
# (clockwise on the hexagon); None leaves a slot empty. Entries in ACTIONS
# change the last character instead of being typed.
CASE = "a/A"
ACTIONS = {"゛", "゜", "小", CASE}


def key(entries, label=None):
    entries = list(entries) + [None] * (5 - len(entries))
    return {"chars": entries, "label": label or "".join(e for e in entries[:3] if e)}


KANA = [
    [key("あいうえお", "あ"), key("かきくけこ", "か"), key("さしすせそ", "さ")],
    [key("たちつてと", "た"), key("なにぬねの", "な"), key("はひふへほ", "は")],
    [key("まみむめも", "ま"), key(["や", "「", "ゆ", "」", "よ"], "や"), key("らりるれろ", "ら")],
    [key("゛゜小ー〜", "゛゜"), key("わをんー〜", "わ"), key("、。？！…", "、。")],
]
ALPHA = [
    [key("@#/&1", "@#/"), key("abc2", "abc"), key("def3", "def")],
    [key("ghi4", "ghi"), key("jkl5", "jkl"), key("mno6", "mno")],
    [key("pqrs7", "pqrs"), key("tuv8", "tuv"), key("wxyz9", "wxyz")],
    [key([CASE], "a/A"), key(["'", '"', "(", ")", "0"], "'\"()"), key(".,?!-", ".,?!")],
]
SYMBOL = [
    [key("1!?@#", "1"), key("2$%&*", "2"), key("3+-=/", "3")],
    [key("4()[]", "4"), key("5{}<>", "5"), key("6\\|_^", "6")],
    [key(["7", "'", '"', "`", "~"], "7"), key("8:;,.", "8"), key("9「」『』", "9")],
    [key("・…※○×", "・"), key("0→←↑↓", "0"), key("♪☆♡◎△", "♪")],
]
ENTER = "\n"
BACKSPACE = "\b"       # the engine turns these into key presses
KEYPADS = {"kana": KANA, "alpha": ALPHA, "symbol": SYMBOL}
MODE_NAMES = {"kana": "かな", "alpha": "ABC", "symbol": "記号"}
# L2 is analog: held once pulled past HIGH, released below LOW.
L2_HIGH, L2_LOW = 20000, 8000
PAD_COLS, PAD_ROWS = 3, 4
# Keep the current key until the thumb is this far (fraction of a key) past
# its edge, so a thumb resting on a border does not flicker between keys.
PAD_HYSTERESIS = 0.15
# Right stick: six sectors clockwise from up; sector i types column i of the
# row, and sector 5 (upper left) is left empty.
HEX_SECTORS = 6
EMPTY_SECTOR = 5

# Right trackpad flick: slide direction -> column, a tap is column 0. A slide
# shorter than FLICK_MIN (fraction of the pad width) counts as a tap.
FLICK_COLUMNS = {"w": 1, "n": 2, "e": 3, "s": 4}
FLICK_MIN = 0.12

# X and the ゛゜小 key cycle through these
CYCLES = [
    "かが", "きぎ", "くぐ", "けげ", "こご", "さざ", "しじ", "すず", "せぜ", "そぞ",
    "ただ", "ちぢ", "つっづ", "てで", "とど", "はばぱ", "ひびぴ", "ふぶぷ", "へべぺ",
    "ほぼぽ", "あぁ", "いぃ", "うぅゔ", "えぇ", "おぉ", "やゃ", "ゆゅ", "よょ", "わゎ",
]
NEXT = {}
for c in CYCLES:
    for i, ch in enumerate(c):
        NEXT[ch] = c[(i + 1) % len(c)]

VOICED = {a: b for a, b in (p[:2] for p in CYCLES) if b not in "ぁぃぅぇぉゃゅょゎっ"}
VOICED.update({"う": "ゔ", "つ": "づ"})
SEMI = {p[0]: p[2] for p in CYCLES if len(p) == 3 and p[0] in "はひふへほ"}
SMALL = {p[0]: p[1] for p in CYCLES if p[1] in "ぁぃぅぇぉゃゅょゎっ"}


def modify(ch, how):
    """Apply ゛, ゜ or 小 to ch, toggling it back if already applied."""
    table = {"゛": VOICED, "゜": SEMI, "小": SMALL}[how]
    if ch in table.values():
        return {v: k for k, v in table.items()}[ch]       # already applied: undo
    base = ch
    for t in (VOICED, SEMI, SMALL):
        base = {v: k for k, v in t.items()}.get(base, base)
    return table.get(base, ch)


def shown(entry):
    """How an entry is drawn on the right-hand cross or hexagon."""
    return {None: "", " ": "␣", ENTER: "⏎"}.get(entry, entry)


def pad_position(x, y):
    """Raw trackpad coordinates -> (fx, fy) in 0..1, origin top left.
    Assumes x grows to the right and y grows upwards, like the sticks."""
    fx = (x + 32768) / 65536
    fy = (32767 - y) / 65536
    return min(max(fx, 0.0), 0.999), min(max(fy, 0.0), 0.999)


def flick_direction(start, end):
    """None for a tap, else "w", "n", "e" or "s" (start/end from pad_position)."""
    dx, dy = end[0] - start[0], start[1] - end[1]      # dy positive = up
    if math.hypot(dx, dy) < FLICK_MIN:
        return None
    return direction(dx, dy, dead=0, eight=False)


# Only the middle LEFT_PAD_SPAN of the left trackpad is spread over the keypad
# (the outer edges count as the outermost keys), so small thumb movements
# are enough to move between keys.
LEFT_PAD_SPAN = 0.5


def left_pad_position(x, y):
    """Like pad_position, scaled so the middle LEFT_PAD_SPAN covers 0..1."""
    m = (1 - LEFT_PAD_SPAN) / 2
    return tuple(min(max((v - m) / LEFT_PAD_SPAN, 0.0), 0.999) for v in pad_position(x, y))


def pad_key(fx, fy, current=None):
    """(fx, fy) -> (row, col) on the keypad, with hysteresis around current."""
    if current is not None:
        r, c = current
        m = PAD_HYSTERESIS
        if (c - m) / PAD_COLS <= fx < (c + 1 + m) / PAD_COLS and \
           (r - m) / PAD_ROWS <= fy < (r + 1 + m) / PAD_ROWS:
            return current
    return int(fy * PAD_ROWS), int(fx * PAD_COLS)


def hex_sector(x, y, dead=20000):
    """Stick position -> None (centre) or sector 0..5, clockwise from up."""
    if math.hypot(x, y) < dead:
        return None
    a = math.degrees(math.atan2(y, x))          # 0 = right, 90 = up
    return round((90 - a) / 60) % HEX_SECTORS


def direction(x, y, dead=16000, eight=True):
    """Stick position -> "c" or a compass direction (y positive = up)."""
    if math.hypot(x, y) < dead:
        return "c"
    a = math.degrees(math.atan2(y, x)) % 360   # 0 = right, 90 = up
    if eight:
        names = ["e", "ne", "n", "nw", "w", "sw", "s", "se"]
        return names[int((a + 22.5) // 45) % 8]
    return ["e", "n", "w", "s"][int((a + 45) // 90) % 4]


# ---------------------------------------------------------------- X11 bits

class X11Props:
    """Sets CARDINAL properties on a window through our own Xlib connection
    (the properties are server-side, so any connection will do)."""

    def __init__(self, display_name):
        import ctypes
        self.c = ctypes
        x = ctypes.CDLL("libX11.so.6")
        x.XOpenDisplay.restype = ctypes.c_void_p
        x.XOpenDisplay.argtypes = [ctypes.c_char_p]
        x.XInternAtom.restype = ctypes.c_ulong
        x.XInternAtom.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_int]
        x.XChangeProperty.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_ulong,
                                      ctypes.c_ulong, ctypes.c_int, ctypes.c_int,
                                      ctypes.c_void_p, ctypes.c_int]
        x.XFlush.argtypes = [ctypes.c_void_p]
        self.x = x
        self.dpy = x.XOpenDisplay(display_name.encode())
        if not self.dpy:
            raise RuntimeError(f"cannot open display {display_name}")

    def set_cardinal(self, xid, name, value):
        c = self.c
        atom = self.x.XInternAtom(self.dpy, name.encode(), 0)
        cardinal = self.x.XInternAtom(self.dpy, b"CARDINAL", 0)
        v = c.c_long(value)  # format 32 is passed as long
        self.x.XChangeProperty(self.dpy, xid, atom, cardinal, 32, 0, c.byref(v), 1)
        self.x.XFlush(self.dpy)


# ---------------------------------------------------------- input grabbing

def steam_virtual_pads():
    """evdev nodes of the gamepads Steam Input creates for games."""
    out = []
    for ev in glob.glob("/sys/class/input/event*"):
        try:
            with open(os.path.join(ev, "device", "name")) as f:
                name = f.read().strip()
        except OSError:
            continue
        if "/devices/virtual/" in os.path.realpath(ev) and name.startswith("Microsoft X-Box 360 pad"):
            out.append("/dev/input/" + os.path.basename(ev))
    return out


class Grabber:
    def __init__(self):
        self.fds = []

    def grab(self):
        for path in steam_virtual_pads():
            try:
                fd = os.open(path, os.O_RDONLY | os.O_NONBLOCK)
            except OSError as e:
                print(f"cannot open {path}: {e}", file=sys.stderr)
                continue
            try:
                fcntl.ioctl(fd, EVIOCGRAB, 1)
            except OSError as e:
                print(f"cannot grab {path}: {e}", file=sys.stderr)
                os.close(fd)
                continue
            self.fds.append(fd)
            # Events still arrive here while grabbed; throw them away.
            GLib.io_add_watch(fd, GLib.PRIORITY_DEFAULT, GLib.IO_IN | GLib.IO_HUP | GLib.IO_ERR,
                              self._drain)

    def _drain(self, fd, cond):
        if fd not in self.fds:
            return False
        try:
            while os.read(fd, 4096):
                pass
        except BlockingIOError:
            return True
        except OSError:
            pass
        self.fds.remove(fd)
        os.close(fd)
        return False

    def release(self):
        for fd in self.fds:
            try:
                fcntl.ioctl(fd, EVIOCGRAB, 0)
            except OSError:
                pass
            os.close(fd)
        self.fds = []


# ------------------------------------------------------------- text output

def send_text(text):
    """Hand text to every running split-flick engine; True if one took it."""
    ok = False
    for path in glob.glob(os.path.join(RUNTIME_DIR, "commit-*.sock")):
        s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        s.settimeout(2)
        try:
            s.connect(path)
            s.sendall(text.encode())
            s.shutdown(socket.SHUT_WR)
            reply = s.recv(64).decode(errors="replace").strip()
            print(f"{path}: {reply}", file=sys.stderr)
            ok = ok or reply == "ok"
        except OSError as e:
            if e.errno not in (errno.ECONNREFUSED, errno.ENOENT):
                print(f"{path}: {e}", file=sys.stderr)
        finally:
            s.close()
    return ok


# ---------------------------------------------------------------- keyboard

class Keyboard:
    def __init__(self, display):
        self.last_char = None   # last character typed into the game
        self.message = ""
        self.visible = False
        self.mode = "kana"          # from L1/L2 right now
        self.gesture_mode = "kana"  # what the current right-hand input types
        self.l2_down = False
        self.r2_down = False
        self.key = (0, 0)       # keypad (row, col); starts on あ
        self.touch = None       # (fx, fy) while the left trackpad is touched
        self.flick_start = None  # right trackpad: where the thumb came down
        self.flick_now = None
        self.sector = None
        self.prev_buttons = 0
        self.grabber = Grabber()
        self.props = X11Props(display)

        self.win = Gtk.Window(type=Gtk.WindowType.TOPLEVEL)
        self.win.set_title("split-flick keyboard")
        self.win.set_decorated(False)
        self.win.set_accept_focus(False)
        self.win.set_app_paintable(True)
        screen = self.win.get_screen()
        visual = screen.get_rgba_visual()
        if visual:
            self.win.set_visual(visual)
        root = screen.get_root_window()
        self.width, self.height = root.get_width(), root.get_height()
        self.win.set_default_size(self.width, self.height)
        self.win.move(0, 0)
        self.win.connect("draw", self.draw)
        self.win.realize()
        self.xid = self.win.get_window().get_xid()
        self.set_overlay(False)
        self.props.set_cardinal(self.xid, "GAMESCOPE_NO_FOCUS", 1)

        self.win.show()

        self.conv = None
        self.left_stick = "c"
        self.start_mozc()

        self.reader = sc.Reader()
        if not self.reader.fds:
            raise RuntimeError("no Steam Controller found")
        for fd in self.reader.fds:
            GLib.io_add_watch(fd, GLib.PRIORITY_DEFAULT, GLib.IO_IN, self.on_input)

    # -- input

    def on_input(self, fd, cond):
        for _path, st in self.reader.read(0):
            self.handle(st)
        return fd in self.reader.fds

    def handle(self, st):
        pressed = st.buttons & ~self.prev_buttons
        if DEBUG and st.buttons != self.prev_buttons:
            print("buttons:", " ".join(st.names()) or "-", flush=True)
        self.prev_buttons = st.buttons

        if st.pressed(TOGGLE) and pressed & TOGGLE:
            self.show() if not self.visible else self.hide()
            return
        if not self.visible:
            return

        changed = False
        if st.lt > L2_HIGH:
            self.l2_down = True
        elif st.lt < L2_LOW:
            self.l2_down = False
        mode = "symbol" if st.pressed(sc.L1) else "alpha" if self.l2_down else "kana"
        if mode != self.mode:
            self.mode, changed = mode, True
        # A right-hand gesture in progress keeps the last non-kana mode it saw.
        if self.flick_start is not None or self.sector is not None:
            if mode != "kana":
                self.gesture_mode = mode
        else:
            self.gesture_mode = mode

        if st.pressed(sc.LEFT_PAD_TOUCH):
            touch = left_pad_position(st.lpad_x, st.lpad_y)
            if DEBUG and (self.touch is None or
                          math.dist(touch, self.touch) > 0.05):
                print(f"pad raw ({st.lpad_x}, {st.lpad_y}) -> ({touch[0]:.2f}, {touch[1]:.2f})",
                      flush=True)
            key = pad_key(*touch, self.key)
            if key != self.key or self.touch is None or math.dist(touch, self.touch) > 0.02:
                self.key, self.touch, changed = key, touch, True
        elif self.touch is not None:
            self.touch, changed = None, True

        if st.pressed(sc.RIGHT_PAD_TOUCH):
            pos = pad_position(st.rpad_x, st.rpad_y)
            if self.flick_start is None:
                self.flick_start = pos
                if DEBUG:
                    print(f"rpad down raw ({st.rpad_x}, {st.rpad_y})", flush=True)
            if self.flick_now is None or math.dist(pos, self.flick_now) > 0.02:
                self.flick_now, changed = pos, True
        elif self.flick_start is not None:
            d = flick_direction(self.flick_start, self.flick_now)
            if DEBUG:
                print(f"rpad up {self.flick_start} -> {self.flick_now}: {d}", flush=True)
            self.choose(0 if d is None else FLICK_COLUMNS[d])
            self.flick_start = self.flick_now = None
            changed = True

        # Left stick while there is a preedit: ← → move between segments
        # (or the cursor), ↑ ↓ previous / next candidate.
        stick = direction(st.lx, st.ly, dead=20000, eight=False)
        if stick != self.left_stick:
            self.left_stick = stick
            if stick != "c" and self.composing:
                self.mozc_send({"w": "left", "e": "right", "n": "up", "s": "down"}[stick])

        # D-pad ← → while converting: shrink / grow the focused segment.
        if self.converting:
            if pressed & sc.DPAD_LEFT:
                self.mozc_send("shift", "left")
            if pressed & sc.DPAD_RIGHT:
                self.mozc_send("shift", "right")

        sector = hex_sector(st.rx, st.ry)
        if sector != self.sector:
            if sector is None and self.sector != EMPTY_SECTOR:
                # back to centre: type the character it was pushed to
                self.choose(self.sector)
            self.sector, changed = sector, True

        if pressed & sc.B:
            self.backspace()
        if pressed & sc.X:
            self.modify_last(None)
        if pressed & sc.Y:
            self.space()

        # R2: commit the conversion, or Enter (analog, same thresholds as L2).
        if st.rt > L2_HIGH and not self.r2_down:
            self.r2_down = True
            self.enter()
        elif st.rt < L2_LOW:
            self.r2_down = False

        if pressed & SEND:
            self.commit_conversion()
            self.hide()
        if changed:
            self.win.queue_draw()

    def key_at(self, r, c, mode=None):
        return KEYPADS[mode or self.gesture_mode][r][c]

    def row_chars(self):
        return self.key_at(*self.key)["chars"]

    def choose(self, sector):
        entry = self.row_chars()[sector]
        if entry is None:
            return
        if entry in ACTIONS:
            self.modify_last(entry)
        else:
            self.type(entry)

    # -- text and conversion
    #
    # Finished text goes straight to the game as soon as it is typed; while
    # Mozc has a preedit (self.conv) it is shown only on the keyboard.

    def start_mozc(self):
        try:
            self.mozc = mozc_client.Mozc()
        except Exception as e:  # noqa: BLE001
            print(f"Mozc not available: {e}", file=sys.stderr, flush=True)
            self.mozc = None

    @property
    def composing(self):
        return self.conv is not None

    @property
    def converting(self):
        return self.composing and any(hl for _t, hl in self.conv.segments)

    def commit(self, text):
        """Type text into the game (ENTER / BACKSPACE become key presses)."""
        if not text:
            return
        if send_text(text):
            self.message = ""
            self.last_char = text[-1] if text[-1] not in (ENTER, BACKSPACE) else None
        else:
            self.message = "送信先が見つかりません（split-flick 付きで起動したゲームが必要です）"
        self.win.queue_draw()

    def apply(self, state):
        self.conv = state if state.composing else None
        if state.result:
            self.commit(state.result)
        self.win.queue_draw()

    def mozc_failed(self, e):
        print(f"Mozc failed: {e}", file=sys.stderr, flush=True)
        conv, self.conv = self.conv, None
        if conv:
            self.commit(conv.preedit)
        self.mozc = None
        self.message = "Mozc が使えなくなりました（以降は変換なし）"
        self.win.queue_draw()

    def mozc_send(self, *keys):
        try:
            self.apply(self.mozc.send(*keys))
        except Exception as e:  # noqa: BLE001
            self.mozc_failed(e)

    def commit_conversion(self):
        if self.composing:
            self.mozc_send("enter")

    def type(self, ch):
        if self.mozc and self.gesture_mode == "kana" and mozc_client.romaji(ch):
            try:
                self.apply(self.mozc.type_kana(ch))
            except Exception as e:  # noqa: BLE001
                self.mozc_failed(e)
                self.commit(ch)
            return
        self.commit_conversion()
        self.commit(ch)

    def enter(self):
        """R2: commit the conversion, or press Enter in the game."""
        if self.composing:
            self.mozc_send("enter")
        else:
            self.commit(ENTER)

    def space(self):
        if self.composing:
            self.mozc_send("space")               # convert / next candidate
        else:
            self.type(" ")

    def backspace(self):
        if self.composing:
            self.mozc_send("backspace")           # or cancel the conversion
        else:
            self.commit(BACKSPACE)

    def modify_last(self, how):
        """゛ ゜ 小 / a/A on the last character; how=None cycles (X)."""
        def change(ch):
            if how is None:
                return NEXT.get(ch) or ch.swapcase()
            return ch.swapcase() if how == CASE else modify(ch, how)

        if self.composing:
            pre = self.conv.preedit
            if self.converting or not pre or self.conv.cursor != len(pre):
                return
            new = change(pre[-1])
            if new != pre[-1] and mozc_client.romaji(new):
                try:
                    self.mozc.send("backspace")
                    self.apply(self.mozc.type_kana(new))
                except Exception as e:  # noqa: BLE001
                    self.mozc_failed(e)
        elif self.last_char:
            # Replace the character we last typed into the game.
            new = change(self.last_char)
            if new != self.last_char:
                self.commit(BACKSPACE + new)

    # gamescope keeps showing an external overlay's last frame after it is
    # unmapped. Like mangoapp, the window stays mapped and is shown or hidden
    # by setting GAMESCOPE_EXTERNAL_OVERLAY to 1 or 0, so gamescope does not
    # composite it at all while the keyboard is closed.
    def set_overlay(self, on):
        self.props.set_cardinal(self.xid, "GAMESCOPE_EXTERNAL_OVERLAY", 1 if on else 0)

    def show(self):
        self.visible = True
        self.message = ""
        self.grabber.grab()
        self.win.queue_draw()
        # Let the new frame land first so the previous one does not flash.
        GLib.timeout_add(50, lambda: self.visible and self.set_overlay(True) and False)

    def hide(self):
        self.visible = False
        self.grabber.release()
        self.set_overlay(False)

    # -- drawing

    def draw(self, widget, cr):
        import cairo
        cr.set_operator(cairo.OPERATOR_SOURCE)
        cr.set_source_rgba(0, 0, 0, 0)
        cr.paint()
        cr.set_operator(cairo.OPERATOR_OVER)
        if not self.visible:
            return True

        # Three columns, about a quarter of the screen high: the left-pad
        # keypad, the text with candidates, the right-hand cross.
        u = self.height / 800.0              # layout unit: 1 px on a 1280x800 screen
        pw, ph = 980 * u, 196 * u
        px, py = (self.width - pw) / 2, self.height - ph - 24 * u
        pad = 16 * u
        cell = (ph - 2 * pad) / PAD_ROWS
        self.rect(cr, px, py, pw, ph, 14 * u, (0.08, 0.09, 0.11, 0.88))

        # left: trackpad keypad
        gx, gy = px + pad, py + pad
        current = self.key_at(*self.key)
        for r in range(PAD_ROWS):
            for c in range(PAD_COLS):
                k = self.key_at(r, c)
                x, y = gx + c * cell, gy + r * cell
                self.rect(cr, x + 0.05 * cell, y + 0.05 * cell, 0.9 * cell, 0.9 * cell, 0.13 * cell,
                          (0.35, 0.55, 1, 0.9) if k is current else (1, 1, 1, 0.10))
                lab = k["label"]
                size = 0.44 if len(lab) == 1 else 0.32 if len(lab) <= 3 else 0.26
                self.label(cr, lab, x + cell / 2, y + cell / 2, size * cell, (1, 1, 1, 1))
        if self.touch:
            tx, ty = gx + self.touch[0] * PAD_COLS * cell, gy + self.touch[1] * PAD_ROWS * cell
            cr.arc(tx, ty, 5 * u, 0, 2 * math.pi)
            cr.set_source_rgba(1, 0.85, 0.3, 0.95)
            cr.fill()

        # right: flick cross, or the hexagon while the right stick is used
        reach = 1.62 * cell                  # from the centre to the outer edge
        cx, cy = px + pw - pad - reach, py + ph / 2
        chars = self.row_chars()
        if self.sector is None:
            self.draw_flick(cr, chars, cx, cy, cell, u)
        else:
            self.draw_hexagon(cr, chars, cx, cy, cell, u)

        # middle: text being converted and candidates
        mx0 = gx + PAD_COLS * cell + 20 * u
        mw = (cx - reach - 20 * u) - mx0
        ty = py + pad + 23 * u
        self.rect(cr, mx0, py + pad, mw, 46 * u, 8 * u, (1, 1, 1, 0.08))
        x = mx0 + 12 * u
        if self.conv:
            for seg, hl in self.conv.segments:
                x0 = x
                if hl:
                    w = self.label_width(cr, seg, 24 * u)
                    self.rect(cr, x0 - 2 * u, ty - 16 * u, w + 4 * u, 32 * u, 4 * u,
                              (0.35, 0.55, 1, 0.9))
                x = self.label(cr, seg, x0, ty, 24 * u, (1, 1, 1, 1), anchor="w")
                cr.rectangle(x0, ty + 15 * u, x - x0, 2 * u)
                cr.set_source_rgba(1, 1, 1, 0.8)
                cr.fill()
            self.label(cr, "▏", x, ty, 24 * u, (1, 1, 1, 1), anchor="w")
        if self.conv and self.conv.candidates:
            self.draw_candidates(cr, mx0, py + pad + 72 * u, mw, u)
        elif self.message:
            self.label(cr, self.message, mx0 + mw / 2, py + pad + 72 * u, 14 * u, (1, 0.6, 0.5, 1))

        return True

    def draw_candidates(self, cr, x, y, width, u):
        """One row of candidates around the focused one."""
        cands, focus = self.conv.candidates, self.conv.focused
        start = 0
        if focus is not None:
            start = max(0, min(focus - 3, len(cands) - 9))
        for i in range(start, min(len(cands), start + 9)):
            text = cands[i]
            w = self.label_width(cr, text, 18 * u) + 14 * u
            if w > width and i > start:
                break
            if i == focus:
                self.rect(cr, x, y - 14 * u, w, 28 * u, 6 * u, (0.35, 0.55, 1, 0.9))
            self.label(cr, text, x + 7 * u, y, 18 * u, (1, 1, 1, 1), anchor="w")
            x += w + 6 * u
            width -= w + 6 * u

    def draw_flick(self, cr, chars, cx, cy, cell, u):
        """Phone-style cross: centre あ, ← い ↑ う → え ↓ お."""
        pending = None
        if self.flick_start is not None:
            d = flick_direction(self.flick_start, self.flick_now)
            pending = "c" if d is None else d
        spots = {"c": (0, 0, 0), "w": (-1, 0, 1), "n": (0, -1, 2), "e": (1, 0, 3), "s": (0, 1, 4)}
        for d, (dx, dy, col) in spots.items():
            x, y = cx + dx * cell, cy + dy * cell
            self.rect(cr, x - 0.45 * cell, y - 0.45 * cell, 0.9 * cell, 0.9 * cell,
                      0.13 * cell, (0.35, 0.55, 1, 0.9) if d == pending else (1, 1, 1, 0.10))
            self.label(cr, shown(chars[col]), x, y, 0.44 * cell, (1, 1, 1, 1))

    def draw_hexagon(self, cr, chars, cx, cy, cell, u):
        radius = 1.1 * cell
        for i in range(HEX_SECTORS):
            a = math.radians(90 - 60 * i)
            x, y = cx + radius * math.cos(a), cy - radius * math.sin(a)
            active = i == self.sector
            empty = i == EMPTY_SECTOR
            fill = (0.35, 0.55, 1, 0.9) if active and not empty else (1, 1, 1, 0.04 if empty else 0.10)
            self.hexagon(cr, x, y, cell * 0.52, fill)
            if not empty:
                self.label(cr, shown(chars[i]), x, y, 0.44 * cell, (1, 1, 1, 1))
        self.hexagon(cr, cx, cy, cell * 0.22, (1, 1, 1, 0.18))

    @staticmethod
    def hexagon(cr, x, y, r, rgba):
        """Pointy-top hexagon centred on (x, y)."""
        for k in range(6):
            a = math.radians(90 + 60 * k)
            (cr.move_to if k == 0 else cr.line_to)(x + r * math.cos(a), y - r * math.sin(a))
        cr.close_path()
        cr.set_source_rgba(*rgba)
        cr.fill()

    @staticmethod
    def rect(cr, x, y, w, h, r, rgba):
        cr.new_sub_path()
        cr.arc(x + w - r, y + r, r, -math.pi / 2, 0)
        cr.arc(x + w - r, y + h - r, r, 0, math.pi / 2)
        cr.arc(x + r, y + h - r, r, math.pi / 2, math.pi)
        cr.arc(x + r, y + r, r, math.pi, 3 * math.pi / 2)
        cr.close_path()
        cr.set_source_rgba(*rgba)
        cr.fill()

    def label(self, cr, text, x, y, size, rgba, anchor="c"):
        from gi.repository import Pango, PangoCairo
        layout = PangoCairo.create_layout(cr)
        layout.set_font_description(Pango.FontDescription(f"Noto Sans CJK JP {size:.0f}px"))
        layout.set_text(text, -1)
        _ink, logical = layout.get_pixel_extents()
        lx = x - logical.width / 2 if anchor == "c" else x
        cr.move_to(lx, y - logical.height / 2)
        cr.set_source_rgba(*rgba)
        PangoCairo.show_layout(cr, layout)
        return lx + logical.width

    def label_width(self, cr, text, size):
        from gi.repository import Pango, PangoCairo
        layout = PangoCairo.create_layout(cr)
        layout.set_font_description(Pango.FontDescription(f"Noto Sans CJK JP {size:.0f}px"))
        layout.set_text(text, -1)
        return layout.get_pixel_extents()[1].width


def main():
    os.environ.setdefault("DISPLAY", ":0")
    gi.require_version("PangoCairo", "1.0")
    kb = Keyboard(os.environ["DISPLAY"])
    import signal
    for sig in (signal.SIGINT, signal.SIGTERM):
        GLib.unix_signal_add(GLib.PRIORITY_DEFAULT, sig, lambda *_: Gtk.main_quit() or False)
    if "--show" in sys.argv:
        GLib.idle_add(lambda: kb.show() and False)
    try:
        Gtk.main()
    finally:
        kb.grabber.release()
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except KeyboardInterrupt:
        sys.exit(130)
