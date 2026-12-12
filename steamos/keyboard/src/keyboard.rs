//! The keyboard: controller input, text and conversion, and drawing.

use std::os::unix::io::RawFd;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::controller::{self as sc, Haptic, Reader, Side};
use crate::keys::{self, Dir, Key, Mode, Point, CASE, EMPTY_SECTOR, HEX_SECTORS, PAD_COLS, PAD_ROWS};
use crate::mozc::{self, Mozc};
use crate::render::{Anchor, Canvas, Rgba};
use crate::system::{self, Grabber, LEFT_SPAN, SETTINGS, SIZE};
use crate::x11::Window;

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

const BLUE: Rgba = [0.35, 0.55, 1.0, 0.9];
const WHITE: Rgba = [1.0, 1.0, 1.0, 1.0];

fn faint(a: f32) -> Rgba {
    [1.0, 1.0, 1.0, a]
}

fn dist(a: Point, b: Point) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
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
    settings: [i32; 2],
    settings_open: bool,
    settings_item: usize,
    l2_down: bool,
    r2_down: bool,
    /// keypad (row, col); starts on あ
    key: (usize, usize),
    /// while the left trackpad is touched
    touch: Option<Point>,
    /// right trackpad: where the thumb came down, and where it is
    flick_start: Option<Point>,
    flick_now: Option<Point>,
    sector: Option<usize>,
    prev_buttons: u32,
    conv: Option<mozc::State>,
    left_stick: Dir,
    /// hidraw node the last input came from; haptics go back there
    device: Option<RawFd>,

    /// the window needs drawing
    pub dirty: bool,
    /// when to show the overlay (after a frame was drawn)
    pub overlay_at: Option<Instant>,
    /// rows from here down were drawn last time
    drawn_top: u32,
}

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
        Ok(Keyboard {
            win, canvas, reader, grabber: Grabber::default(), mozc, debug,
            last_char: None, message: String::new(), visible: false,
            mode: Mode::Kana, gesture_mode: Mode::Kana, gesture_shift: false,
            settings: system::load_settings(), settings_open: false, settings_item: 0,
            l2_down: false, r2_down: false, key: (0, 0), touch: None,
            flick_start: None, flick_now: None, sector: None, prev_buttons: 0,
            conv: None, left_stick: Dir::C, device: None,
            dirty: true, overlay_at: None, drawn_top: 0,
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

        if pressed & RIGHT_SMALL != 0 || (self.settings_open && pressed & sc::B != 0) {
            self.settings_open = !self.settings_open;
            // A right-hand gesture in progress is dropped, not typed.
            self.flick_start = None;
            self.flick_now = None;
            self.sector = None;
            self.dirty = true;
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
        if self.flick_start.is_some() || self.sector.is_some() {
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

        let sector = keys::hex_sector(st.rx, st.ry);
        if sector != self.sector {
            if let (None, Some(prev)) = (sector, self.sector) {
                if prev != EMPTY_SECTOR {
                    // back to centre: type the character it was pushed to
                    self.choose(prev);
                }
            }
            self.sector = sector;
            changed = true;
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

    /// D-pad ↑ ↓ chooses a setting, ← → changes it (saved at once).
    fn handle_settings(&mut self, pressed: u32) {
        let n = SETTINGS.len();
        if pressed & sc::DPAD_UP != 0 {
            self.settings_item = (self.settings_item + n - 1) % n;
        }
        if pressed & sc::DPAD_DOWN != 0 {
            self.settings_item = (self.settings_item + 1) % n;
        }
        let delta = (pressed & sc::DPAD_RIGHT != 0) as i32 - (pressed & sc::DPAD_LEFT != 0) as i32;
        if delta != 0 {
            let s = &SETTINGS[self.settings_item];
            let v = &mut self.settings[self.settings_item];
            let value = (*v + delta * s.step).clamp(s.min, s.max);
            if value != *v {
                *v = value;
                system::save_settings(&self.settings);
            }
        }
        if pressed & (sc::DPAD_UP | sc::DPAD_DOWN | sc::DPAD_LEFT | sc::DPAD_RIGHT) != 0 {
            self.dirty = true;
        }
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

    fn choose(&mut self, sector: usize) {
        let Some(entry) = self.row_chars()[sector] else { return };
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
        self.commit(ch);
    }

    /// R2: commit the conversion, or press Enter in the game.
    fn enter(&mut self) {
        if self.composing() {
            self.mozc_send(&["enter"]);
        } else {
            self.commit(keys::ENTER);
        }
    }

    fn space(&mut self) {
        if self.composing() {
            self.mozc_send(&["space"]); // convert / next candidate
        } else {
            self.type_text(" ");
        }
    }

    fn backspace(&mut self) {
        if self.composing() {
            self.mozc_send(&["backspace"]); // or cancel the conversion
        } else {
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
                self.commit(&format!("{}{new}", keys::BACKSPACE));
            }
        }
    }

    pub fn show(&mut self) {
        self.visible = true;
        self.message.clear();
        self.grabber.grab();
        self.dirty = true;
        self.overlay_at = Some(Instant::now() + SHOW_DELAY);
    }

    pub fn hide(&mut self) {
        self.visible = false;
        self.settings_open = false;
        self.overlay_at = None;
        self.grabber.release();
        self.win.set_overlay(false);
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
        self.drawn_top = 0;
        self.dirty = true;
    }

    // -- drawing

    /// Draw and send the frame to the window.
    pub fn redraw(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        let h = self.canvas.pixmap.height();
        let top = if self.visible { self.draw() } else { self.canvas.clear_from(0); h };
        let from = top.min(self.drawn_top);
        self.win.put(&self.canvas.pixmap, from)?;
        self.drawn_top = top;
        // For checking the drawing: the frame as "WIDTH HEIGHT\n" and RGBA.
        if let Some(path) = std::env::var_os("SPLIT_FLICK_DUMP") {
            let p = &self.canvas.pixmap;
            let mut out = format!("{} {}\n", p.width(), p.height()).into_bytes();
            out.extend_from_slice(p.data());
            let _ = std::fs::write(path, out);
        }
        self.dirty = false;
        Ok(())
    }

    /// Draw the keyboard; returns the first row drawn on.
    fn draw(&mut self) -> u32 {
        // Three columns: the left trackpad with the keypad, the text with
        // candidates, the right trackpad with the flick cross. Both pads are
        // drawn as squares of the same size, and the keypad covers the middle
        // of the left one ("left_span"), as the thumb does on the trackpad.
        let (width, height) = (self.canvas.width(), self.canvas.height());
        let u = height / 800.0; // layout unit: 1 px on a 1280x800 screen
        let scale = self.settings[SIZE] as f32 / 100.0;
        let pad = 16.0 * u;
        let pw = (width - 48.0 * u).min(1200.0 * u * scale);
        // a trackpad; never so large that the middle column or the game goes
        let side = (280.0 * u * scale).min((pw - 2.0 * pad - 40.0 * u - 240.0 * u) / 2.0).min(height * 0.55);
        let ph = side + 2.0 * pad;
        let (px, py) = ((width - pw) / 2.0, height - ph - 24.0 * u);
        let top = (py.floor().max(0.0)) as u32;
        let c = &mut self.canvas;
        c.clear_from(top.min(self.drawn_top));

        c.rect(px, py, pw, ph, 14.0 * u, [0.08, 0.09, 0.11, 0.88]);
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

        // right: flick cross (a third of the trackpad per cell), or the
        // hexagon while the right stick is used
        let cell = side / 3.0;
        let (cx, cy) = (rx + side / 2.0, ly + side / 2.0);
        let chars = self.shown_chars();
        let chars: Vec<&str> = chars.iter().map(|c| keys::shown(c.as_deref())).collect();
        if let Some(sector) = self.sector {
            draw_hexagon(&mut self.canvas, &chars, sector, cx, cy, cell * 0.9);
        } else {
            let pending = self.flick_start.map(|s| keys::flick_direction(s, self.flick_now.unwrap_or(s)));
            draw_flick(&mut self.canvas, &chars, pending, cx, cy, cell);
            if let Some((fx, fy)) = self.flick_now {
                dot(&mut self.canvas, rx + fx as f32 * side, ly + fy as f32 * side, u);
            }
        }

        // middle: text being converted and candidates, or the settings
        let mx0 = lx + side + 20.0 * u;
        let mw = (rx - 20.0 * u) - mx0;
        if self.settings_open {
            self.draw_settings(mx0, py + pad, mw, side, u);
            return top;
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
        if self.conv.as_ref().is_some_and(|c| !c.candidates.is_empty()) {
            self.draw_candidates(mx0, py + pad + 72.0 * u, mw, u);
        } else if !self.message.is_empty() {
            let msg = self.message.clone();
            self.canvas.label(&msg, mx0 + mw / 2.0, py + pad + 72.0 * u, 14.0 * u,
                              [1.0, 0.6, 0.5, 1.0], Anchor::Centre);
        }
        top
    }

    fn draw_settings(&mut self, x: f32, y: f32, width: f32, height: f32, u: f32) {
        let c = &mut self.canvas;
        c.rect(x, y, width, height, 10.0 * u, faint(0.08));
        c.label("設定", x + 16.0 * u, y + 26.0 * u, 20.0 * u, WHITE, Anchor::West);
        let row_h = 52.0 * u;
        for (i, s) in SETTINGS.iter().enumerate() {
            let ry = y + 64.0 * u + i as f32 * row_h;
            if i == self.settings_item {
                c.rect(x + 8.0 * u, ry, width - 16.0 * u, row_h - 8.0 * u, 8.0 * u, BLUE);
            }
            let cy = ry + (row_h - 8.0 * u) / 2.0;
            c.label(s.label, x + 20.0 * u, cy, 17.0 * u, WHITE, Anchor::West);
            let value = self.settings[i];
            let text = format!("{}{value}%{}", if value > s.min { "◀ " } else { "   " },
                               if value < s.max { " ▶" } else { "   " });
            let w = c.label_width(&text, 17.0 * u);
            c.label(&text, x + width - 20.0 * u - w, cy, 17.0 * u, WHITE, Anchor::West);
        }
        c.label("十字キー ↑↓ 選ぶ　←→ 変える　☰ / B 閉じる", x + width / 2.0,
                y + height - 20.0 * u, 13.0 * u, faint(0.6), Anchor::Centre);
    }

    /// One row of candidates around the focused one.
    fn draw_candidates(&mut self, mut x: f32, y: f32, mut width: f32, u: f32) {
        let Some(conv) = &self.conv else { return };
        let (cands, focus) = (&conv.candidates, conv.focused);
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

fn draw_hexagon(c: &mut Canvas, chars: &[&str], sector: usize, cx: f32, cy: f32, cell: f32) {
    let radius = 1.1 * cell;
    for i in 0..HEX_SECTORS {
        let a = (90.0 - 60.0 * i as f32).to_radians();
        let (x, y) = (cx + radius * a.cos(), cy - radius * a.sin());
        let empty = i == EMPTY_SECTOR;
        let fill = if i == sector && !empty { BLUE } else { faint(if empty { 0.04 } else { 0.10 }) };
        hexagon(c, x, y, cell * 0.52, fill);
        if !empty {
            c.label(chars[i], x, y, 0.44 * cell, WHITE, Anchor::Centre);
        }
    }
    hexagon(c, cx, cy, cell * 0.22, faint(0.18));
}

/// Pointy-top hexagon centred on (x, y).
fn hexagon(c: &mut Canvas, x: f32, y: f32, r: f32, rgba: Rgba) {
    let pts: Vec<(f32, f32)> = (0..6).map(|k| {
        let a = (90.0 + 60.0 * k as f32).to_radians();
        (x + r * a.cos(), y - r * a.sin())
    }).collect();
    c.polygon(&pts, rgba);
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
