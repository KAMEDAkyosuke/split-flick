//! The keyboard's ties to the rest of the system: grabbing Steam's virtual
//! gamepads, handing text to the game's engine, and the settings file.

use std::ffi::CString;
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::net::Shutdown;
use std::os::unix::io::RawFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

pub const NAME: &str = "split-flick";

// ---------------------------------------------------------- input grabbing

const EVIOCGRAB: u32 = 0x4004_4590;

/// evdev nodes of the gamepads Steam Input creates for games.
fn steam_virtual_pads() -> Vec<String> {
    let Ok(dir) = fs::read_dir("/sys/class/input") else { return Vec::new() };
    let mut out = Vec::new();
    for e in dir.flatten() {
        let node = e.file_name().to_string_lossy().into_owned();
        if !node.starts_with("event") {
            continue;
        }
        let Ok(name) = fs::read_to_string(e.path().join("device/name")) else { continue };
        let real = fs::canonicalize(e.path()).unwrap_or_default();
        if real.to_string_lossy().contains("/devices/virtual/")
            && name.trim().starts_with("Microsoft X-Box 360 pad") {
            out.push(format!("/dev/input/{node}"));
        }
    }
    out
}

/// Keeps the game from seeing the controller while the keyboard is open.
#[derive(Default)]
pub struct Grabber {
    pub fds: Vec<RawFd>,
}

impl Grabber {
    pub fn grab(&mut self) {
        for path in steam_virtual_pads() {
            let Ok(c) = CString::new(path.clone()) else { continue };
            let fd = unsafe { libc::open(c.as_ptr(), libc::O_RDONLY | libc::O_NONBLOCK | libc::O_CLOEXEC) };
            if fd < 0 {
                eprintln!("cannot open {path}: {}", std::io::Error::last_os_error());
                continue;
            }
            if unsafe { libc::ioctl(fd, EVIOCGRAB as _, 1 as libc::c_int) } < 0 {
                eprintln!("cannot grab {path}: {}", std::io::Error::last_os_error());
                unsafe { libc::close(fd) };
                continue;
            }
            self.fds.push(fd);
        }
    }

    /// Events still arrive while grabbed; throw them away.
    pub fn drain(&mut self, fd: RawFd) {
        let mut buf = [0u8; 4096];
        loop {
            let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
            if n > 0 {
                continue;
            }
            if n < 0 && std::io::Error::last_os_error().kind() == ErrorKind::WouldBlock {
                return;
            }
            break;
        }
        unsafe { libc::close(fd) };
        self.fds.retain(|&f| f != fd);
    }

    pub fn release(&mut self) {
        for fd in self.fds.drain(..) {
            unsafe {
                libc::ioctl(fd, EVIOCGRAB as _, 0 as libc::c_int);
                libc::close(fd);
            }
        }
    }
}

// ------------------------------------------------------------- text output

fn runtime_dir() -> PathBuf {
    let base = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("/run/user/{}", unsafe { libc::getuid() })));
    base.join(NAME)
}

/// Hand text to every running split-flick engine; true if one took it.
pub fn send_text(text: &str) -> bool {
    let Ok(dir) = fs::read_dir(runtime_dir()) else { return false };
    let mut ok = false;
    for e in dir.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !(name.starts_with("commit-") && name.ends_with(".sock")) {
            continue;
        }
        let path = e.path();
        let result = (|| -> std::io::Result<String> {
            let mut s = UnixStream::connect(&path)?;
            s.set_read_timeout(Some(Duration::from_secs(2)))?;
            s.set_write_timeout(Some(Duration::from_secs(2)))?;
            s.write_all(text.as_bytes())?;
            s.shutdown(Shutdown::Write)?;
            let mut reply = [0u8; 64];
            let n = s.read(&mut reply)?;
            Ok(String::from_utf8_lossy(&reply[..n]).trim().to_string())
        })();
        match result {
            Ok(reply) => {
                eprintln!("{}: {reply}", path.display());
                ok = ok || reply == "ok";
            }
            Err(e) if matches!(e.kind(), ErrorKind::ConnectionRefused | ErrorKind::NotFound) => {}
            Err(e) => eprintln!("{}: {e}", path.display()),
        }
    }
    ok
}

// ---------------------------------------------------------------- settings

pub struct Setting {
    pub key: &'static str,
    pub default: i32,
    pub min: i32,
    pub max: i32,
    pub step: i32,
}

/// Shared by all games. Width and height in percent of the default size: the
/// width is that of the middle column (the trackpads stay square), the height
/// that of the trackpads.
pub const SETTINGS: [Setting; 3] = [
    Setting { key: "width", default: 100, min: 30, max: 150, step: 5 },
    Setting { key: "height", default: 100, min: 70, max: 130, step: 5 },
    Setting { key: "left_span", default: 50, min: 30, max: 100, step: 10 },
];
pub const WIDTH: usize = 0;
pub const HEIGHT: usize = 1;
pub const LEFT_SPAN: usize = 2;
pub type Settings = [i32; 3];

pub fn valid(i: usize, v: i32) -> bool {
    let s = &SETTINGS[i];
    (s.min..=s.max).contains(&v) && (v - s.min) % s.step == 0
}

fn config_dir() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config"));
    base.join(NAME)
}

fn settings_path() -> PathBuf {
    config_dir().join("settings.json")
}

/// Write a config file through a temporary one, so it is never half written.
fn write_config(path: &std::path::Path, body: &str) {
    let tmp = path.with_extension("tmp");
    let r = (|| {
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(&tmp, body)?;
        fs::rename(&tmp, path)
    })();
    if let Err(e) = r {
        eprintln!("cannot save {}: {e}", path.display());
    }
}

// --------------------------------------------------------- per-game places

/// Where the keyboard goes when nothing is saved for the game: its centre in
/// thousandths of the screen, at the bottom in the middle.
pub const DEFAULT_POSITION: (i32, i32) = (500, 775);
/// The name positions are kept under when the game is not known.
pub const NO_GAME: &str = "-";

fn positions_path() -> PathBuf {
    config_dir().join("positions")
}

/// The keyboard's position for each game: lines of "GAME X Y".
pub fn load_positions() -> Vec<(String, (i32, i32))> {
    let text = fs::read_to_string(positions_path()).unwrap_or_default();
    text.lines().filter_map(|l| {
        let mut it = l.split_whitespace();
        let (g, x, y) = (it.next()?, it.next()?.parse().ok()?, it.next()?.parse().ok()?);
        ((0..=1000).contains(&x) && (0..=1000).contains(&y)).then(|| (g.to_string(), (x, y)))
    }).collect()
}

pub fn save_positions(positions: &[(String, (i32, i32))]) {
    let body: String = positions.iter().map(|(g, (x, y))| format!("{g} {x} {y}\n")).collect();
    write_config(&positions_path(), &body);
}

/// The Steam app id of the game last started with split-flick, which the
/// launcher writes into game-DISPLAY while the game runs. The game's display
/// (gamescope gives each game its own Xwayland) is not the keyboard's, so the
/// newest file is taken.
pub fn current_game() -> Option<String> {
    let newest = fs::read_dir(runtime_dir()).ok()?.flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("game-"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .max()?;
    let id = fs::read_to_string(newest.1).ok()?;
    let id = id.trim();
    (!id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric())).then(|| id.to_string())
}

/// The integer after "key": in a small JSON object.
fn json_int(text: &str, key: &str) -> Option<i32> {
    let rest = &text[text.find(&format!("\"{key}\""))? + key.len() + 2..];
    let rest = rest.trim_start().strip_prefix(':')?.trim_start();
    let end = rest.find(|c: char| !(c.is_ascii_digit() || c == '-')).unwrap_or(rest.len());
    rest[..end].parse().ok()
}

pub fn load_settings() -> Settings {
    let text = fs::read_to_string(settings_path()).unwrap_or_default();
    let mut values = [0; 3];
    for (i, (v, s)) in values.iter_mut().zip(&SETTINGS).enumerate() {
        *v = match json_int(&text, s.key) {
            Some(x) if valid(i, x) => x,
            _ => s.default,
        };
    }
    // Earlier versions had one "size", which scaled the trackpads.
    if json_int(&text, "height").is_none() {
        if let Some(size) = json_int(&text, "size").filter(|&x| valid(HEIGHT, x)) {
            values[HEIGHT] = size;
        }
    }
    values
}

pub fn save_settings(values: &Settings) {
    let body = format!("{{{}}}", SETTINGS.iter().zip(values)
        .map(|(s, v)| format!("\"{}\": {v}", s.key)).collect::<Vec<_>>().join(", "));
    write_config(&settings_path(), &body);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json() {
        let t = r#"{"size": 110, "left_span":40}"#;
        assert_eq!(json_int(t, "size"), Some(110));
        assert_eq!(json_int(t, "left_span"), Some(40));
        assert_eq!(json_int(t, "other"), None);
        assert!(valid(HEIGHT, 115) && !valid(HEIGHT, 112) && !valid(WIDTH, 155));
    }
}
