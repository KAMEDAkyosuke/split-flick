#!/usr/bin/env python3
"""Register (add) or remove the hidden Steam shortcut "split-flick" whose
controller layout binds nothing.

While the keyboard is open in a game that reads the controller through the
Steam Input API (Slay the Spire 2: none of its processes has an input device
open), the keyboard tells Steam to use this layout
(steam://forceinputappid/split-flick), so that the game does not see the
controller. The keyboard does so only while the file
~/.config/split-flick/steam-input-layout, left here, is there. Experimental.

Steam rewrites shortcuts.vdf when it exits, so Steam is shut down first; in
Game Mode it starts again by itself.
"""

import glob
import os
import shutil
import struct
import subprocess
import sys
import time
import zlib

NAME = "split-flick"
EXE = '"%s"' % os.path.expanduser("~/.local/bin/split-flick")
APPID = zlib.crc32((EXE + NAME).encode()) | 0x80000000
# Steam reads the shortcut's layout from the folder named as the shortcut
# (checked in its log: "Loaded Config for Local Selection Path ...
# config/split-flick/..."). Without it Steam falls back to a gamepad layout,
# which the game then reads through a virtual gamepad.
LAYOUT_DIR = NAME
CONTROLLERS = ["controller_neptune", "controller_triton"]
STEAM = os.path.expanduser("~/.local/share/Steam")
MARK = os.path.join(os.environ.get("XDG_CONFIG_HOME") or os.path.expanduser("~/.config"),
                    "split-flick", "steam-input-layout")
BACKUP = ".bak-split-flick"


def nothing_layout(controller):
    return (
        '"controller_mappings"\n{\n'
        '\t"version"\t\t"3"\n'
        '\t"revision"\t\t"1"\n'
        '\t"title"\t\t"split-flick: nothing"\n'
        '\t"description"\t\t"Binds nothing; used while the split-flick keyboard is open"\n'
        '\t"creator"\t\t"-1"\n'
        f'\t"controller_type"\t\t"{controller}"\n'
        '\t"major_revision"\t\t"0"\n'
        '\t"minor_revision"\t\t"0"\n'
        '\t"Timestamp"\t\t"0"\n'
        '\t"preset"\n\t{\n'
        '\t\t"id"\t\t"0"\n'
        '\t\t"name"\t\t"Default"\n'
        '\t\t"group_source_bindings"\n\t\t{\n\t\t}\n'
        '\t}\n'
        '\t"settings"\n\t{\n\t}\n'
        '}\n'
    )


# -- binary VDF (shortcuts.vdf)

def read(b, i):
    d = {}
    while True:
        t = b[i]
        i += 1
        if t == 8:
            return d, i
        j = b.index(0, i)
        k = b[i:j].decode()
        i = j + 1
        if t == 0:
            v, i = read(b, i)
        elif t == 1:
            j = b.index(0, i)
            v = b[i:j].decode()
            i = j + 1
        elif t == 2:
            v = struct.unpack_from("<I", b, i)[0]
            i += 4
        else:
            raise SystemExit(f"shortcuts.vdf: unexpected type {t}")
        d[k] = (t, v)


def write(d):
    out = bytearray()
    for k, (t, v) in d.items():
        out.append(t)
        out += k.encode() + b"\0"
        if t == 0:
            out += write(v) + b"\x08"
        elif t == 1:
            out += v.encode() + b"\0"
        else:
            out += struct.pack("<I", v)
    return bytes(out)


def load(path):
    b = open(path, "rb").read()
    root, end = read(b, 0)
    if write(root) + b"\x08" != b[:end] or end != len(b):
        raise SystemExit(f"{path}: not understood; nothing changed")
    return root


def has_shortcut(root):
    return any(e.get("AppName", (1, ""))[1] == NAME for _, e in root["shortcuts"][1].values())


def shortcut():
    return (0, {
        "appid": (2, APPID), "AppName": (1, NAME), "Exe": (1, EXE),
        "StartDir": (1, '"%s"' % os.path.dirname(EXE.strip('"'))), "icon": (1, ""),
        "ShortcutPath": (1, ""), "LaunchOptions": (1, ""), "IsHidden": (2, 1),
        "AllowDesktopConfig": (2, 1), "AllowOverlay": (2, 0), "OpenVR": (2, 0),
        "Devkit": (2, 0), "DevkitGameID": (1, ""), "DevkitOverrideAppID": (2, 0),
        "LastPlayTime": (2, 0), "FlatpakAppID": (1, ""), "sortas": (1, ""), "tags": (0, {}),
    })


# -- text VDF (configset_*.vdf)

def configset_entry(name):
    return f'\t"{name}"\n\t{{\n\t\t"autosave"\t\t"1"\n\t}}\n'


def edit_configset(path, layout_dir, add):
    text = open(path).read() if os.path.exists(path) else '"controller_config"\n{\n}\n'
    entry = configset_entry(layout_dir)
    if add and f'"{layout_dir}"' not in text:
        end = text.rstrip().rfind("}")
        text = text[:end] + entry + text[end:]
    elif not add:
        text = text.replace(entry, "")
    else:
        return
    if os.path.exists(path) and not os.path.exists(path + BACKUP):
        shutil.copy2(path, path + BACKUP)
    open(path, "w").write(text)


def steam_running():
    return subprocess.run(["pgrep", "-u", str(os.getuid()), "-x", "steam"],
                          stdout=subprocess.DEVNULL).returncode == 0


def steam_age():
    """Seconds since Steam started, or None when it is not running."""
    r = subprocess.run(["pgrep", "-o", "-u", str(os.getuid()), "-x", "steam"],
                       capture_output=True, text=True)
    if r.returncode != 0:
        return None
    r = subprocess.run(["ps", "-o", "etimes=", "-p", r.stdout.split()[0]], capture_output=True, text=True)
    return int(r.stdout.strip() or 0)


# Shutting Steam down while it is still starting can leave registry.vdf
# reset (Steam then asks for the language again); in Game Mode it starts
# again within moments of exiting, so let it settle first.
SETTLE = 30


def shut_down_steam():
    age = steam_age()
    if age is None:
        return
    if age < SETTLE:
        print(f"Steam has just started; waiting {SETTLE - age} s before shutting it down...")
        time.sleep(SETTLE - age)
    print("Shutting Steam down (in Game Mode it starts again by itself)...")
    subprocess.run(["steam", "-shutdown"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    # Look often: in Game Mode Steam starts again within moments.
    for _ in range(600):
        if not steam_running():
            return
        time.sleep(0.1)
    raise SystemExit("Steam did not exit; nothing changed")


def main():
    if len(sys.argv) != 2 or sys.argv[1] not in ("add", "remove"):
        raise SystemExit("usage: steam-input-block.py add|remove")
    add = sys.argv[1] == "add"
    shortcut_files = glob.glob(f"{STEAM}/userdata/*/config/shortcuts.vdf")
    accounts = glob.glob(f"{STEAM}/steamapps/common/Steam Controller Configs/*/config")
    # Read everything before Steam goes, so that nothing is half done.
    registered = [has_shortcut(load(p)) for p in shortcut_files]
    layout_dir = LAYOUT_DIR
    configsets = [os.path.join(a, f"configset_{c}.vdf") for a in accounts for c in CONTROLLERS]
    listed = [os.path.exists(c) and f'"{layout_dir}"' in open(c).read() for c in configsets]
    if all(r == add for r in registered) and (all(listed) if add else not any(listed)) \
            and (not add or (shortcut_files and listed)):
        print("Already registered." if add else "Not registered; nothing to remove.")
        mark(add)
        return
    shut_down_steam()

    for p in shortcut_files:
        root = load(p)
        entries = root["shortcuts"][1]
        mine = [k for k, (_, e) in entries.items() if e.get("AppName", (1, ""))[1] == NAME]
        if add == bool(mine):
            continue
        if not os.path.exists(p + BACKUP):
            shutil.copy2(p, p + BACKUP)
        if add:
            entries[str(len(entries))] = shortcut()
        else:
            kept = [e for k, e in entries.items() if k not in mine]
            root["shortcuts"] = (0, {str(i): e for i, e in enumerate(kept)})
        open(p, "wb").write(write(root) + b"\x08")

    for account in accounts:
        for controller in CONTROLLERS:
            layout = os.path.join(account, layout_dir, f"{controller}.vdf")
            if add:
                os.makedirs(os.path.dirname(layout), exist_ok=True)
                with open(layout, "w") as f:
                    f.write(nothing_layout(controller))
            elif os.path.exists(layout):
                os.remove(layout)
            edit_configset(os.path.join(account, f"configset_{controller}.vdf"), layout_dir, add)
        folder = os.path.join(account, layout_dir)
        if not add and os.path.isdir(folder) and not os.listdir(folder):
            os.rmdir(folder)
    mark(add)

    print("Registered the layout that binds nothing." if add else "Removed the layout that binds nothing.")


def mark(add):
    if add:
        os.makedirs(os.path.dirname(MARK), exist_ok=True)
        open(MARK, "w").close()
    elif os.path.exists(MARK):
        os.remove(MARK)


if __name__ == "__main__":
    main()
