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
use x11rb::protocol::shm::ConnectionExt as _;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use crate::render::Rect;

/// Premultiplied RGBA (tiny-skia) -> the X server's BGRA (little-endian
/// ARGB32), a word at a time so that it vectorises.
fn to_bgra(dst: &mut [u8], src: &[u8]) {
    for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
        let p = u32::from_le_bytes([s[0], s[1], s[2], s[3]]);
        let q = (p & 0xff00_ff00) | ((p & 0xff) << 16) | ((p >> 16) & 0xff);
        d.copy_from_slice(&q.to_le_bytes());
    }
}

/// Parts smaller than this (bytes) are sent with PutImage.
const SHM_MIN: u32 = 256 * 1024;

/// r of the pixmap, row after row, as the X server's pixels.
fn copy_rect(dst: &mut [u8], pixmap: &tiny_skia::Pixmap, r: &Rect) {
    let (w, row) = (pixmap.width() as usize, r.w as usize * 4);
    let data = pixmap.data();
    for (i, y) in (r.y..r.y + r.h).enumerate() {
        let a = (y as usize * w + r.x as usize) * 4;
        to_bgra(&mut dst[i * row..(i + 1) * row], &data[a..a + row]);
    }
}

pub struct Window {
    conn: RustConnection,
    win: u32,
    gc: u32,
    pub width: u16,
    pub height: u16,
    overlay_atom: u32,
    buf: Vec<u8>,
    /// MIT-SHM: whether to use it, and the shared segment the server reads
    /// the rows from (made on first use, grown as needed), so that they are
    /// not copied through the socket. Without it rows go with PutImage.
    use_shm: bool,
    shm: Option<Shm>,
}

struct Shm {
    seg: u32,
    ptr: *mut u8,
    len: usize,
}

impl Shm {
    fn new(conn: &RustConnection, len: usize) -> Result<Shm, Box<dyn Error>> {
        // SAFETY: plain System V shared memory calls; the segment is marked
        // for removal once both sides have it attached.
        unsafe {
            let id = libc::shmget(libc::IPC_PRIVATE, len, libc::IPC_CREAT | 0o600);
            if id < 0 {
                return Err("shmget failed".into());
            }
            let ptr = libc::shmat(id, std::ptr::null(), 0);
            if ptr as isize == -1 {
                libc::shmctl(id, libc::IPC_RMID, std::ptr::null_mut());
                return Err("shmat failed".into());
            }
            let seg = conn.generate_id()?;
            let attached = conn.shm_attach(seg, id as u32, true)
                .map_err(Box::<dyn Error>::from)
                .and_then(|c| c.check().map_err(Box::<dyn Error>::from));
            libc::shmctl(id, libc::IPC_RMID, std::ptr::null_mut());
            if let Err(e) = attached {
                libc::shmdt(ptr);
                return Err(e);
            }
            Ok(Shm { seg, ptr: ptr as *mut u8, len })
        }
    }

    fn free(self, conn: &RustConnection) {
        let _ = conn.shm_detach(self.seg);
        let _ = conn.flush();
        // SAFETY: ptr came from shmat and is not used after this.
        unsafe { libc::shmdt(self.ptr as *const libc::c_void); }
    }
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
        // The size of Steam's screen, not the game's: gamescope makes an
        // external overlay that size and composites it unscaled (a smaller
        // window is stretched to the screen but drawn in its top left corner).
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
        // SPLIT_FLICK_SHM=0 sends rows with PutImage (for comparing).
        let use_shm = std::env::var("SPLIT_FLICK_SHM").map_or(true, |v| v != "0")
            && conn.extension_information(x11rb::protocol::shm::X11_EXTENSION_NAME)?.is_some();
        Ok(Window { conn, win, gc, width, height, overlay_atom, buf: Vec::new(), use_shm, shm: None })
    }

    /// Whether rows go through shared memory.
    pub fn uses_shm(&self) -> bool {
        self.use_shm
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

    /// Copy r into the shared segment (growing it as needed) and have the
    /// server read it from there. Err: fall back to PutImage.
    fn put_shm(&mut self, pixmap: &tiny_skia::Pixmap, r: &Rect) -> Result<(), Box<dyn Error>> {
        let len = (r.w * r.h * 4) as usize;
        if self.shm.as_ref().map_or(true, |s| s.len < len) {
            if let Some(old) = self.shm.take() {
                old.free(&self.conn);
            }
            self.shm = Some(Shm::new(&self.conn, len)?);
        }
        let shm = self.shm.as_ref().unwrap();
        // SAFETY: the segment holds at least len bytes, and the server is
        // done with the last one (see below).
        let dst = unsafe { std::slice::from_raw_parts_mut(shm.ptr, len) };
        copy_rect(dst, pixmap, r);
        self.conn.shm_put_image(self.win, self.gc, r.w as u16, r.h as u16, 0, 0,
                                r.w as u16, r.h as u16, r.x as i16, r.y as i16, 32,
                                ImageFormat::Z_PIXMAP.into(), false, shm.seg, 0)?;
        // The segment is written again only after the server has read it.
        self.conn.sync()?;
        Ok(())
    }

    /// Copy r of the (premultiplied RGBA) pixmap to the window.
    pub fn put(&mut self, pixmap: &tiny_skia::Pixmap, r: &Rect) -> Result<(), Box<dyn Error>> {
        // Shared memory pays off for large parts only: each one waits for the
        // server to read it, while small ones (an outline's strips) go faster
        // through the socket.
        if self.use_shm && r.w * r.h * 4 >= SHM_MIN {
            match self.put_shm(pixmap, r) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    eprintln!("MIT-SHM not usable ({e}); sending pixels with PutImage");
                    self.use_shm = false;
                    if let Some(s) = self.shm.take() {
                        s.free(&self.conn);
                    }
                }
            }
        }
        let row = (r.w * 4) as usize;
        let max = self.conn.maximum_request_bytes().saturating_sub(64);
        let rows_per = (max / row).clamp(1, 64) as u32; // keeps buf small
        let mut y = r.y;
        while y < r.y + r.h {
            let n = rows_per.min(r.y + r.h - y);
            let part = Rect::new(r.x, y, r.w, n);
            self.buf.resize(row * n as usize, 0);
            copy_rect(&mut self.buf, pixmap, &part);
            self.conn.put_image(ImageFormat::Z_PIXMAP, self.win, self.gc, r.w as u16, n as u16,
                                r.x as i16, y as i16, 0, 32, &self.buf)?;
            y += n;
        }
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
