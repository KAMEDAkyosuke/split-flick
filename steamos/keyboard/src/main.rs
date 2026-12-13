//! Japanese keyboard for Game Mode, typed with a Steam Controller or a Steam
//! Deck's own controls.
//!
//! Opened and closed with L4+R4. While open it is drawn over the game as a
//! gamescope external overlay (like mangoapp), and Steam's virtual gamepads
//! are grabbed so the game does not see the controller (for games that read
//! it through Steam Input, see system::reads_steam_input). The Steam and
//! "..." buttons close it, so that Steam's menus have the controller. Text goes straight
//! into the game through the split-flick engine of the running game (over
//! XIM) as soon as it is finished; kana being converted stay on the keyboard,
//! together with Mozc's candidates, until the conversion is committed.
//!
//! Layout:
//!   left trackpad   touch (no click) to choose the row, laid out like a phone
//!                   keypad; the row stays chosen after the thumb lifts:
//!                       あ か さ
//!                       た な は
//!                       ま や ら
//!                       ゛ わ 、
//!   right trackpad  flick, as on a phone: tap あ, slide ← い ↑ う → え ↓ お;
//!                   the character is typed when the thumb lifts
//!   L1 (hold)       symbols (tap = digit, as on a phone keypad)
//!   L2 (hold)       alphabet (phone keypad letters, a/A key)
//!   R1 (hold)       shift: katakana instead of hiragana, capital letters
//!                   A character takes the mode (and shift) that was held at
//!                   any point while it was being typed, so letting go of
//!                   L1/L2/R1 a little before lifting the right thumb is fine.
//!   X               cycle ゛ ゜ small kana / upper and lower case of the last
//!                   character (also one already typed into the game)
//!   B               backspace (in the game when nothing is being converted)
//!   Y               space
//!   R2              Enter in the game
//!
//! Conversion (Mozc, kana mode): kana, katakana too, go into a preedit first.
//!   Y               convert, then next candidate
//!   left stick      ← → move between segments, ↑ ↓ previous / next candidate
//!   D-pad ← →       make the focused segment one character shorter / longer
//!   R2              commit the conversion
//!   B               delete a kana, or cancel the conversion
//!
//!   left small btn  commit any conversion and close (⧉ on a Steam Deck)
//!   right small btn settings (☰ on a Steam Deck): D-pad ↑ ↓ choose, ← →
//!                   change, ☰ or B close; kept in
//!                   ~/.config/split-flick/settings.json. "大きさと位置" (A):
//!                   D-pad ← → width, ↑ ↓ height (for all games), left stick
//!                   moves the keyboard (for this game, kept in
//!                   ~/.config/split-flick/positions), Y default, A or B back
//!   L4+R4           close (a conversion in progress is kept)
//!
//! Usage: split-flick-keyboard [--show]   (in Game Mode; DISPLAY defaults to :0)

mod controller;
mod keyboard;
mod keys;
mod mozc;
mod render;
mod system;
mod x11;

use std::os::unix::io::RawFd;
use std::path::PathBuf;
use std::time::Instant;

use keyboard::Keyboard;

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

fn run(kb: &mut Keyboard, sigfd: RawFd) -> Result<(), Box<dyn std::error::Error>> {
    loop {
        if kb.win.events()? {
            kb.exposed();
        }
        // At most one frame per keyboard::FRAME; the controller reports far
        // more often while the keyboard is being moved.
        let mut wait = None;
        if kb.dirty {
            let next = kb.last_redraw + keyboard::FRAME;
            if Instant::now() >= next {
                kb.redraw()?;
            } else {
                wait = Some(next);
            }
        }
        kb.win.flush();

        let mut fds = vec![
            libc::pollfd { fd: sigfd, events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: kb.win.fd(), events: libc::POLLIN, revents: 0 },
        ];
        let inputs = fds.len();
        fds.extend(kb.reader.devices.iter().map(|d| libc::pollfd { fd: d.fd, events: libc::POLLIN, revents: 0 }));
        let grabbed = fds.len();
        fds.extend(kb.grabber.fds.iter().map(|&fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 }));
        let timeout = [kb.overlay_at, wait].into_iter().flatten().min().map_or(-1, |t| {
            t.saturating_duration_since(Instant::now()).as_millis() as i32 + 1
        });
        let r = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout) };
        if r < 0 {
            let e = std::io::Error::last_os_error();
            if e.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(e.into());
        }
        if fds[0].revents != 0 {
            return Ok(());
        }
        for (i, p) in fds.iter().enumerate().skip(inputs) {
            if p.revents == 0 {
                continue;
            }
            if i < grabbed {
                kb.on_input(p.fd);
            } else {
                kb.grabber.drain(p.fd);
            }
        }
        kb.tick(Instant::now());
    }
}

fn main() {
    let display = std::env::var("DISPLAY").ok().filter(|d| !d.is_empty()).unwrap_or(":0".into());
    let debug = std::env::var_os("SPLIT_FLICK_DEBUG").is_some_and(|v| !v.is_empty());
    // The Mozc helper is installed next to this program.
    let lib_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from))
        .unwrap_or_default();
    let mut kb = match Keyboard::new(&display, &lib_dir, debug) {
        Ok(kb) => kb,
        Err(e) => {
            eprintln!("split-flick-keyboard: {e}");
            std::process::exit(1);
        }
    };
    let sigfd = signal_fd();
    if std::env::args().any(|a| a == "--show") {
        kb.show();
        if let Ok(screen) = std::env::var("SPLIT_FLICK_SCREEN") {
            kb.open_screen(&screen);
        }
        if let Ok(text) = std::env::var("SPLIT_FLICK_TYPE") {
            kb.type_for_check(&text);
        }
        if let Some(n) = std::env::var("SPLIT_FLICK_BENCH").ok().and_then(|v| v.parse().ok()) {
            if let Err(e) = kb.bench(n) {
                eprintln!("bench: {e}");
            }
            kb.grabber.release();
            return;
        }
        if std::env::var_os("SPLIT_FLICK_SELF_TEST").is_some() {
            if let Err(e) = kb.self_test() {
                eprintln!("self test: {e}");
            }
            kb.grabber.release();
            return;
        }
    }
    let r = run(&mut kb, sigfd);
    kb.grabber.release();
    kb.steam_input.release();
    if let Err(e) = r {
        eprintln!("split-flick-keyboard: {e}");
        std::process::exit(1);
    }
}
