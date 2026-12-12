//! The keyboard's window: a full-screen ARGB window that gamescope composites
//! over the game as an external overlay (like mangoapp).
//!
//! gamescope keeps showing an external overlay's last frame after it is
//! unmapped, so the window stays mapped and is shown or hidden by setting
//! GAMESCOPE_EXTERNAL_OVERLAY to 1 or 0; gamescope does not composite it at
//! all while the keyboard is closed.

use std::error::Error;
use std::os::unix::io::{AsRawFd, RawFd};

use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::xproto::{
    AtomEnum, ColormapAlloc, ConnectionExt as _, CreateGCAux, CreateWindowAux, EventMask,
    ImageFormat, PropMode, VisualClass, WindowClass,
};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

pub struct Window {
    conn: RustConnection,
    win: u32,
    gc: u32,
    pub width: u16,
    pub height: u16,
    overlay_atom: u32,
    buf: Vec<u8>,
}

impl Window {
    pub fn open(display: &str) -> Result<Window, Box<dyn Error>> {
        let (conn, screen_num) = x11rb::connect(Some(display))?;
        let screen = conn.setup().roots[screen_num].clone();
        let visual = screen.allowed_depths.iter()
            .filter(|d| d.depth == 32)
            .flat_map(|d| d.visuals.iter())
            .find(|v| v.class == VisualClass::TRUE_COLOR)
            .map(|v| v.visual_id)
            .ok_or("no 32-bit visual")?;
        let (width, height) = (screen.width_in_pixels, screen.height_in_pixels);

        let colormap = conn.generate_id()?;
        conn.create_colormap(ColormapAlloc::NONE, colormap, screen.root, visual)?;
        let win = conn.generate_id()?;
        conn.create_window(
            32, win, screen.root, 0, 0, width, height, 0, WindowClass::INPUT_OUTPUT, visual,
            &CreateWindowAux::new().background_pixel(0).border_pixel(0).colormap(colormap)
                .event_mask(EventMask::EXPOSURE),
        )?;
        let gc = conn.generate_id()?;
        conn.create_gc(gc, win, &CreateGCAux::new())?;

        let atom = |name: &str| -> Result<u32, Box<dyn Error>> {
            Ok(conn.intern_atom(false, name.as_bytes())?.reply()?.atom)
        };
        let overlay_atom = atom("GAMESCOPE_EXTERNAL_OVERLAY")?;
        let no_focus = atom("GAMESCOPE_NO_FOCUS")?;
        let net_wm_name = atom("_NET_WM_NAME")?;
        let utf8 = atom("UTF8_STRING")?;
        let title = b"split-flick keyboard";
        conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_NAME, AtomEnum::STRING, title)?;
        conn.change_property8(PropMode::REPLACE, win, net_wm_name, utf8, title)?;
        // WM_HINTS: InputHint set, input False - never take the focus.
        conn.change_property32(PropMode::REPLACE, win, AtomEnum::WM_HINTS, AtomEnum::WM_HINTS,
                               &[1, 0, 0, 0, 0, 0, 0, 0, 0])?;
        conn.change_property32(PropMode::REPLACE, win, overlay_atom, AtomEnum::CARDINAL, &[0])?;
        conn.change_property32(PropMode::REPLACE, win, no_focus, AtomEnum::CARDINAL, &[1])?;
        conn.map_window(win)?;
        conn.flush()?;
        Ok(Window { conn, win, gc, width, height, overlay_atom, buf: Vec::new() })
    }

    pub fn fd(&self) -> RawFd {
        self.conn.stream().as_raw_fd()
    }

    pub fn set_overlay(&self, on: bool) {
        let _ = self.conn.change_property32(PropMode::REPLACE, self.win, self.overlay_atom,
                                            AtomEnum::CARDINAL, &[on as u32]);
        let _ = self.conn.flush();
    }

    /// Handle pending events; true if the window needs to be drawn again.
    pub fn events(&self) -> Result<bool, Box<dyn Error>> {
        let mut expose = false;
        while let Some(ev) = self.conn.poll_for_event()? {
            match ev {
                Event::Expose(_) => expose = true,
                Event::Error(e) => eprintln!("X error: {e:?}"),
                _ => {}
            }
        }
        Ok(expose)
    }

    /// Copy rows y0..y1 of the (premultiplied RGBA) pixmap to the window.
    pub fn put(&mut self, pixmap: &tiny_skia::Pixmap, y0: u32, y1: u32) -> Result<(), Box<dyn Error>> {
        let (w, h) = (pixmap.width(), pixmap.height().min(y1));
        let row = (w * 4) as usize;
        let max = self.conn.maximum_request_bytes().saturating_sub(64);
        let rows_per = (max / row).clamp(1, 64) as u32; // keeps buf small
        let mut y = y0;
        while y < h {
            let n = rows_per.min(h - y);
            let src = &pixmap.data()[y as usize * row..(y + n) as usize * row];
            // RGBA -> the X server's BGRA (little-endian ARGB32)
            self.buf.clear();
            self.buf.extend(src.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], p[3]]));
            self.conn.put_image(ImageFormat::Z_PIXMAP, self.win, self.gc, w as u16, n as u16,
                                0, y as i16, 0, 32, &self.buf)?;
            y += n;
        }
        self.conn.flush()?;
        Ok(())
    }

    /// The window's pixels (BGRA), for checking what the server holds.
    pub fn read_back(&self) -> Result<Vec<u8>, Box<dyn Error>> {
        let r = self.conn.get_image(ImageFormat::Z_PIXMAP, self.win, 0, 0, self.width, self.height, !0)?
            .reply()?;
        Ok(r.data)
    }

    pub fn flush(&self) {
        let _ = self.conn.flush();
    }
}
