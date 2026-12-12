//! IBus engine that commits the split-flick keyboard's text into the game.
//!
//! The game is connected to this engine over XIM, so the text reaches Wine as
//! an IME result string, which games read as Unicode (text typed as plain key
//! presses reaches some games, e.g. Diablo IV, through the ANSI code page and
//! arrives as "?" or garbage). Key events from the game's own input are all
//! left for the game to handle.
//!
//! Connects to the ibus daemon in $IBUS_ADDRESS, registers itself and becomes
//! the global engine. The D-Bus interfaces and the serialized forms of
//! IBusComponent, IBusEngineDesc and IBusText follow ibus 1.5.34
//! (src/ibusengine.c, ibusfactory.c, ibuscomponent.c, ibusenginedesc.c,
//! ibustext.c).
//!
//! Text written to the unix socket at $SPLIT_FLICK_COMMIT_SOCKET is committed
//! to the focused input context. The socket replies "ok", or "no-focus" when
//! no input context has the focus. Each newline in the text is sent as a
//! press of the Enter key, and each "\b" as a press of BackSpace. While no
//! client window is focused ibus-daemon focuses its own fallback context, so
//! "ok" can still mean the text went nowhere.
//!
//! Also: split-flick-commit-engine --xim-registered ATOM
//!   exits 0 if the selection ATOM (e.g. @server=split-flick) on $DISPLAY has
//!   an owner, that is, if that XIM server is running.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::unix::io::{AsRawFd, RawFd};
use std::os::unix::net::UnixListener;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use zbus::zvariant::{OwnedObjectPath, OwnedValue, StructureBuilder, Value};
use zbus::{blocking, interface, ObjectServer};

const ENGINE_NAME: &str = "split-flick-commit";
const COMPONENT_NAME: &str = "io.github.kamedakyosuke.SplitFlick";
const MAX_COMMIT_BYTES: usize = 64 * 1024;

const IBUS_SERVICE: &str = "org.freedesktop.IBus";
const IBUS_PATH: &str = "/org/freedesktop/IBus";
const FACTORY_PATH: &str = "/org/freedesktop/IBus/Factory";
const ENGINE_IFACE: &str = "org.freedesktop.IBus.Engine";

// Control characters in the text that are sent as key presses instead:
// (character, keyval, evdev key code; IBus key codes are evdev codes).
const CONTROL_KEYS: [(char, u32, u32); 2] = [('\n', 0xff0d, 28), ('\x08', 0xff08, 14)];
const RELEASE_MASK: u32 = 1 << 30;

fn debug() -> bool {
    std::env::var_os("SPLIT_FLICK_DEBUG").is_some_and(|v| !v.is_empty())
}

/// Shared between the engines and the commit socket.
#[derive(Default)]
struct Shared {
    /// object path of the engine whose input context has the focus
    focused: Mutex<Option<String>>,
    next: AtomicU32,
}

// ------------------------------------------------------------ D-Bus objects

struct Factory {
    shared: Arc<Shared>,
}

fn failed(e: impl std::fmt::Display) -> zbus::fdo::Error {
    zbus::fdo::Error::Failed(e.to_string())
}

#[interface(name = "org.freedesktop.IBus.Factory")]
impl Factory {
    /// ibus-daemon asks for one engine per input context.
    async fn create_engine(
        &self,
        name: &str,
        #[zbus(object_server)] server: &ObjectServer,
    ) -> zbus::fdo::Result<OwnedObjectPath> {
        if name != ENGINE_NAME {
            return Err(failed(format!("no engine {name}")));
        }
        let n = self.shared.next.fetch_add(1, Ordering::SeqCst) + 1;
        let path = format!("/org/freedesktop/IBus/Engine/{n}");
        let engine = Engine { shared: self.shared.clone(), path: path.clone() };
        server.at(path.as_str(), engine).await.map_err(failed)?;
        server.at(path.as_str(), Service { shared: self.shared.clone(), path: path.clone() })
            .await.map_err(failed)?;
        if debug() {
            eprintln!("created {path}");
        }
        OwnedObjectPath::try_from(path).map_err(failed)
    }
}

struct Engine {
    shared: Arc<Shared>,
    path: String,
}

impl Engine {
    fn focus(&self, on: bool) {
        if debug() {
            eprintln!("focus {} {}", if on { "in" } else { "out" }, self.path);
        }
        let mut f = self.shared.focused.lock().unwrap();
        if on {
            *f = Some(self.path.clone());
        } else if f.as_deref() == Some(self.path.as_str()) {
            *f = None;
        }
    }
}

/// Everything but focus is left alone.
#[interface(name = "org.freedesktop.IBus.Engine")]
impl Engine {
    /// The game's own keys are not ours to change.
    fn process_key_event(&self, _keyval: u32, _keycode: u32, _state: u32) -> bool {
        false
    }
    fn set_cursor_location(&self, _x: i32, _y: i32, _w: i32, _h: i32) {}
    fn process_hand_writing_event(&self, _coordinates: Vec<f64>) {}
    fn cancel_hand_writing(&self, _n_strokes: u32) {}
    fn set_capabilities(&self, _caps: u32) {}
    fn property_activate(&self, _name: &str, _state: u32) {}
    fn property_show(&self, _name: &str) {}
    fn property_hide(&self, _name: &str) {}
    fn candidate_clicked(&self, _index: u32, _button: u32, _state: u32) {}
    fn focus_in(&self) {
        self.focus(true);
    }
    fn focus_in_id(&self, _object_path: &str, _client: &str) {
        self.focus(true);
    }
    fn focus_out(&self) {
        self.focus(false);
    }
    fn focus_out_id(&self, _object_path: &str) {
        self.focus(false);
    }
    fn reset(&self) {}
    fn enable(&self) {}
    fn disable(&self) {}
    fn page_up(&self) {}
    fn page_down(&self) {}
    fn cursor_up(&self) {}
    fn cursor_down(&self) {}
    fn set_surrounding_text(&self, _text: OwnedValue, _cursor_pos: u32, _anchor_pos: u32) {}
    fn panel_extension_received(&self, _event: OwnedValue) {}
    fn panel_extension_register_keys(&self, _data: OwnedValue) {}

    /// FocusIn / FocusOut without the input context's id are enough.
    #[zbus(property)]
    fn focus_id(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn active_surrounding_text(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn content_type(&self) -> (u32, u32) {
        (0, 0)
    }
    #[zbus(property)]
    fn set_content_type(&mut self, _value: (u32, u32)) {}
}

struct Service {
    shared: Arc<Shared>,
    path: String,
}

#[interface(name = "org.freedesktop.IBus.Service")]
impl Service {
    /// The input context went away. Its objects are left in place (a few per
    /// game), only the focus is dropped.
    fn destroy(&self) {
        let mut f = self.shared.focused.lock().unwrap();
        if f.as_deref() == Some(self.path.as_str()) {
            *f = None;
        }
    }
}

// ------------------------------------------------------- serialized objects

fn no_attachments() -> HashMap<String, Value<'static>> {
    HashMap::new()
}

/// IBusSerializable: (type name, attachments, fields...).
fn serializable(type_name: &str) -> StructureBuilder<'static> {
    StructureBuilder::new().add_field(type_name.to_string()).add_field(no_attachments())
}

/// An IBusText with no attributes: (sa{sv}sv), the variant an IBusAttrList.
fn ibus_text(text: &str) -> zbus::zvariant::Result<Value<'static>> {
    let attrs = serializable("IBusAttrList").add_field(Vec::<Value<'static>>::new()).build()?;
    let text = serializable("IBusText")
        .add_field(text.to_string())
        .append_field(Value::Value(Box::new(Value::from(attrs))))
        .build()?;
    Ok(Value::from(text))
}

fn component() -> zbus::zvariant::Result<Value<'static>> {
    // name, longname, description, language, license, author, icon, layout,
    // rank, hotkeys, symbol, setup, layout_variant, layout_option, version,
    // textdomain, icon_prop_key
    let mut desc = serializable("IBusEngineDesc");
    for s in [ENGINE_NAME, "split-flick", "Commit text typed on the split-flick keyboard",
              "ja", "MIT", "split-flick", "", "us"] {
        desc = desc.add_field(s.to_string());
    }
    desc = desc.add_field(0u32);
    for _ in 0..8 {
        desc = desc.add_field(String::new());
    }
    let desc = desc.build()?;
    // name, description, version, license, author, homepage, exec,
    // textdomain, observed paths, engines
    let mut comp = serializable("IBusComponent");
    for s in [COMPONENT_NAME, "split-flick commit engine", "0.1", "MIT", "split-flick",
              "https://github.com/KAMEDAkyosuke/split-flick", "", ""] {
        comp = comp.add_field(s.to_string());
    }
    let comp = comp
        .add_field(Vec::<Value<'static>>::new())
        .add_field(vec![Value::from(desc)])
        .build()?;
    Ok(Value::from(comp))
}

// ------------------------------------------------------------- committing

/// Commit text, turning each character in CONTROL_KEYS into a key press.
fn commit_with_keys(conn: &blocking::Connection, path: &str, text: &str) -> zbus::Result<()> {
    let mut part = String::new();
    let flush = |part: &mut String| -> zbus::Result<()> {
        if !part.is_empty() {
            conn.emit_signal(None::<&str>, path, ENGINE_IFACE, "CommitText", &(ibus_text(part)?,))?;
            part.clear();
        }
        Ok(())
    };
    for ch in text.chars() {
        if let Some(&(_, keyval, keycode)) = CONTROL_KEYS.iter().find(|k| k.0 == ch) {
            flush(&mut part)?;
            for state in [0, RELEASE_MASK] {
                conn.emit_signal(None::<&str>, path, ENGINE_IFACE, "ForwardKeyEvent",
                                 &(keyval, keycode, state))?;
            }
        } else {
            part.push(ch);
        }
    }
    flush(&mut part)
}

/// Read one client's text and commit it; returns the reply.
fn serve_client(conn: &blocking::Connection, shared: &Shared, mut s: std::os::unix::net::UnixStream) {
    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(2)));
    let mut data = Vec::new();
    let _ = (&mut s).take(MAX_COMMIT_BYTES as u64).read_to_end(&mut data);
    let text = String::from_utf8_lossy(&data).into_owned();
    let focused = shared.focused.lock().unwrap().clone();
    let reply = match (&focused, text.is_empty()) {
        (_, true) => "empty".to_string(),
        (None, _) => "no-focus".to_string(),
        (Some(path), _) => match commit_with_keys(conn, path, &text) {
            Ok(()) => "ok".to_string(),
            Err(e) => format!("error: {e}"),
        },
    };
    if debug() {
        eprintln!("commit {text:?}: {reply}");
    }
    let _ = s.write_all(format!("{reply}\n").as_bytes());
}

/// SIGINT and SIGTERM, read from a signalfd.
fn signal_fd() -> RawFd {
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGINT);
        libc::sigaddset(&mut set, libc::SIGTERM);
        libc::sigprocmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
        libc::signalfd(-1, &set, libc::SFD_NONBLOCK | libc::SFD_CLOEXEC)
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let address = std::env::var("IBUS_ADDRESS").map_err(|_| "IBUS_ADDRESS is not set")?;
    let socket = std::env::var("SPLIT_FLICK_COMMIT_SOCKET")
        .map_err(|_| "SPLIT_FLICK_COMMIT_SOCKET is not set")?;
    // Block the signals before zbus starts its threads, so they inherit it.
    let sigfd = signal_fd();

    let shared = Arc::new(Shared::default());
    let conn = blocking::connection::Builder::address(address.as_str())?
        .serve_at(FACTORY_PATH, Factory { shared: shared.clone() })?
        .build()?;
    conn.call_method(Some(IBUS_SERVICE), IBUS_PATH, Some(IBUS_SERVICE), "RegisterComponent",
                     &(component()?,))?;
    // ibus-daemon finds the factory for a component through this bus name.
    conn.request_name(COMPONENT_NAME)?;
    // ibus-daemon calls back into the factory (on zbus's own thread) before
    // this returns.
    conn.call_method(Some(IBUS_SERVICE), IBUS_PATH, Some(IBUS_SERVICE), "SetGlobalEngine",
                     &(ENGINE_NAME,))
        .map_err(|e| format!("cannot select {ENGINE_NAME}: {e}"))?;

    let _ = std::fs::remove_file(&socket);
    let old = unsafe { libc::umask(0o077) };
    let listener = UnixListener::bind(&socket);
    unsafe { libc::umask(old) };
    let listener = listener?;

    let r = loop {
        let mut fds = [
            libc::pollfd { fd: sigfd, events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: listener.as_raw_fd(), events: libc::POLLIN, revents: 0 },
        ];
        if unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) } < 0 {
            let e = std::io::Error::last_os_error();
            if e.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            break Err(e.into());
        }
        // systemd stops us with SIGTERM; quit cleanly so the socket is removed.
        if fds[0].revents != 0 {
            break Ok(());
        }
        if fds[1].revents != 0 {
            match listener.accept() {
                Ok((s, _)) => serve_client(&conn, &shared, s),
                Err(e) => eprintln!("commit socket: {e}"),
            }
        }
    };
    let _ = std::fs::remove_file(&socket);
    r
}

/// Whether the X selection named atom has an owner on $DISPLAY.
fn xim_registered(atom: &str) -> bool {
    use x11rb::connection::Connection as _;
    use x11rb::protocol::xproto::ConnectionExt as _;
    let Ok((conn, _)) = x11rb::connect(None) else { return false };
    let Ok(Ok(reply)) = conn.intern_atom(true, atom.as_bytes()).map(|c| c.reply()) else { return false };
    if reply.atom == 0 {
        return false;
    }
    let owned = conn.get_selection_owner(reply.atom).ok().and_then(|c| c.reply().ok())
        .is_some_and(|r| r.owner != 0);
    let _ = conn.flush();
    owned
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--xim-registered") {
        let Some(atom) = args.get(2) else {
            eprintln!("usage: split-flick-commit-engine --xim-registered ATOM");
            std::process::exit(2);
        };
        std::process::exit(if xim_registered(atom) { 0 } else { 1 });
    }
    if let Err(e) = run() {
        eprintln!("split-flick-commit-engine: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signatures() {
        assert_eq!(ibus_text("あ").unwrap().value_signature().to_string(), "(sa{sv}sv)");
        assert_eq!(component().unwrap().value_signature().to_string(), "(sa{sv}ssssssssavav)");
        let Value::Structure(c) = component().unwrap() else { panic!() };
        let Value::Array(engines) = &c.fields()[11] else { panic!() };
        // each element of the av is a variant holding the IBusEngineDesc
        let Some(Value::Value(desc)) = engines.iter().next() else { panic!() };
        let Value::Structure(desc) = &**desc else { panic!() };
        assert_eq!(desc.signature().to_string(),
                   "(sa{sv}ssssssssussssssss)");
    }
}
