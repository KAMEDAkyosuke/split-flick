//! The keyboard: controller input, text and conversion, and drawing.

use std::os::unix::io::RawFd;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::controller::{self as sc, Haptic, Reader, Side};
use crate::keys::{self, Dir, Key, Mode, Point, CASE, PAD_COLS, PAD_ROWS};
use crate::mozc::{self, Mozc};
use crate::render::{Anchor, Canvas, Cmd, Rgba};
use crate::system::{self, Grabber, Settings, SteamInput, DEFAULT_POSITION, HEIGHT, LEFT_SPAN, NO_GAME, SETTINGS, WIDTH};
use crate::x11::Window;
use crate::render::Rect;

const TOGGLE: u32 = sc::L4 | sc::R4;
/// The two small buttons, by place: as on an Xbox controller, the right one
/// (Menu, ☰) opens settings and the left one (View, ⧉) commits and closes.
/// controller.rs names them as on the Steam Controller, where the right one
/// is VIEW.
const LEFT_SMALL: u32 = sc::MENU; // ⧉ on a Steam Deck
const RIGHT_SMALL: u32 = sc::VIEW; // ☰ on a Steam Deck
const SEND: u32 = LEFT_SMALL;
/// L2 and R2 are analog: held once pulled past HIGH, released below LOW.
const TRIGGER_HIGH: i32 = 20000;
const TRIGGER_LOW: i32 = 8000;
/// Haptic strength. On a Steam Deck 0 dB was not felt at all, while -12 and
/// -24 dB felt the same.
const HAPTIC_GAIN_DB: i8 = -12;
/// Let a new frame land before gamescope shows the overlay, so the previous
/// one does not flash.
const SHOW_DELAY: Duration = Duration::from_millis(50);

/// D-pad held in the size and position mode: repeat after this, then every
/// REPEAT_EVERY.
const REPEAT_AFTER: Duration = Duration::from_millis(400);
const REPEAT_EVERY: Duration = Duration::from_millis(70);
/// Left stick moving the keyboard: dead zone (fraction of full tilt) and the
/// speed at full tilt, in screen heights per second.
const MOVE_DEAD: f64 = 0.2;
const MOVE_SPEED: f64 = 0.8;
/// Draw at most this often (the controller reports every few milliseconds).
pub const FRAME: Duration = Duration::from_millis(16);

/// Lines of the settings screen.
const SETTING_ITEMS: [&str; 2] = ["大きさと位置", "子音の一覧の範囲"];

const BLUE: Rgba = [0.35, 0.55, 1.0, 0.9];
const WHITE: Rgba = [1.0, 1.0, 1.0, 1.0];

fn faint(a: f32) -> Rgba {
    [1.0, 1.0, 1.0, a]
}

fn dist(a: Point, b: Point) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// A saved position (thousandths of the screen) as fractions.
fn to_fraction(p: (i32, i32)) -> (f64, f64) {
    (p.0 as f64 / 1000.0, p.1 as f64 / 1000.0)
}

/// Where the keyboard is drawn, in pixels.
struct Geometry {
    /// layout unit: 1 px on a 1280x800 screen
    u: f32,
    /// a trackpad (square)
    side: f32,
    pad: f32,
    pw: f32,
    ph: f32,
    px: f32,
    py: f32,
}

impl Geometry {
    /// Three columns: the left trackpad, the text and candidates, the right
    /// trackpad. The height setting scales the trackpads, the width setting
    /// the middle column; pos is the centre (fractions of the screen), and
    /// the keyboard is kept on the screen.
    fn new(width: f32, height: f32, settings: &Settings, pos: (f64, f64)) -> Geometry {
        let u = height / 800.0;
        let pad = 16.0 * u;
        let gaps = 2.0 * pad + 40.0 * u;
        let min_mid = 120.0 * u;
        let side = (280.0 * u * settings[HEIGHT] as f32 / 100.0)
            .min(height * 0.55)
            .min((width - gaps - min_mid) / 2.0);
        let mid = (568.0 * u * settings[WIDTH] as f32 / 100.0)
            .max(min_mid)
            .min(width - 2.0 * side - gaps);
        let (pw, ph) = (2.0 * side + gaps + mid, side + 2.0 * pad);
        let px = (pos.0 as f32 * width - pw / 2.0).clamp(0.0, (width - pw).max(0.0));
        let py = (pos.1 as f32 * height - ph / 2.0).clamp(0.0, (height - ph).max(0.0));
        Geometry { u, side, pad, pw, ph, px, py }
    }
}

pub struct Keyboard {
    pub win: Window,
    canvas: Canvas,
    pub reader: Reader,
    pub grabber: Grabber,
    mozc: Option<Mozc>,
    debug: bool,

    /// last character typed into the game
    last_char: Option<String>,
    message: String,
    visible: bool,
    /// from L1/L2 right now
    mode: Mode,
    /// what the current right-hand input types
    gesture_mode: Mode,
    /// R1 held during the current right-hand input
    gesture_shift: bool,
    settings: Settings,
    settings_open: bool,
    settings_item: usize,
    /// the size and position mode (in the settings)
    adjusting: bool,
    /// the keyboard's centre, fractions of the screen (saved in 1/1000)
    pos: (f64, f64),
    /// the game the keyboard is open for (its Steam app id), and where the
    /// keyboard goes for each game
    game: String,
    positions: Vec<(String, (i32, i32))>,
    /// D-pad direction held while adjusting, and when it repeats
    repeat: Option<(u32, Instant)>,
    /// when the last report came, for moving with the stick
    last_report: Option<Instant>,
    l2_down: bool,
    r2_down: bool,
    /// keypad (row, col); starts on あ
    key: (usize, usize),
    /// while the left trackpad is touched
    touch: Option<Point>,
    /// right trackpad: where the thumb came down, and where it is
    flick_start: Option<Point>,
    flick_now: Option<Point>,
    prev_buttons: u32,
    conv: Option<mozc::State>,
    /// The next words Mozc suggests right after a commit, and the one chosen
    /// with the left stick (R2 commits it).
    next: Option<mozc::State>,
    next_focus: Option<usize>,
    left_stick: Dir,
    /// hidraw node the last input came from; haptics go back there
    device: Option<RawFd>,
    /// Steam Input, taken from games that read the controller through it
    pub steam_input: SteamInput,

    /// the window needs drawing
    pub dirty: bool,
    /// The left stick is moving the keyboard: only its outline is drawn
    /// until the stick is let go.
    moving: bool,
    /// when to show the overlay (after a frame was drawn)
    pub overlay_at: Option<Instant>,
    /// the drawing calls of the frame on the screen (None: send everything)
    shown: Option<Vec<Cmd>>,
    pub last_redraw: Instant,
}

/// The most pixel bytes drawn and sent at once (see redraw).
const BAND_BYTES: usize = 1 << 20;

impl Keyboard {
    pub fn new(display: &str, lib_dir: &Path, debug: bool) -> Result<Keyboard, Box<dyn std::error::Error>> {
        let win = Window::open(display)?;
        let canvas = Canvas::new(win.width as u32, win.height as u32)?;
        let mozc = match Mozc::new(&lib_dir.join("mozc/mozc-helper-wrapper")) {
            Ok(m) => Some(m),
            Err(e) => {
                eprintln!("Mozc not available: {e}");
                None
            }
        };
        let reader = Reader::new();
        if reader.devices.is_empty() {
            return Err("no Steam Controller found".into());
        }
        let paths: Vec<&str> = reader.devices.iter().map(|d| d.path.as_str()).collect();
        eprintln!("devices: {}", paths.join(", "));
        let settings = system::load_settings();
        Ok(Keyboard {
            win, canvas, reader, grabber: Grabber::default(), mozc, debug,
            last_char: None, message: String::new(), visible: false,
            mode: Mode::Kana, gesture_mode: Mode::Kana, gesture_shift: false,
            settings, settings_open: false, settings_item: 0,
            adjusting: false, pos: (0.5, 0.775), repeat: None, last_report: None,
            game: NO_GAME.to_string(), positions: system::load_positions(),
            l2_down: false, r2_down: false, key: (0, 0), touch: None,
            flick_start: None, flick_now: None, prev_buttons: 0,
            conv: None, next: None, next_focus: None, left_stick: Dir::C, device: None, steam_input: SteamInput::default(),
            dirty: true, moving: false, overlay_at: None, shown: None, last_redraw: Instant::now(),
        })
    }

    // -- input

    pub fn on_input(&mut self, fd: RawFd) {
        for st in self.reader.read(fd) {
            self.device = Some(fd);
            self.handle(&st);
        }
    }

    /// As on the iPhone app: a tick on the left pad when the row changes, a
    /// click on the right pad when a character is entered.
    fn haptic(&self, side: Side, kind: Haptic) {
        if let Some(fd) = self.device {
            self.reader.haptic(fd, side, kind, HAPTIC_GAIN_DB);
        }
    }

    fn handle(&mut self, st: &sc::State) {
        let pressed = st.buttons & !self.prev_buttons;
        if self.debug && st.buttons != self.prev_buttons {
            println!("buttons: {:#010x}", st.buttons);
        }
        self.prev_buttons = st.buttons;

        if st.pressed(TOGGLE) && pressed & TOGGLE != 0 {
            if self.visible { self.hide() } else { self.show() }
            return;
        }
        if !self.visible {
            return;
        }
        // Steam's menus need the controller: let it go with the keyboard.
        if pressed & (sc::STEAM | sc::QAM) != 0 {
            self.hide();
            return;
        }

        if pressed & RIGHT_SMALL != 0 || (self.settings_open && !self.adjusting && pressed & sc::B != 0) {
            self.end_adjust();
            self.settings_open = !self.settings_open;
            // A right-hand gesture in progress is dropped, not typed.
            self.flick_start = None;
            self.flick_now = None;
            self.dirty = true;
            return;
        }
        if self.adjusting {
            self.handle_adjust(st, pressed);
            return;
        }
        if self.settings_open {
            self.handle_settings(pressed);
            return;
        }

        let mut changed = false;
        if st.lt > TRIGGER_HIGH {
            self.l2_down = true;
        } else if st.lt < TRIGGER_LOW {
            self.l2_down = false;
        }
        let mode = if st.pressed(sc::L1) { Mode::Symbol } else if self.l2_down { Mode::Alpha } else { Mode::Kana };
        if mode != self.mode {
            self.mode = mode;
            changed = true;
        }
        // A right-hand gesture in progress keeps the last non-kana mode it
        // saw, and shift once R1 was held.
        let mut shift = st.pressed(sc::R1);
        if self.flick_start.is_some() {
            if mode != Mode::Kana {
                self.gesture_mode = mode;
            }
            shift = shift || self.gesture_shift;
        } else {
            self.gesture_mode = mode;
        }
        if shift != self.gesture_shift {
            self.gesture_shift = shift;
            changed = true;
        }

        if st.pressed(sc::LEFT_PAD_TOUCH) {
            let span = self.settings[LEFT_SPAN] as f64 / 100.0;
            let touch = keys::left_pad_position(st.lpad_x, st.lpad_y, span);
            if self.debug && self.touch.is_none_or(|t| dist(touch, t) > 0.05) {
                println!("pad raw ({}, {}) -> ({:.2}, {:.2})", st.lpad_x, st.lpad_y, touch.0, touch.1);
            }
            let key = keys::pad_key(touch.0, touch.1, Some(self.key));
            if key != self.key {
                self.haptic(Side::Left, Haptic::Tick);
            }
            if key != self.key || self.touch.is_none_or(|t| dist(touch, t) > 0.02) {
                self.key = key;
                self.touch = Some(touch);
                changed = true;
            }
        } else if self.touch.is_some() {
            self.touch = None;
            changed = true;
        }

        if st.pressed(sc::RIGHT_PAD_TOUCH) {
            let pos = keys::pad_position(st.rpad_x, st.rpad_y);
            if self.flick_start.is_none() {
                self.flick_start = Some(pos);
                if self.debug {
                    println!("rpad down raw ({}, {})", st.rpad_x, st.rpad_y);
                }
            }
            if self.flick_now.is_none_or(|n| dist(pos, n) > 0.02) {
                self.flick_now = Some(pos);
                changed = true;
            }
        } else if let Some(start) = self.flick_start {
            let d = keys::flick_direction(start, self.flick_now.unwrap_or(start));
            if self.debug {
                println!("rpad up {start:?} -> {:?}: {d:?}", self.flick_now);
            }
            self.choose(keys::flick_column(d));
            self.flick_start = None;
            self.flick_now = None;
            changed = true;
        }

        // Left stick while there is a preedit: ← → move between segments (or
        // the cursor), ↑ ↓ previous / next candidate.
        let stick = keys::direction(st.lx as f64, st.ly as f64, 20000.0);
        if stick != self.left_stick {
            self.left_stick = stick;
            if self.composing() {
                match stick {
                    Dir::W => self.mozc_send(&["left"]),
                    Dir::E => self.mozc_send(&["right"]),
                    Dir::N => self.mozc_send(&["up"]),
                    Dir::S => self.mozc_send(&["down"]),
                    Dir::C => {}
                }
            } else if let Some(next) = &self.next {
                // ↓ ↑ choose among the next words (↑ from the first: none).
                let n = next.candidates.len();
                self.next_focus = match (stick, self.next_focus) {
                    (Dir::S | Dir::E, None) => Some(0),
                    (Dir::S | Dir::E, Some(i)) => Some((i + 1).min(n - 1)),
                    (Dir::N | Dir::W, Some(0)) => None,
                    (Dir::N | Dir::W, Some(i)) => Some(i - 1),
                    (_, f) => f,
                };
                changed = true;
            }
        }

        // D-pad ← → while converting: shrink / grow the focused segment.
        if self.converting() {
            if pressed & sc::DPAD_LEFT != 0 {
                self.mozc_send(&["shift", "left"]);
            }
            if pressed & sc::DPAD_RIGHT != 0 {
                self.mozc_send(&["shift", "right"]);
            }
        }


        if pressed & sc::B != 0 {
            self.backspace();
        }
        if pressed & sc::X != 0 {
            self.modify_last(None);
        }
        if pressed & sc::Y != 0 {
            self.space();
        }

        // R2: commit the conversion, or Enter (analog, as L2).
        if st.rt > TRIGGER_HIGH && !self.r2_down {
            self.r2_down = true;
            self.enter();
        } else if st.rt < TRIGGER_LOW {
            self.r2_down = false;
        }

        if pressed & SEND != 0 {
            self.commit_conversion();
            self.hide();
        }
        if changed {
            self.dirty = true;
        }
    }

    /// D-pad ↑ ↓ chooses a line, A opens the size and position mode, ← →
    /// changes the keypad's span (saved at once).
    fn handle_settings(&mut self, pressed: u32) {
        let n = SETTING_ITEMS.len();
        if pressed & sc::DPAD_UP != 0 {
            self.settings_item = (self.settings_item + n - 1) % n;
        }
        if pressed & sc::DPAD_DOWN != 0 {
            self.settings_item = (self.settings_item + 1) % n;
        }
        if self.settings_item == 0 && pressed & sc::A != 0 {
            self.adjusting = true;
            self.repeat = None;
            self.last_report = None;
        }
        let delta = (pressed & sc::DPAD_RIGHT != 0) as i32 - (pressed & sc::DPAD_LEFT != 0) as i32;
        if self.settings_item == 1 && delta != 0 && self.step(LEFT_SPAN, delta) {
            system::save_settings(&self.settings);
        }
        if pressed & (sc::DPAD_UP | sc::DPAD_DOWN | sc::DPAD_LEFT | sc::DPAD_RIGHT | sc::A) != 0 {
            self.dirty = true;
        }
    }

    /// Change setting i by delta steps; true if it changed.
    fn step(&mut self, i: usize, delta: i32) -> bool {
        let s = &SETTINGS[i];
        let value = (self.settings[i] + delta * s.step).clamp(s.min, s.max);
        let changed = value != self.settings[i];
        self.settings[i] = value;
        changed
    }

    /// The size and position mode: D-pad ← → width, ↑ ↓ height (repeating
    /// while held), left stick moves, Y back to the default, A or B back to
    /// the settings. Saved when the mode is left.
    fn handle_adjust(&mut self, st: &sc::State, pressed: u32) {
        let now = Instant::now();
        if pressed & (sc::A | sc::B) != 0 {
            self.end_adjust();
            self.dirty = true;
            return;
        }
        if pressed & sc::Y != 0 {
            for i in [WIDTH, HEIGHT] {
                self.settings[i] = SETTINGS[i].default;
            }
            self.pos = to_fraction(DEFAULT_POSITION);
            self.dirty = true;
        }

        let mut act = 0;
        for d in [sc::DPAD_LEFT, sc::DPAD_RIGHT, sc::DPAD_UP, sc::DPAD_DOWN] {
            if pressed & d != 0 {
                act = d;
                self.repeat = Some((d, now + REPEAT_AFTER));
            }
        }
        if act == 0 {
            if let Some((d, at)) = self.repeat {
                if st.buttons & d == 0 {
                    self.repeat = None;
                } else if now >= at {
                    act = d;
                    self.repeat = Some((d, now + REPEAT_EVERY));
                }
            }
        }
        let (i, delta) = match act {
            sc::DPAD_LEFT => (WIDTH, -1),
            sc::DPAD_RIGHT => (WIDTH, 1),
            sc::DPAD_UP => (HEIGHT, 1),
            sc::DPAD_DOWN => (HEIGHT, -1),
            _ => (WIDTH, 0),
        };
        let before = self.geometry();
        let mut changed = delta != 0 && self.step(i, delta);
        // Past what the screen allows the keyboard no longer grows; keep the
        // number where it stopped.
        let after = self.geometry();
        if changed && delta > 0 && (after.pw, after.side) == (before.pw, before.side) {
            self.step(i, -1);
            changed = false;
        }
        if changed {
            self.keep_on_screen();
            self.dirty = true;
        }

        // Left stick: move at a speed that grows with the tilt.
        let dt = self.last_report.map_or(0.0, |t| (now - t).as_secs_f64().min(0.05));
        self.last_report = Some(now);
        let (x, y) = (st.lx as f64 / 32767.0, st.ly as f64 / 32767.0);
        let m = x.hypot(y);
        if (m > MOVE_DEAD) != self.moving {
            // outline while moving, the whole keyboard once let go
            self.moving = m > MOVE_DEAD;
            self.dirty = true;
        }
        if m > MOVE_DEAD && dt > 0.0 {
            let speed = (m.min(1.0) - MOVE_DEAD) / (1.0 - MOVE_DEAD) * MOVE_SPEED * dt / m;
            let (w, h) = (self.canvas.width() as f64, self.canvas.height() as f64);
            self.pos.0 += x * speed * h / w; // same speed across as down
            self.pos.1 -= y * speed; // stick Y grows upwards
            self.keep_on_screen();
            self.dirty = true;
        }
    }

    /// Keep pos where the keyboard is actually drawn (it is kept on the screen).
    fn keep_on_screen(&mut self) {
        let g = self.geometry();
        let (w, h) = (self.canvas.width() as f64, self.canvas.height() as f64);
        self.pos = (((g.px + g.pw / 2.0) as f64 / w), ((g.py + g.ph / 2.0) as f64 / h));
    }

    /// Leave the size and position mode, saving the size (for all games)
    /// and the position (for this game).
    fn end_adjust(&mut self) {
        if !self.adjusting {
            return;
        }
        self.adjusting = false;
        self.moving = false;
        self.repeat = None;
        system::save_settings(&self.settings);
        let place = ((self.pos.0 * 1000.0).round().clamp(0.0, 1000.0) as i32,
                     (self.pos.1 * 1000.0).round().clamp(0.0, 1000.0) as i32);
        self.positions.retain(|(g, _)| *g != self.game);
        if place != DEFAULT_POSITION {
            self.positions.push((self.game.clone(), place));
        }
        system::save_positions(&self.positions);
    }

    /// Take the position saved for the game running now.
    fn place_for_game(&mut self) {
        self.game = system::current_game().unwrap_or_else(|| NO_GAME.to_string());
        let place = self.positions.iter().find(|(g, _)| *g == self.game)
            .map_or(DEFAULT_POSITION, |(_, p)| *p);
        self.pos = to_fraction(place);
        if self.debug {
            println!("game {}: position {place:?}", self.game);
        }
    }

    fn geometry(&self) -> Geometry {
        Geometry::new(self.canvas.width(), self.canvas.height(), &self.settings, self.pos)
    }

    fn key_at(&self, r: usize, c: usize) -> &'static Key {
        &keys::keypad(self.gesture_mode)[r][c]
    }

    fn row_chars(&self) -> [Option<&'static str>; 5] {
        self.key_at(self.key.0, self.key.1).chars
    }

    /// The current row as the right hand would type it now.
    fn shown_chars(&self) -> Vec<Option<String>> {
        self.row_chars().iter().map(|c| c.map(|c| {
            if self.gesture_shift { keys::shifted(c, self.gesture_mode) } else { c.to_string() }
        })).collect()
    }

    /// Type the entry in column col of the row (0 あ, 1 い, 2 う, 3 え, 4 お).
    fn choose(&mut self, col: usize) {
        let Some(entry) = self.row_chars()[col] else { return };
        let entry = if self.gesture_shift { keys::shifted(entry, self.gesture_mode) } else { entry.to_string() };
        self.haptic(Side::Right, Haptic::Click);
        if keys::is_action(&entry) {
            self.modify_last(Some(&entry));
        } else {
            self.type_text(&entry);
        }
    }

    // -- text and conversion
    //
    // Finished text goes straight to the game as soon as it is typed; while
    // Mozc has a preedit (self.conv) it is shown only on the keyboard.

    fn composing(&self) -> bool {
        self.conv.is_some()
    }

    fn converting(&self) -> bool {
        self.conv.as_ref().is_some_and(|c| c.converting())
    }

    /// Type text into the game (ENTER / BACKSPACE become key presses).
    fn commit(&mut self, text: &str) {
        let Some(last) = text.chars().last() else { return };
        if system::send_text(text) {
            self.message.clear();
            let last = last.to_string();
            self.last_char = (last != keys::ENTER && last != keys::BACKSPACE).then_some(last);
        } else {
            self.message = "送信先が見つかりません（split-flick 付きで起動したゲームが必要です）".into();
        }
        self.dirty = true;
    }

    fn apply(&mut self, state: mozc::State) {
        let result = state.result.clone();
        self.next_focus = None;
        self.next = (!state.composing() && !state.candidates.is_empty()).then(|| state.clone());
        self.conv = state.composing().then_some(state);
        if let Some(r) = result {
            self.commit(&r);
        }
        self.dirty = true;
    }

    fn mozc_failed(&mut self, e: &dyn std::fmt::Display) {
        eprintln!("Mozc failed: {e}");
        if let Some(conv) = self.conv.take() {
            self.commit(&conv.preedit());
        }
        self.mozc = None;
        self.message = "Mozc が使えなくなりました（以降は変換なし）".into();
        self.dirty = true;
    }

    fn mozc_send(&mut self, keys: &[&str]) {
        let Some(m) = self.mozc.as_mut() else { return };
        match m.send(keys) {
            Ok(st) => self.apply(st),
            Err(e) => self.mozc_failed(&e),
        }
    }

    fn commit_conversion(&mut self) {
        if self.composing() {
            self.mozc_send(&["enter"]);
        }
    }

    /// Whether ch goes into Mozc's preedit (hiragana by romaji, katakana as is).
    fn is_kana(ch: &str) -> bool {
        mozc::romaji(ch).is_some() || keys::is_katakana(ch)
    }

    /// Put a kana into the preedit: hiragana as romaji keys, katakana (which
    /// the romaji table cannot type) as it is.
    fn mozc_kana(m: &mut Mozc, ch: &str) -> mozc::Result<mozc::State> {
        if mozc::romaji(ch).is_some() {
            m.type_kana(ch)?.ok_or_else(|| "no romaji".into())
        } else {
            m.type_text(ch)
        }
    }

    fn type_text(&mut self, ch: &str) {
        if self.gesture_mode == Mode::Kana && Self::is_kana(ch) {
            if let Some(m) = self.mozc.as_mut() {
                match Self::mozc_kana(m, ch) {
                    Ok(st) => self.apply(st),
                    Err(e) => {
                        self.mozc_failed(&e);
                        self.commit(ch);
                    }
                }
                return;
            }
        }
        self.commit_conversion();
        self.forget_next();
        self.commit(ch);
    }

    /// R2: commit the conversion or the next word chosen, or press Enter in
    /// the game.
    fn enter(&mut self) {
        if self.composing() {
            self.mozc_send(&["enter"]);
        } else if let (Some(next), Some(i)) = (&self.next, self.next_focus) {
            let id = next.ids[i];
            let Some(m) = self.mozc.as_mut() else { return };
            match m.submit(id) {
                Ok(st) => self.apply(st),
                Err(e) => self.mozc_failed(&e),
            }
        } else {
            self.forget_next();
            self.commit(keys::ENTER);
        }
    }

    /// The next words are offered only until something else is typed.
    fn forget_next(&mut self) {
        if self.next.take().is_some() {
            self.next_focus = None;
            self.dirty = true;
        }
    }

    fn space(&mut self) {
        if self.composing() {
            self.mozc_send(&["space"]); // convert / next candidate
        } else {
            self.forget_next();
            self.type_text(" ");
        }
    }

    fn backspace(&mut self) {
        if self.composing() {
            self.mozc_send(&["backspace"]); // or cancel the conversion
        } else {
            self.forget_next();
            self.commit(keys::BACKSPACE);
        }
    }

    /// ゛ ゜ 小 / a/A on the last character; None cycles (X).
    fn modify_last(&mut self, how: Option<&str>) {
        let change = |ch: &str| -> String {
            // Katakana are changed as their hiragana.
            let kata = keys::is_katakana(ch);
            let ch = keys::hiragana(ch);
            let c = ch.chars().next().unwrap_or(' ');
            let new = match how {
                None => keys::next_in_cycle(c).map(String::from).unwrap_or_else(|| keys::swapcase(&ch)),
                Some(CASE) => keys::swapcase(&ch),
                Some(h) => keys::modify(c, h).to_string(),
            };
            if kata { keys::katakana(&new) } else { new }
        };

        if let Some(conv) = &self.conv {
            let pre = conv.preedit();
            let Some(last) = pre.chars().last().map(String::from) else { return };
            if conv.converting() || conv.cursor != pre.chars().count() {
                return;
            }
            let new = change(&last);
            if new != last && Self::is_kana(&new) {
                let Some(m) = self.mozc.as_mut() else { return };
                let r = m.send(&["backspace"]).and_then(|_| Self::mozc_kana(m, &new));
                match r {
                    Ok(st) => self.apply(st),
                    Err(e) => self.mozc_failed(&e),
                }
            }
        } else if let Some(last) = self.last_char.clone() {
            // Replace the character we last typed into the game.
            let new = change(&last);
            if new != last {
                self.forget_next();
                self.commit(&format!("{}{new}", keys::BACKSPACE));
            }
        }
    }

    pub fn show(&mut self) {
        self.place_for_game();
        self.visible = true;
        self.message.clear();
        self.grabber.grab();
        if system::reads_steam_input(&self.game) {
            eprintln!("game {}: reads the controller through Steam Input; using the layout that binds nothing", self.game);
            self.steam_input.block(&self.game);
        }
        self.dirty = true;
        self.overlay_at = Some(Instant::now() + SHOW_DELAY);
    }

    pub fn hide(&mut self) {
        self.end_adjust();
        self.visible = false;
        self.settings_open = false;
        self.overlay_at = None;
        self.grabber.release();
        self.steam_input.release();
        self.forget_next();
        self.win.set_overlay(false);
        self.dirty = true;
    }

    /// For checking the drawing: move and resize the keyboard as the stick
    /// and the D-pad would, then count the window's rows that still hold
    /// pixels outside the keyboard.
    pub fn self_test(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        self.open_screen("adjust");
        self.redraw()?;
        // down and right, then back up and left, outline and whole keyboard
        // in turn
        let steps: Vec<(f64, f64, i32, i32)> = (0..240).map(|i| {
            let t = if i < 120 { i as f64 / 119.0 } else { (239 - i) as f64 / 119.0 };
            (0.3 + 0.4 * t, 0.2 + 0.6 * t, 150 - (i as i32 % 25) * 5, 130 - (i as i32 % 13) * 5)
        }).collect();
        for (i, (x, y, w, h)) in steps.into_iter().enumerate() {
            self.moving = (i / 40) % 2 == 0;
            self.pos = (x, y);
            self.settings[WIDTH] = w.clamp(30, 150);
            self.settings[HEIGHT] = h.clamp(70, 130);
            self.keep_on_screen();
            self.redraw()?;
        }
        // the thumbs on both pads, the settings closed and opened
        self.moving = false;
        for i in 0..120 {
            let t = i as f64 / 119.0;
            self.touch = (i % 30 != 29).then_some((t, 1.0 - t));
            self.flick_start = (i % 10 < 7).then_some((0.5, 0.5));
            self.flick_now = self.flick_start.map(|_| (t, (t * 7.0).fract()));
            if i % 40 == 0 {
                self.adjusting = false;
                self.settings_open = !self.settings_open;
            }
            self.redraw()?;
        }
        // What the window holds must be what drawing the last frame afresh
        // gives.
        let data = self.win.read_back()?;
        let (w, h) = self.canvas.size();
        let full = Rect::new(0, 0, w, h);
        let cmds = self.shown.clone().unwrap_or_default();
        let canvas = self.canvas.raster(&cmds, &full).to_vec();
        self.canvas.free_scratch();
        // Drawn in parts, anti-aliased edges cut by a part come out a shade
        // different (tiny-skia); left-over or missing pixels differ by more.
        let (mut wrong, mut shade, mut stale) = (0, 0, 0);
        for (i, (d, c)) in data.chunks_exact(4).zip(canvas.chunks_exact(4)).enumerate() {
            let expect = [c[2], c[1], c[0], c[3]];
            let diff = d.iter().zip(expect).map(|(a, b)| a.abs_diff(b)).max().unwrap_or(0);
            if (d[3] == 0) != (expect[3] == 0) {
                stale += 1; // there where nothing should be, or the other way round
            }
            if diff > 24 {
                if wrong < 12 {
                    println!("  ({}, {}): window {d:?}, fresh {expect:?}", i as u32 % w, i as u32 / w);
                }
                wrong += 1;
            } else if diff > 1 {
                shade += 1;
            }
        }
        println!("{} calls on the screen; pixels left over or missing: {stale}; off by more than 24: {wrong}; \
                  a shade off: {shade}", cmds.len());
        Ok(())
    }

    /// For checking the drawing (and the README's picture): type kana as the
    /// right pad would, a space standing for Y (convert / next candidate).
    pub fn type_for_check(&mut self, text: &str) {
        for ch in text.chars() {
            if ch == ' ' && self.composing() {
                self.space();
            } else {
                self.type_text(ch.encode_utf8(&mut [0; 4]));
            }
        }
        self.dirty = true;
    }

    /// For measuring: move the keyboard across the screen for n frames as the
    /// left stick would in the size and position mode, and report the time
    /// and this process's CPU time.
    pub fn bench(&mut self, n: usize) -> Result<(), Box<dyn std::error::Error>> {
        self.open_screen("adjust");
        self.redraw()?;
        let cpu = || {
            let mut r: libc::rusage = unsafe { std::mem::zeroed() };
            unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut r) };
            let t = |v: libc::timeval| v.tv_sec as f64 + v.tv_usec as f64 / 1e6;
            (t(r.ru_utime), t(r.ru_stime))
        };
        // SPLIT_FLICK_BENCH_MODE: move (the whole keyboard moved), outline (as
        // while the stick moves it) or touch (a thumb sliding on the left pad)
        let mode = std::env::var("SPLIT_FLICK_BENCH_MODE").unwrap_or_else(|_| "touch".into());
        self.moving = mode == "outline";
        if mode == "touch" {
            self.open_screen("keyboard");
            self.redraw()?;
        }
        let (u0, s0) = cpu();
        let start = Instant::now();
        for i in 0..n {
            let t = (i as f64 / 60.0).sin() * 0.5 + 0.5;
            if mode == "touch" {
                self.touch = Some((t, 1.0 - t));
            } else {
                self.pos = (0.3 + 0.4 * t, 0.2 + 0.6 * t); // up and down
                self.keep_on_screen();
            }
            self.redraw()?;
        }
        let wall = start.elapsed().as_secs_f64();
        let (u1, s1) = cpu();
        println!("{n} frames, {mode} on {}x{}, {}: {:.2} ms/frame; keyboard CPU user {:.2} s sys {:.2} s",
                 self.canvas.size().0, self.canvas.size().1,
                 if self.win.uses_shm() { "MIT-SHM" } else { "PutImage" },
                 wall * 1000.0 / n as f64, u1 - u0, s1 - s0);
        Ok(())
    }

    /// For checking the drawing: open on the settings or the size and
    /// position screen.
    pub fn open_screen(&mut self, screen: &str) {
        self.settings_open = matches!(screen, "settings" | "adjust");
        self.adjusting = screen == "adjust";
        self.dirty = true;
    }

    /// Show the overlay once its time has come.
    pub fn tick(&mut self, now: Instant) {
        if self.overlay_at.is_some_and(|t| t <= now) {
            self.overlay_at = None;
            if self.visible {
                self.win.set_overlay(true);
            }
        }
    }

    /// The window was exposed: everything has to be sent again.
    pub fn exposed(&mut self) {
        self.shown = None;
        self.dirty = true;
    }

    // -- drawing

    /// Draw and send the frame to the window: only the rows the keyboard is
    /// on now or was on last time.
    pub fn redraw(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        let (sw, sh) = self.canvas.size();
        let g = self.geometry();
        self.dirty = false;
        self.last_redraw = Instant::now();
        // Record this frame: the whole keyboard, or only its outline while
        // the stick moves it.
        self.canvas.cmds.clear();
        if self.visible {
            if self.moving {
                let (u, px, py, pw, ph) = (g.u, g.px, g.py, g.pw, g.ph);
                self.canvas.stroke_rect(px + u, py + u, pw - 2.0 * u, ph - 2.0 * u, 13.0 * u, 3.0 * u, BLUE);
            } else {
                self.draw(&g);
            }
        }
        let cmds = std::mem::take(&mut self.canvas.cmds);
        // Only what differs from the frame on the screen is drawn again:
        // where a call went away or a new one comes. With nothing known on
        // the screen, the server clears the window and only the calls are
        // drawn: sending the whole screen would need buffers that size.
        let mut parts: Vec<Rect> = match &self.shown {
            None => {
                self.win.clear()?;
                cmds.iter().flat_map(|c| c.bounds(sw, sh)).collect()
            }
            Some(old) => {
                let mut matched = vec![false; old.len()];
                let mut parts = Vec::new();
                for c in &cmds {
                    match old.iter().enumerate().position(|(i, o)| !matched[i] && o == c) {
                        Some(i) => matched[i] = true,
                        None => parts.extend(c.bounds(sw, sh)),
                    }
                }
                for (o, _) in old.iter().zip(&matched).filter(|(_, m)| !**m) {
                    parts.extend(o.bounds(sw, sh));
                }
                parts
            }
        };
        // When much changed (the keyboard moved or grew), one part around it
        // all is cheaper than many: each part draws every call touching it.
        if parts.len() > 12 {
            let x0 = parts.iter().map(|r| r.x).min().unwrap_or(0);
            let y0 = parts.iter().map(|r| r.y).min().unwrap_or(0);
            let x1 = parts.iter().map(|r| r.x + r.w).max().unwrap_or(0);
            let y1 = parts.iter().map(|r| r.y + r.h).max().unwrap_or(0);
            parts = vec![Rect::new(x0, y0, x1 - x0, y1 - y0)];
        }
        // A part within another is drawn once.
        parts.sort_by_key(|r| std::cmp::Reverse(r.w as u64 * r.h as u64));
        let mut kept: Vec<Rect> = Vec::new();
        for r in parts {
            if !kept.iter().any(|k| k.contains(&r)) {
                kept.push(r);
            }
        }
        // Each part goes in bands of about BAND_BYTES, drawn and sent one
        // after another in the same scratch pixels and shared segment, so
        // that neither grows with the size of the keyboard or the screen.
        for r in &kept {
            let rows = (BAND_BYTES / (r.w as usize * 4)).max(1) as u32;
            let mut y = r.y;
            while y < r.y + r.h {
                let band = Rect::new(r.x, y, r.w, rows.min(r.y + r.h - y));
                let pixels = self.canvas.raster(&cmds, &band);
                self.win.put(pixels, &band)?;
                y += band.h;
            }
        }
        self.win.flush();
        // For checking the drawing: the frame as "WIDTH HEIGHT\n" and RGBA.
        if let Some(path) = std::env::var_os("SPLIT_FLICK_DUMP") {
            let mut out = format!("{sw} {sh}\n").into_bytes();
            out.extend_from_slice(self.canvas.raster(&cmds, &Rect::new(0, 0, sw, sh)));
            self.canvas.free_scratch();
            let _ = std::fs::write(path, out);
        }
        self.shown = Some(cmds);
        Ok(())
    }

    /// Draw the keyboard: the left trackpad with the keypad, the text with
    /// candidates, the right trackpad with the flick cross. Both pads are
    /// drawn as squares of the same size, and the keypad covers the middle of
    /// the left one ("left_span"), as the thumb does on the trackpad.
    fn draw(&mut self, g: &Geometry) {
        let Geometry { u, side, pad, pw, ph, px, py } = *g;
        let c = &mut self.canvas;
        c.rect(px, py, pw, ph, 14.0 * u, [0.08, 0.09, 0.11, 0.88]);
        if self.adjusting {
            c.stroke_rect(px + u, py + u, pw - 2.0 * u, ph - 2.0 * u, 13.0 * u, 3.0 * u, BLUE);
        }
        let (lx, ly) = (px + pad, py + pad); // left trackpad
        let rx = px + pw - pad - side; // right trackpad
        for x in [lx, rx] {
            pad_surface(c, x, ly, side, u);
        }

        // left: keypad over the middle of the trackpad
        let kw = side * self.settings[LEFT_SPAN] as f32 / 100.0;
        let (gx, gy) = (lx + (side - kw) / 2.0, ly + (side - kw) / 2.0);
        let (cw, ch) = (kw / PAD_COLS as f32, kw / PAD_ROWS as f32);
        let pad_keys = keys::keypad(self.gesture_mode);
        for (r, row) in pad_keys.iter().enumerate() {
            for (col, k) in row.iter().enumerate() {
                let (x, y) = (gx + col as f32 * cw, gy + r as f32 * ch);
                let current = (r, col) == self.key;
                c.rect(x + 0.04 * cw, y + 0.04 * ch, 0.92 * cw, 0.92 * ch, 0.15 * ch,
                       if current { BLUE } else { faint(0.10) });
                let lab = if self.gesture_shift && k.label != CASE {
                    keys::shifted(k.label, self.gesture_mode)
                } else {
                    k.label.to_string()
                };
                let n = lab.chars().count();
                let size = if n == 1 { 0.58 } else if n <= 3 { 0.42 } else { 0.34 };
                c.label(&lab, x + cw / 2.0, y + ch / 2.0, size * ch, WHITE, Anchor::Centre);
            }
        }
        if let Some((tx, ty)) = self.touch {
            dot(c, gx + tx as f32 * kw, gy + ty as f32 * kw, u);
        }

        // right: flick cross (a third of the trackpad per cell)
        let cell = side / 3.0;
        let (cx, cy) = (rx + side / 2.0, ly + side / 2.0);
        let chars = self.shown_chars();
        let chars: Vec<&str> = chars.iter().map(|c| keys::shown(c.as_deref())).collect();
        let pending = self.flick_start.map(|s| keys::flick_direction(s, self.flick_now.unwrap_or(s)));
        draw_flick(&mut self.canvas, &chars, pending, cx, cy, cell);
        if let Some((fx, fy)) = self.flick_now {
            dot(&mut self.canvas, rx + fx as f32 * side, ly + fy as f32 * side, u);
        }

        // middle: text being converted and candidates, or the settings
        let mx0 = lx + side + 20.0 * u;
        let mw = (rx - 20.0 * u) - mx0;
        if self.adjusting {
            self.draw_adjust(mx0, py + pad, mw, side, u);
            return;
        }
        if self.settings_open {
            self.draw_settings(mx0, py + pad, mw, side, u);
            return;
        }
        let c = &mut self.canvas;
        let ty = py + pad + 23.0 * u;
        c.rect(mx0, py + pad, mw, 46.0 * u, 8.0 * u, faint(0.08));
        let mut x = mx0 + 12.0 * u;
        if let Some(conv) = &self.conv {
            for (seg, hl) in &conv.segments {
                let x0 = x;
                if *hl {
                    let w = c.label_width(seg, 24.0 * u);
                    c.rect(x0 - 2.0 * u, ty - 16.0 * u, w + 4.0 * u, 32.0 * u, 4.0 * u, BLUE);
                }
                x = c.label(seg, x0, ty, 24.0 * u, WHITE, Anchor::West);
                c.rect(x0, ty + 15.0 * u, x - x0, 2.0 * u, 0.0, faint(0.8));
            }
            c.label("▏", x, ty, 24.0 * u, WHITE, Anchor::West);
        }
        let shown = match (&self.conv, &self.next) {
            (Some(conv), _) if !conv.candidates.is_empty() => Some((conv.candidates.clone(), conv.focused)),
            (None, Some(next)) => Some((next.candidates.clone(), self.next_focus)),
            _ => None,
        };
        if let Some((cands, focus)) = shown {
            self.draw_candidates(&cands, focus, mx0, py + pad + 72.0 * u, mw, u);
        } else if !self.message.is_empty() {
            let msg = self.message.clone();
            self.canvas.label(&msg, mx0 + mw / 2.0, py + pad + 72.0 * u, 14.0 * u,
                              [1.0, 0.6, 0.5, 1.0], Anchor::Centre);
        }
    }

    /// A panel of lines (label, value) in the middle column, with a title
    /// and a hint at the bottom; text shrinks with a narrow column.
    fn draw_panel(&mut self, x: f32, y: f32, width: f32, height: f32, u: f32,
                  title: &str, lines: &[(&str, String)], selected: Option<usize>, hint: &str) {
        // Everything shrinks with a column narrower or lower than the default.
        let k = (width / (440.0 * u)).min(height / (280.0 * u)).clamp(0.5, 1.0) * u;
        let c = &mut self.canvas;
        c.rect(x, y, width, height, 10.0 * u, faint(0.08));
        c.label(title, x + 16.0 * k, y + 26.0 * k, 20.0 * k, WHITE, Anchor::West);
        let row_h = 52.0 * k;
        for (i, (label, value)) in lines.iter().enumerate() {
            let ry = y + 64.0 * k + i as f32 * row_h;
            if selected == Some(i) {
                c.rect(x + 8.0 * k, ry, width - 16.0 * k, row_h - 8.0 * k, 8.0 * k, BLUE);
            }
            let cy = ry + (row_h - 8.0 * k) / 2.0;
            c.label(label, x + 20.0 * k, cy, 17.0 * k, WHITE, Anchor::West);
            let w = c.label_width(value, 17.0 * k);
            c.label(value, x + width - 20.0 * k - w, cy, 17.0 * k, WHITE, Anchor::West);
        }
        c.label(hint, x + width / 2.0, y + height - 20.0 * k, 13.0 * k, faint(0.6), Anchor::Centre);
    }

    fn draw_settings(&mut self, x: f32, y: f32, width: f32, height: f32, u: f32) {
        let s = &SETTINGS[LEFT_SPAN];
        let v = self.settings[LEFT_SPAN];
        let lines = [
            (SETTING_ITEMS[0], "A で調整".to_string()),
            (SETTING_ITEMS[1], format!("{}{v}%{}", if v > s.min { "◀ " } else { "   " },
                                       if v < s.max { " ▶" } else { "   " })),
        ];
        self.draw_panel(x, y, width, height, u, "設定", &lines, Some(self.settings_item),
                        "十字キー ↑↓ 選ぶ　←→ 変える　A 決定　☰ / B 閉じる");
    }

    fn draw_adjust(&mut self, x: f32, y: f32, width: f32, height: f32, u: f32) {
        let (w, h) = (self.settings[WIDTH], self.settings[HEIGHT]);
        let lines = [
            ("横幅（十字キー ←→）", format!("{w}%")),
            ("高さ（十字キー ↑↓）", format!("{h}%")),
            ("位置（このゲームだけ）", "左スティック".to_string()),
        ];
        self.draw_panel(x, y, width, height, u, "大きさと位置", &lines, None,
                        "Y 元に戻す　A / B 戻る");
    }

    /// One row of candidates around the focused one.
    fn draw_candidates(&mut self, cands: &[String], focus: Option<usize>, mut x: f32, y: f32,
                       mut width: f32, u: f32) {
        let start = focus.map_or(0, |f| f.saturating_sub(3).min(cands.len().saturating_sub(9)));
        let c = &mut self.canvas;
        for (i, text) in cands.iter().enumerate().skip(start).take(9) {
            let w = c.label_width(text, 18.0 * u) + 14.0 * u;
            if w > width && i > start {
                break;
            }
            if Some(i) == focus {
                c.rect(x, y - 14.0 * u, w, 28.0 * u, 6.0 * u, BLUE);
            }
            c.label(text, x + 7.0 * u, y, 18.0 * u, WHITE, Anchor::West);
            x += w + 6.0 * u;
            width -= w + 6.0 * u;
        }
    }
}

/// Phone-style cross: centre あ, ← い ↑ う → え ↓ お.
fn draw_flick(c: &mut Canvas, chars: &[&str], pending: Option<Dir>, cx: f32, cy: f32, cell: f32) {
    let spots = [(Dir::C, 0.0, 0.0, 0), (Dir::W, -1.0, 0.0, 1), (Dir::N, 0.0, -1.0, 2),
                 (Dir::E, 1.0, 0.0, 3), (Dir::S, 0.0, 1.0, 4)];
    for (d, dx, dy, col) in spots {
        let (x, y) = (cx + dx * cell, cy + dy * cell);
        c.rect(x - 0.45 * cell, y - 0.45 * cell, 0.9 * cell, 0.9 * cell, 0.13 * cell,
               if pending == Some(d) { BLUE } else { faint(0.10) });
        c.label(chars[col], x, y, 0.44 * cell, WHITE, Anchor::Centre);
    }
}

/// A trackpad: a faint square with an outline.
fn pad_surface(c: &mut Canvas, x: f32, y: f32, side: f32, u: f32) {
    c.rect(x, y, side, side, 18.0 * u, faint(0.03));
    c.stroke_rect(x + u, y + u, side - 2.0 * u, side - 2.0 * u, 17.0 * u, 2.0 * u, faint(0.22));
}

/// Where a thumb is on a trackpad.
fn dot(c: &mut Canvas, x: f32, y: f32, u: f32) {
    c.circle(x, y, 6.0 * u, [1.0, 0.85, 0.3, 0.95]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn geometry(width: i32, height: i32, pos: (i32, i32)) -> Geometry {
        Geometry::new(1280.0, 800.0, &[width, height, 50], to_fraction(pos))
    }

    #[test]
    fn default_layout_is_unchanged() {
        // As before the setting: 1200 x 312 px, 24 px above the bottom.
        let g = geometry(100, 100, DEFAULT_POSITION);
        assert_eq!((g.side, g.pw, g.ph, g.px), (280.0, 1200.0, 312.0, 40.0));
        assert!((g.py - 464.0).abs() < 0.01);
    }

    #[test]
    fn kept_on_screen() {
        let g = geometry(150, 130, (1000, 0));
        assert!(g.px + g.pw <= 1280.0 && g.px >= 0.0 && g.py == 0.0);
        let g = geometry(30, 70, (0, 1000));
        assert_eq!((g.px, g.py + g.ph), (0.0, 800.0));
        assert!(g.pw < 800.0);
    }
}
