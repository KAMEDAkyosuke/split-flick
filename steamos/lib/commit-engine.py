#!/usr/bin/env python3
"""IBus engine that commits the split-flick keyboard's text into the game.

The game is connected to this engine over XIM, so the text reaches Wine as an
IME result string, which games read as Unicode (text typed as plain key
presses reaches some games, e.g. Diablo IV, through the ANSI code page and
arrives as "?" or garbage). Key events from the game's own input are all left
for the game to handle.

Connects to the ibus daemon in $IBUS_ADDRESS, registers itself and becomes
the global engine.

Text written to the unix socket at $SPLIT_FLICK_COMMIT_SOCKET is committed to
the focused input context. The socket replies "ok", or "no-focus" when no
input context has the focus. Each newline in the text is sent as a press of
the Enter key, and each "\\b" as a press of BackSpace. While no client window
is focused ibus-daemon focuses its own fallback context, so "ok" can still
mean the text went nowhere.
"""

import os
import sys

import gi

gi.require_version("IBus", "1.0")
from gi.repository import Gio, GLib, GObject, IBus  # noqa: E402

ENGINE_NAME = "split-flick-commit"
DEBUG = bool(os.environ.get("SPLIT_FLICK_DEBUG"))
COMMIT_SOCKET = os.environ.get("SPLIT_FLICK_COMMIT_SOCKET")
MAX_COMMIT_BYTES = 64 * 1024


class CommitEngine(IBus.Engine):
    __gtype_name__ = "SplitFlickCommitEngine"

    # The engine instance whose input context has the focus, if any.
    focused = None

    def do_focus_in(self):
        if DEBUG:
            print(f"focus in {id(self):x}", file=sys.stderr, flush=True)
        CommitEngine.focused = self

    def do_focus_out(self):
        if DEBUG:
            print(f"focus out {id(self):x}", file=sys.stderr, flush=True)
        if CommitEngine.focused is self:
            CommitEngine.focused = None

    def do_destroy(self):
        if CommitEngine.focused is self:
            CommitEngine.focused = None
        IBus.Engine.do_destroy(self)

    def do_process_key_event(self, keyval, keycode, state):
        # The game's own keys are not ours to change.
        return False


# Control characters in the text that are sent as key presses instead:
# character -> (keyval, evdev key code; IBus key codes are evdev codes).
CONTROL_KEYS = {
    "\n": (IBus.KEY_Return, 28),
    "\b": (IBus.KEY_BackSpace, 14),
}


def commit_with_keys(engine, text):
    """Commit text, turning each character in CONTROL_KEYS into a key press."""
    part = []

    def flush():
        if part:
            engine.commit_text(IBus.Text.new_from_string("".join(part)))
            part.clear()

    for ch in text:
        if ch in CONTROL_KEYS:
            flush()
            keyval, keycode = CONTROL_KEYS[ch]
            engine.forward_key_event(keyval, keycode, 0)
            engine.forward_key_event(keyval, keycode, IBus.ModifierType.RELEASE_MASK)
        else:
            part.append(ch)
    flush()


def start_commit_server(path):
    """Commit whatever is written to the unix socket at path."""
    try:
        os.unlink(path)
    except FileNotFoundError:
        pass
    service = Gio.SocketService()
    old = os.umask(0o077)
    try:
        service.add_address(Gio.UnixSocketAddress.new(path), Gio.SocketType.STREAM,
                            Gio.SocketProtocol.DEFAULT, None)
    finally:
        os.umask(old)

    def incoming(_service, conn, _source):
        try:
            stream = conn.get_input_stream()
            data = b""
            while len(data) <= MAX_COMMIT_BYTES:
                chunk = stream.read_bytes(4096, None).get_data()
                if not chunk:
                    break
                data += chunk
            text = data[:MAX_COMMIT_BYTES].decode("utf-8", "replace")
            engine = CommitEngine.focused
            if not text:
                reply = b"empty\n"
            elif engine is None:
                reply = b"no-focus\n"
            else:
                commit_with_keys(engine, text)
                reply = b"ok\n"
            if DEBUG:
                print(f"commit {text!r}: {reply.decode().strip()}", file=sys.stderr, flush=True)
            conn.get_output_stream().write_all(reply, None)
            conn.close(None)
        except GLib.Error as e:
            print(f"commit socket: {e.message}", file=sys.stderr, flush=True)
        return True

    service.connect("incoming", incoming)
    service.start()
    return service


def main():
    IBus.init()
    bus = IBus.Bus()
    if not bus.is_connected():
        print("cannot connect to ibus daemon", file=sys.stderr)
        return 1

    loop = GLib.MainLoop()
    bus.connect("disconnected", lambda *_: loop.quit())
    # systemd stops us with SIGTERM; quit cleanly so the socket is removed.
    import signal
    for sig in (signal.SIGTERM, signal.SIGINT):
        GLib.unix_signal_add(GLib.PRIORITY_DEFAULT, sig, lambda: loop.quit() or False)

    factory = IBus.Factory.new(bus.get_connection())
    factory.add_engine(ENGINE_NAME, GObject.type_from_name(CommitEngine.__gtype_name__))

    component = IBus.Component(
        name="io.github.kamedakyosuke.SplitFlick",
        description="split-flick commit engine",
        version="0.1",
        license="MIT",
        author="split-flick",
        homepage="https://github.com/KAMEDAkyosuke/split-flick",
        command_line="",
        textdomain="",
    )
    component.add_engine(IBus.EngineDesc(
        name=ENGINE_NAME,
        longname="split-flick",
        description="Commit text typed on the split-flick keyboard",
        language="ja",
        license="MIT",
        author="split-flick",
        icon="",
        layout="us",
    ))
    bus.register_component(component)
    # ibus-daemon finds the factory for a component through this bus name.
    bus.request_name(component.get_name(), 0)
    # Selecting the engine makes ibus-daemon call back into our factory, so it
    # has to happen asynchronously once the main loop is running.
    status = {"code": 0}

    def selected(bus_, result):
        try:
            if not bus_.set_global_engine_async_finish(result):
                raise RuntimeError("rejected")
        except Exception as e:  # noqa: BLE001
            print(f"cannot select {ENGINE_NAME}: {e}", file=sys.stderr)
            status["code"] = 1
            loop.quit()

    GLib.idle_add(lambda: bus.set_global_engine_async(ENGINE_NAME, -1, None, selected) and False)
    if not COMMIT_SOCKET:
        print("SPLIT_FLICK_COMMIT_SOCKET is not set", file=sys.stderr)
        return 1
    service = start_commit_server(COMMIT_SOCKET)
    loop.run()
    if service:
        service.stop()
        try:
            os.unlink(COMMIT_SOCKET)
        except FileNotFoundError:
            pass
    return status["code"]


if __name__ == "__main__":
    sys.exit(main())
