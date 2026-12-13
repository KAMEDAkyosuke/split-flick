//! Read Valve's new Steam Controller or the Steam Deck's controls from
//! /dev/hidraw* alongside Steam.
//!
//! While Steam runs, the kernel's hid-steam driver hides its evdev gamepad, so
//! the controller is read from hidraw instead (hidraw allows several readers).
//! Both report layouts follow SDL's drivers (SDL_hidapi_steam_triton.c,
//! SDL_hidapi_steamdeck.c and steam/controller_structs.h: TritonMTUNoQuat_t,
//! SteamDeckStatePacket_t) and were checked against the devices.
//!
//! States use the Steam Controller's button bits for both; the Steam Deck's
//! buttons are mapped to the ones in the same place.
//!
//! `Reader::haptic` makes a trackpad tick or click. On a Steam Deck this is the
//! ID_TRIGGER_HAPTIC_CMD feature report (MsgTriggerHaptic in SDL), whose left
//! and right are swapped (as in the kernel's hid-steam for the haptic pulse
//! report); on a Steam Controller it is the ID_OUT_REPORT_HAPTIC_COMMAND output
//! report (MsgHapticCommand), sent as SDL defines it but not yet tried on a
//! controller.

use std::ffi::CString;
use std::fs;
use std::os::unix::io::RawFd;

const VALVE: u16 = 0x28DE;
/// Triton (wired / BLE) and its two wireless dongles
const TRITON_PRODUCTS: [u16; 4] = [0x1302, 0x1303, 0x1304, 0x1305];
/// The Steam Deck's built-in controls (Jupiter)
const DECK_PRODUCTS: [u16; 1] = [0x1205];
const REPORT_STATE: u8 = 0x42;
const DECK_REPORT_TYPE: u8 = 0x09;

// Bits of the 32-bit "buttons" field (TritonButtons in SDL).
pub const A: u32 = 0x0000_0001;
pub const B: u32 = 0x0000_0002;
pub const X: u32 = 0x0000_0004;
pub const Y: u32 = 0x0000_0008;
/// the "..." button (quick access) of a Deck or a Steam Controller
pub const QAM: u32 = 0x0000_0010;
pub const VIEW: u32 = 0x0000_0040;
pub const R4: u32 = 0x0000_0080;
pub const R5: u32 = 0x0000_0100;
pub const R1: u32 = 0x0000_0200;
pub const DPAD_DOWN: u32 = 0x0000_0400;
pub const DPAD_RIGHT: u32 = 0x0000_0800;
pub const DPAD_LEFT: u32 = 0x0000_1000;
pub const DPAD_UP: u32 = 0x0000_2000;
pub const MENU: u32 = 0x0000_4000;
pub const STEAM: u32 = 0x0001_0000;
pub const L4: u32 = 0x0002_0000;
pub const L5: u32 = 0x0004_0000;
pub const L1: u32 = 0x0008_0000;
pub const RIGHT_STICK_TOUCH: u32 = 0x0010_0000;
pub const RIGHT_PAD_TOUCH: u32 = 0x0020_0000;
pub const R2_CLICK: u32 = 0x0080_0000;
pub const LEFT_STICK_TOUCH: u32 = 0x0100_0000;
pub const LEFT_PAD_TOUCH: u32 = 0x0200_0000;
pub const L2_CLICK: u32 = 0x0800_0000;

/// Steam Deck button bits (low, high 32 bits) -> Steam Controller bit. Only
/// buttons checked on a Deck are listed; Y of sticks and pads grows upwards,
/// as on the Steam Controller.
const DECK_LOW: [(u32, u32); 19] = [
    (0x0000_0080, A),
    (0x0000_0020, B),
    (0x0000_0040, X),
    (0x0000_0010, Y),
    (0x0000_0008, L1),
    (0x0000_0004, R1),
    (0x0000_0002, L2_CLICK),
    (0x0000_0001, R2_CLICK),
    (0x0000_0100, DPAD_UP),
    (0x0000_0200, DPAD_RIGHT),
    (0x0000_0800, DPAD_DOWN),
    (0x0000_0400, DPAD_LEFT),
    (0x0000_1000, MENU), // left small button (two squares)
    (0x0000_4000, VIEW), // right small button (three lines), where VIEW is
    (0x0000_2000, STEAM),
    (0x0000_8000, L5),
    (0x0001_0000, R5),
    (0x0008_0000, LEFT_PAD_TOUCH),
    (0x0010_0000, RIGHT_PAD_TOUCH),
];
const DECK_HIGH: [(u32, u32); 5] = [
    (0x0000_0200, L4),
    (0x0000_0400, R4),
    (0x0000_4000, LEFT_STICK_TOUCH),
    (0x0000_8000, RIGHT_STICK_TOUCH),
    (0x0004_0000, QAM),
];

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct State {
    pub buttons: u32,
    /// triggers as sent: -32768..32767 (Steam Controller), 0..32767 (Deck)
    pub lt: i32,
    pub rt: i32,
    /// sticks and pads, -32768..32767, Y positive = up
    pub lx: i32,
    pub ly: i32,
    pub rx: i32,
    pub ry: i32,
    pub lpad_x: i32,
    pub lpad_y: i32,
    pub rpad_x: i32,
    pub rpad_y: i32,
}

impl State {
    pub fn pressed(&self, mask: u32) -> bool {
        self.buttons & mask == mask
    }
}

fn i16le(b: &[u8], o: usize) -> i32 {
    i16::from_le_bytes([b[o], b[o + 1]]) as i32
}

fn u16le(b: &[u8], o: usize) -> i32 {
    u16::from_le_bytes([b[o], b[o + 1]]) as i32
}

fn u32le(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

/// State from a Steam Controller or Steam Deck state report, or None for
/// anything else.
pub fn parse(r: &[u8]) -> Option<State> {
    if r.len() >= 30 && r[0] == REPORT_STATE {
        // id, seq, buttons, triggers, sticks, left pad X Y pressure, right pad
        return Some(State {
            buttons: u32le(r, 2),
            lt: i16le(r, 6),
            rt: i16le(r, 8),
            lx: i16le(r, 10),
            ly: i16le(r, 12),
            rx: i16le(r, 14),
            ry: i16le(r, 16),
            lpad_x: i16le(r, 18),
            lpad_y: i16le(r, 20),
            rpad_x: i16le(r, 24),
            rpad_y: i16le(r, 26),
        });
    }
    if r.len() >= 60 && r[0] == 1 && r[1] == 0 && r[2] == DECK_REPORT_TYPE {
        // version, type, length, packet number, buttons low/high, pads,
        // accel, gyro, quaternion, triggers, sticks, pad pressure
        let (low, high) = (u32le(r, 8), u32le(r, 12));
        let mut buttons = 0;
        for (table, bits) in [(&DECK_LOW[..], low), (&DECK_HIGH[..], high)] {
            for &(deck, bit) in table {
                if bits & deck != 0 {
                    buttons |= bit;
                }
            }
        }
        return Some(State {
            buttons,
            lt: u16le(r, 44),
            rt: u16le(r, 46),
            lx: i16le(r, 48),
            ly: i16le(r, 50),
            rx: i16le(r, 52),
            ry: i16le(r, 54),
            lpad_x: i16le(r, 16),
            lpad_y: i16le(r, 18),
            rpad_x: i16le(r, 20),
            rpad_y: i16le(r, 22),
        });
    }
    None
}

/// (hidraw node, USB product id) of Steam Controllers and Steam Decks.
fn find_products() -> Vec<(String, u16)> {
    let mut nodes: Vec<_> = fs::read_dir("/sys/class/hidraw")
        .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    nodes.sort();
    let mut found = Vec::new();
    for node in nodes {
        let Ok(uevent) = fs::read_to_string(format!("/sys/class/hidraw/{node}/device/uevent"))
        else { continue };
        // HID_ID=0003:000028DE:00001304
        let Some(id) = uevent.lines().find_map(|l| l.strip_prefix("HID_ID=")) else { continue };
        let parts: Vec<_> = id.split(':').collect();
        if parts.len() != 3 {
            continue;
        }
        let (Ok(vendor), Ok(product)) =
            (u32::from_str_radix(parts[1], 16), u32::from_str_radix(parts[2], 16)) else { continue };
        let product = product as u16;
        if vendor == VALVE as u32
            && (TRITON_PRODUCTS.contains(&product) || DECK_PRODUCTS.contains(&product)) {
            found.push((format!("/dev/{node}"), product));
        }
    }
    found
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Left,
    Right,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Haptic {
    Tick = 1,
    Click = 2,
}

const ID_TRIGGER_HAPTIC_CMD: u8 = 0xEA; // Steam Deck, feature report
const ID_OUT_REPORT_HAPTIC_COMMAND: u8 = 0x82; // Steam Controller, output report
const FEATURE_REPORT_BYTES: usize = 64;

fn hidiocsfeature(len: usize) -> u32 {
    (3 << 30) | ((len as u32) << 16) | ((b'H' as u32) << 8) | 0x06
}

pub struct Device {
    pub fd: RawFd,
    pub path: String,
    product: u16,
}

/// Every matching hidraw node; a dongle exposes one node per slot and a
/// Steam Deck three, and only some of them send state reports.
pub struct Reader {
    pub devices: Vec<Device>,
}

impl Reader {
    pub fn new() -> Reader {
        let mut devices = Vec::new();
        for (path, product) in find_products() {
            let Ok(c) = CString::new(path.clone()) else { continue };
            // Writing is only needed for haptics; read-only still works.
            for flags in [libc::O_RDWR, libc::O_RDONLY] {
                let fd = unsafe { libc::open(c.as_ptr(), flags | libc::O_NONBLOCK | libc::O_CLOEXEC) };
                if fd >= 0 {
                    devices.push(Device { fd, path: path.clone(), product });
                    break;
                }
            }
        }
        Reader { devices }
    }

    /// States waiting on fd. A device that went away is closed and dropped.
    pub fn read(&mut self, fd: RawFd) -> Vec<State> {
        let mut out = Vec::new();
        let mut buf = [0u8; 64];
        loop {
            let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
            if n < 0 {
                let err = std::io::Error::last_os_error();
                if err.kind() != std::io::ErrorKind::WouldBlock {
                    // controller/dongle went away
                    unsafe { libc::close(fd) };
                    self.devices.retain(|d| d.fd != fd);
                }
                break;
            }
            if n == 0 {
                break;
            }
            if let Some(st) = parse(&buf[..n as usize]) {
                out.push(st);
            }
        }
        out
    }

    /// Tick or click the left or right trackpad of the device on fd. Returns
    /// false if it could not be sent.
    pub fn haptic(&self, fd: RawFd, side: Side, kind: Haptic, gain_db: i8) -> bool {
        let Some(dev) = self.devices.iter().find(|d| d.fd == fd) else { return false };
        if DECK_PRODUCTS.contains(&dev.product) {
            // MsgTriggerHaptic: side, cmd, ui_intensity, dBgain, freq, dur_ms,
            // noise_intensity, lfo_freq, lfo_depth, rand_tone_gain, script_id,
            // lss_start_freq, lss_end_freq; the Deck swaps left and right.
            let mut payload = [0u8; 19];
            payload[0] = if side == Side::Left { 0x02 } else { 0x01 };
            payload[1] = kind as u8;
            payload[3] = gain_db as u8;
            // report id 0, then the header (type, length) and the message
            let mut buf = [0u8; FEATURE_REPORT_BYTES + 1];
            buf[1] = ID_TRIGGER_HAPTIC_CMD;
            buf[2] = payload.len() as u8;
            buf[3..3 + payload.len()].copy_from_slice(&payload);
            let req = hidiocsfeature(buf.len());
            unsafe { libc::ioctl(fd, req as _, buf.as_mut_ptr()) >= 0 }
        } else if TRITON_PRODUCTS.contains(&dev.product) {
            let side = if side == Side::Left { 0x01 } else { 0x02 };
            let msg = [ID_OUT_REPORT_HAPTIC_COMMAND, side, kind as u8, gain_db as u8];
            unsafe { libc::write(fd, msg.as_ptr().cast(), msg.len()) == msg.len() as isize }
        } else {
            false
        }
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        for d in &self.devices {
            unsafe { libc::close(d.fd) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deck_report() {
        let mut r = [0u8; 64];
        r[..4].copy_from_slice(&[1, 0, 9, 64]);
        r[8..12].copy_from_slice(&(0x80u32 | 0x4000 | 0x80000).to_le_bytes()); // A, ☰, left pad
        r[12..16].copy_from_slice(&0x0200u32.to_le_bytes()); // L4
        r[16..18].copy_from_slice(&(-1000i16).to_le_bytes());
        r[44..46].copy_from_slice(&32767u16.to_le_bytes());
        r[50..52].copy_from_slice(&(-5i16).to_le_bytes());
        let st = parse(&r).unwrap();
        assert_eq!(st.buttons, A | VIEW | LEFT_PAD_TOUCH | L4);
        assert_eq!((st.lpad_x, st.lt, st.ly), (-1000, 32767, -5));

        // the Steam button and "..." (quick access)
        r[8..12].copy_from_slice(&0x2000u32.to_le_bytes());
        r[12..16].copy_from_slice(&0x0004_0000u32.to_le_bytes());
        assert_eq!(parse(&r).unwrap().buttons, STEAM | QAM);
    }

    #[test]
    fn triton_report() {
        let mut r = [0u8; 64];
        r[0] = REPORT_STATE;
        r[2..6].copy_from_slice(&(B | R1).to_le_bytes());
        r[24..26].copy_from_slice(&1234i16.to_le_bytes());
        let st = parse(&r).unwrap();
        assert_eq!(st.buttons, B | R1);
        assert_eq!(st.rpad_x, 1234);
        assert!(parse(&[0u8; 64]).is_none());
    }

    #[test]
    fn feature_ioctl() {
        assert_eq!(hidiocsfeature(65), 0xC041_4806);
    }
}
