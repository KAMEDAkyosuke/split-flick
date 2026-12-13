//! Drawing: shapes with tiny-skia and text with ab_glyph, in premultiplied
//! RGBA. Fonts are memory-mapped, so only the glyphs drawn are read.

use ab_glyph::{point, Font, FontRef, GlyphId, PxScale, ScaleFont};
use tiny_skia::{Color, FillRule, Paint, Path, PathBuilder, Stroke, Transform};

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

/// Drawing calls are recorded (cmds); raster() then draws the ones that
/// touch a part of the screen. The screen's pixels are kept only by the X
/// server: a full-screen copy here would take 33 MB at 4K.
pub struct Canvas {
    width: u32,
    height: u32,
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

/// Points on an arc of radius r around (cx, cy) from angle a0 to a1, close
/// enough to it (within 0.05 px) to stand for it. Curves are given to
/// tiny-skia as such lines: it cuts a curve that crosses the edge of what is
/// drawn into a different set of lines, so that a frame drawn in parts would
/// not match itself where a part cuts a rounded corner. Lines are cut exactly.
fn arc(pb: &mut PathBuilder, cx: f32, cy: f32, r: f32, a0: f32, a1: f32) {
    let step = if r > 0.05 { 2.0 * (1.0 - 0.05 / r).acos() } else { a1 - a0 };
    let n = (((a1 - a0) / step).abs().ceil() as usize).max(1);
    for i in 0..=n {
        let a = a0 + (a1 - a0) * i as f32 / n as f32;
        let (x, y) = (cx + r * a.cos(), cy + r * a.sin());
        if pb.is_empty() { pb.move_to(x, y) } else { pb.line_to(x, y) }
    }
}

/// A rectangle with rounded corners of radius r.
fn rounded(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    use std::f32::consts::{FRAC_PI_2, PI};
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    let mut pb = PathBuilder::new();
    arc(&mut pb, x + r, y + r, r, PI, PI + FRAC_PI_2);
    arc(&mut pb, x + w - r, y + r, r, -FRAC_PI_2, 0.0);
    arc(&mut pb, x + w - r, y + h - r, r, 0.0, FRAC_PI_2);
    arc(&mut pb, x + r, y + h - r, r, FRAC_PI_2, PI);
    pb.close();
    pb.finish()
}

/// A circle, as lines (see arc).
fn circle(x: f32, y: f32, r: f32) -> Option<Path> {
    let mut pb = PathBuilder::new();
    arc(&mut pb, x, y, r, 0.0, 2.0 * std::f32::consts::PI);
    pb.close();
    pb.finish()
}

impl Canvas {
    pub fn new(width: u32, height: u32) -> Result<Canvas, String> {
        Ok(Canvas { width, height, fonts: Fonts::load()?, cmds: Vec::new(), scratch: Vec::new() })
    }

    pub fn width(&self) -> f32 {
        self.width as f32
    }

    pub fn height(&self) -> f32 {
        self.height as f32
    }

    /// The screen's size in pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Give back the scratch pixels, after drawing something much larger than
    /// a frame needs (the whole screen, for checking).
    pub fn free_scratch(&mut self) {
        self.scratch = Vec::new();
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

    /// Draw r of the frame cmds describe: the calls that touch r, in pixels
    /// the size of r (premultiplied RGBA, r.w a row), which are returned.
    pub fn raster(&mut self, cmds: &[Cmd], r: &Rect) -> &[u8] {
        let (sw, sh) = (self.width, self.height);
        let len = (r.w * r.h * 4) as usize;
        let mut buf = std::mem::take(&mut self.scratch);
        buf.clear();
        buf.resize(len, 0);
        let Some(mut scratch) = tiny_skia::PixmapMut::from_bytes(&mut buf, r.w, r.h) else {
            self.scratch = buf;
            return &[];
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
                    if let Some(p) = circle(*x, *y, *rad) {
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
        self.scratch = buf;
        &self.scratch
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Drawing a frame in bands gives what drawing it whole gives, but for
    /// a shade at the edges.
    #[test]
    fn bands_match_whole() {
        let (w, h) = (400, 300);
        let mut c = Canvas { width: w, height: h, fonts: Fonts { faces: Vec::new() },
                             cmds: Vec::new(), scratch: Vec::new() };
        c.rect(10.0, 20.0, 380.0, 250.5, 39.0, [0.1, 0.08, 0.07, 0.6]);
        c.rect(30.3, 40.0, 100.0, 100.0, 12.0, [0.2, 0.4, 0.9, 1.0]);
        c.stroke_rect(20.0, 30.0, 360.0, 230.0, 30.0, 3.0, [0.2, 0.4, 0.9, 1.0]);
        let cmds = std::mem::take(&mut c.cmds);
        let whole = c.raster(&cmds, &Rect::new(0, 0, w, h)).to_vec();
        let mut all = Vec::new();
        for rows in [1, 7, 16, 72] {
            let mut worst = (0, 0, 0);
            let mut y = 0;
            while y < h {
                let band = Rect::new(0, y, w, rows.min(h - y));
                let px = c.raster(&cmds, &band).to_vec();
                for (i, (a, b)) in px.iter().zip(&whole[(y * w * 4) as usize..]).enumerate() {
                    let d = a.abs_diff(*b);
                    if d > worst.0 {
                        worst = (d, (i as u32 / 4) % w, y + (i as u32 / 4) / w);
                    }
                }
                y += band.h;
            }
            println!("bands of {rows} rows: largest difference {} at {:?}", worst.0, (worst.1, worst.2));
            all.push(worst.0);
        }
        // A line cut at the edge of a band is rounded a little differently
        // (a shade at most); a curve cut there used to be off by up to 55.
        assert!(all.iter().all(|d| *d <= 16), "differences {all:?}");
    }
}
