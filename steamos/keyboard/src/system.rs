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
    pub label: &'static str,
    pub default: i32,
    pub min: i32,
    pub max: i32,
    pub step: i32,
}

/// All in percent.
pub const SETTINGS: [Setting; 2] = [
    Setting { key: "size", label: "キーボードの大きさ", default: 100, min: 70, max: 130, step: 10 },
    Setting { key: "left_span", label: "子音の一覧の範囲", default: 50, min: 30, max: 100, step: 10 },
];
pub const SIZE: usize = 0;
pub const LEFT_SPAN: usize = 1;

fn settings_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config"));
    base.join(NAME).join("settings.json")
}

/// The integer after "key": in a small JSON object.
fn json_int(text: &str, key: &str) -> Option<i32> {
    let rest = &text[text.find(&format!("\"{key}\""))? + key.len() + 2..];
    let rest = rest.trim_start().strip_prefix(':')?.trim_start();
    let end = rest.find(|c: char| !(c.is_ascii_digit() || c == '-')).unwrap_or(rest.len());
    rest[..end].parse().ok()
}

pub fn load_settings() -> [i32; 2] {
    let text = fs::read_to_string(settings_path()).unwrap_or_default();
    let mut values = [0; 2];
    for (v, s) in values.iter_mut().zip(&SETTINGS) {
        *v = match json_int(&text, s.key) {
            Some(x) if (s.min..=s.max).contains(&x) && (x - s.min) % s.step == 0 => x,
            _ => s.default,
        };
    }
    values
}

pub fn save_settings(values: &[i32; 2]) {
    let path = settings_path();
    let body = format!("{{{}}}", SETTINGS.iter().zip(values)
        .map(|(s, v)| format!("\"{}\": {v}", s.key)).collect::<Vec<_>>().join(", "));
    let tmp = path.with_extension("json.tmp");
    let r = (|| {
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(&tmp, body)?;
        fs::rename(&tmp, &path)
    })();
    if let Err(e) = r {
        eprintln!("cannot save settings: {e}");
    }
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
    }
}
