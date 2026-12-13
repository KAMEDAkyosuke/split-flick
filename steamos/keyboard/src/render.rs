//! Drawing: shapes with tiny-skia and text with ab_glyph, on a premultiplied
//! RGBA pixmap. Fonts are memory-mapped, so only the glyphs drawn are read.

use ab_glyph::{point, Font, FontRef, GlyphId, PxScale, ScaleFont};
use tiny_skia::{Color, FillRule, Paint, Path, PathBuilder, Pixmap, Stroke, Transform};

pub type Rgba = [f32; 4];

/// Fonts tried in order for each character; Noto Sans CJK JP (index 0 of the
/// collection) covers everything the keyboard shows.
const FONTS: &[(&str, u32)] = &[
    ("/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc", 0),
    ("/usr/share/fonts/Adwaita/AdwaitaSans-Regular.ttf", 0),
    ("/usr/share/fonts/TTF/DejaVuSans.ttf", 0),
];

pub struct Fonts {
    faces: Vec<FontRef<'static>>,
}

impl Fonts {
    pub fn load() -> Result<Fonts, String> {
        let mut faces = Vec::new();
        for &(path, index) in FONTS {
            let Ok(file) = std::fs::File::open(path) else { continue };
            let Ok(map) = (unsafe { memmap2::Mmap::map(&file) }) else { continue };
            // The map lives as long as the program.
            let data: &'static [u8] = &Box::leak(Box::new(map))[..];
            if let Ok(f) = FontRef::try_from_slice_and_index(data, index) {
                faces.push(f);
            }
        }
        if faces.is_empty() {
            return Err(format!("no font found ({})", FONTS[0].0));
        }
        Ok(Fonts { faces })
    }

    fn glyph(&self, c: char) -> (&FontRef<'static>, GlyphId) {
        for f in &self.faces {
            let g = f.glyph_id(c);
            if g.0 != 0 {
                return (f, g);
            }
        }
        (&self.faces[0], self.faces[0].glyph_id(c))
    }

    /// The scale for a font size in pixels (the em size, as in Pango).
    fn scale(f: &FontRef, size: f32) -> PxScale {
        let upem = f.units_per_em().unwrap_or(1000.0);
        PxScale::from(size * f.height_unscaled() / upem)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Anchor {
    /// x is the centre of the text
    Centre,
    /// x is the left edge of the text
    West,
}

/// A part of the window, in pixels, within the screen.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    pub fn new(x: u32, y: u32, w: u32, h: u32) -> Rect {
        Rect { x, y, w, h }
    }

    pub fn intersects(&self, o: &Rect) -> bool {
        self.x < o.x + o.w && o.x < self.x + self.w && self.y < o.y + o.h && o.y < self.y + self.h
    }

    pub fn contains(&self, o: &Rect) -> bool {
        self.x <= o.x && self.y <= o.y && o.x + o.w <= self.x + self.w && o.y + o.h <= self.y + self.h
    }

    /// The part of (x, y, w, h) on a sw x sh screen, None if nothing is.
    pub fn clip(x: i64, y: i64, w: i64, h: i64, sw: u32, sh: u32) -> Option<Rect> {
        let (x0, y0) = (x.max(0), y.max(0));
        let (x1, y1) = ((x + w).min(sw as i64), (y + h).min(sh as i64));
        (x0 < x1 && y0 < y1).then(|| Rect::new(x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32))
    }
}

/// One drawing call, kept so that a frame can be compared with the last one
/// and only what changed is drawn again.
#[derive(Clone, PartialEq, Debug)]
pub enum Cmd {
    Rect { x: f32, y: f32, w: f32, h: f32, r: f32, rgba: Rgba },
    Stroke { x: f32, y: f32, w: f32, h: f32, r: f32, width: f32, rgba: Rgba },
    Circle { x: f32, y: f32, r: f32, rgba: Rgba },
    /// text starting at x (its left edge), vertically centred on y
    Label { text: String, x: f32, y: f32, width: f32, size: f32, rgba: Rgba },
}

impl Cmd {
    /// The parts of a sw x sh screen the call can touch (anti-aliasing
    /// included). An outline gives its four sides, not what they enclose.
    pub fn bounds(&self, sw: u32, sh: u32) -> Vec<Rect> {
        let r = |x0: f32, y0: f32, x1: f32, y1: f32| {
            let (x0, y0) = (x0.floor() as i64 - 1, y0.floor() as i64 - 1);
            let (x1, y1) = (x1.ceil() as i64 + 1, y1.ceil() as i64 + 1);
            Rect::clip(x0, y0, x1 - x0, y1 - y0, sw, sh)
        };
        match self {
            Cmd::Rect { x, y, w, h, .. } => r(*x, *y, x + w, y + h).into_iter().collect(),
            Cmd::Circle { x, y, r: rad, .. } => r(x - rad, y - rad, x + rad, y + rad).into_iter().collect(),
            Cmd::Label { x, y, width, size, .. } => {
                // glyphs may reach a little past their advance and the em box
                r(x - 0.3 * size, y - size, x + width + 0.3 * size, y + size).into_iter().collect()
            }
            Cmd::Stroke { x, y, w, h, r: rad, width, .. } => {
                // the rounded corners stay within this much of the sides
                let e = 0.3 * rad + width / 2.0;
                let (x0, y0, x1, y1) = (x - width / 2.0, y - width / 2.0, x + w + width / 2.0, y + h + width / 2.0);
                [r(x0, y0, x1, y + e), r(x0, y + h - e, x1, y1), r(x0, y0, x + e, y1), r(x + w - e, y0, x1, y1)]
                    .into_iter().flatten().collect()
            }
        }
    }
}

/// Drawing calls are recorded (cmds); raster() then puts the ones that
/// touch a part of the screen into the pixmap.
pub struct Canvas {
    pub pixmap: Pixmap,
    fonts: Fonts,
    pub cmds: Vec<Cmd>,
    /// raster's scratch pixels, kept so they are not allocated every frame
    scratch: Vec<u8>,
}

fn paint(rgba: Rgba) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(Color::from_rgba(rgba[0], rgba[1], rgba[2], rgba[3]).unwrap_or(Color::BLACK));
    p.anti_alias = true;
    p
}

/// A rectangle with rounded corners of radius r.
fn rounded(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    let k = 0.552_284_8 * r;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

impl Canvas {
    pub fn new(width: u32, height: u32) -> Result<Canvas, String> {
        let pixmap = Pixmap::new(width, height).ok_or("cannot allocate the pixmap")?;
        Ok(Canvas { pixmap, fonts: Fonts::load()?, cmds: Vec::new(), scratch: Vec::new() })
    }

    pub fn width(&self) -> f32 {
        self.pixmap.width() as f32
    }

    pub fn height(&self) -> f32 {
        self.pixmap.height() as f32
    }

    /// Make r transparent (r is within the pixmap).
    pub fn clear_rect(&mut self, r: &Rect) {
        let w = self.pixmap.width() as usize;
        let data = self.pixmap.data_mut();
        for y in r.y..r.y + r.h {
            let a = (y as usize * w + r.x as usize) * 4;
            data[a..a + r.w as usize * 4].fill(0);
        }
    }

    /// A filled rectangle with rounded corners.
    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, rgba: Rgba) {
        self.cmds.push(Cmd::Rect { x, y, w, h, r, rgba });
    }

    /// The outline of a rectangle with rounded corners.
    pub fn stroke_rect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, width: f32, rgba: Rgba) {
        self.cmds.push(Cmd::Stroke { x, y, w, h, r, width, rgba });
    }

    pub fn circle(&mut self, x: f32, y: f32, r: f32, rgba: Rgba) {
        self.cmds.push(Cmd::Circle { x, y, r, rgba });
    }

    pub fn label_width(&self, text: &str, size: f32) -> f32 {
        let size = size.round();
        text.chars().map(|c| {
            let (f, g) = self.fonts.glyph(c);
            f.as_scaled(Fonts::scale(f, size)).h_advance(g)
        }).sum()
    }

    /// Text vertically centred on y; returns the x where it ends.
    pub fn label(&mut self, text: &str, x: f32, y: f32, size: f32, rgba: Rgba, anchor: Anchor) -> f32 {
        let size = size.round(); // as Pango, given "{size:.0f}px"
        let width = self.label_width(text, size);
        let x = if anchor == Anchor::Centre { x - width / 2.0 } else { x };
        self.cmds.push(Cmd::Label { text: text.to_string(), x, y, width, size, rgba });
        x + width
    }

    /// Draw r of the frame cmds describe: the calls that touch r, in a
    /// pixmap the size of r (so nothing outside it is touched), copied in.
    pub fn raster(&mut self, cmds: &[Cmd], r: &Rect) {
        let (sw, sh) = (self.pixmap.width(), self.pixmap.height());
        let len = (r.w * r.h * 4) as usize;
        let mut buf = std::mem::take(&mut self.scratch);
        buf.clear();
        buf.resize(len, 0);
        let Some(mut scratch) = tiny_skia::PixmapMut::from_bytes(&mut buf, r.w, r.h) else {
            self.scratch = buf;
            return;
        };
        let t = Transform::from_translate(-(r.x as f32), -(r.y as f32));
        let touches = |c: &Cmd| c.bounds(sw, sh).iter().any(|b| b.intersects(r));
        for c in cmds.iter().filter(|c| touches(c)) {
            match c {
                Cmd::Rect { x, y, w, h, r: rad, rgba } => {
                    if let Some(p) = rounded(*x, *y, *w, *h, *rad) {
                        scratch.fill_path(&p, &paint(*rgba), FillRule::Winding, t, None);
                    }
                }
                Cmd::Circle { x, y, r: rad, rgba } => {
                    if let Some(p) = PathBuilder::from_circle(*x, *y, *rad) {
                        scratch.fill_path(&p, &paint(*rgba), FillRule::Winding, t, None);
                    }
                }
                Cmd::Stroke { x, y, w, h, r: rad, width, rgba } => {
                    if let Some(p) = rounded(*x, *y, *w, *h, *rad) {
                        let stroke = Stroke { width: *width, ..Stroke::default() };
                        scratch.stroke_path(&p, &paint(*rgba), &stroke, t, None);
                    }
                }
                Cmd::Label { text, x, y, size, rgba, .. } => {
                    draw_text(&self.fonts, scratch.data_mut(), (r.x as f32, r.y as f32), (r.w, r.h),
                              text, *x, *y, *size, *rgba);
                }
            }
        }
        let (w, row) = (sw as usize, r.w as usize * 4);
        let dst = self.pixmap.data_mut();
        for i in 0..r.h as usize {
            let d = ((r.y as usize + i) * w + r.x as usize) * 4;
            dst[d..d + row].copy_from_slice(&buf[i * row..(i + 1) * row]);
        }
        self.scratch = buf;
    }
}

/// Text starting at x, vertically centred on y, in pixels (RGBA rows of
/// size_wh.0) whose top left is at origin on the screen.
#[allow(clippy::too_many_arguments)]
fn draw_text(fonts: &Fonts, data: &mut [u8], origin: (f32, f32), size_wh: (u32, u32),
             text: &str, x: f32, y: f32, size: f32, rgba: Rgba) {
    let first = &fonts.faces[0];
    let metrics = first.as_scaled(Fonts::scale(first, size));
    let (ascent, descent) = (metrics.ascent(), metrics.descent());
    let baseline = y - (ascent - descent) / 2.0 + ascent - origin.1;
    let mut pen = x - origin.0;
    let (w, h) = (size_wh.0 as i32, size_wh.1 as i32);
    let stride = w;
    for c in text.chars() {
        let (f, g) = fonts.glyph(c);
        let scale = Fonts::scale(f, size);
        let glyph = g.with_scale_and_position(scale, point(pen, baseline));
        pen += f.as_scaled(scale).h_advance(g);
        let Some(outline) = f.outline_glyph(glyph) else { continue };
        let b = outline.px_bounds();
        if b.max.x < 0.0 || b.max.y < 0.0 || b.min.x >= w as f32 || b.min.y >= h as f32 {
            continue; // outside the part being drawn
        }
        outline.draw(|gx, gy, cov| {
            let px = b.min.x as i32 + gx as i32;
            let py = b.min.y as i32 + gy as i32;
            if px < 0 || py < 0 || px >= w || py >= h {
                return;
            }
            let a = rgba[3] * cov.min(1.0);
            let i = ((py * stride + px) * 4) as usize;
            for (k, &v) in rgba[..3].iter().enumerate() {
                data[i + k] = (v * a * 255.0 + data[i + k] as f32 * (1.0 - a)).round() as u8;
            }
            data[i + 3] = (a * 255.0 + data[i + 3] as f32 * (1.0 - a)).round() as u8;
        });
    }
}
