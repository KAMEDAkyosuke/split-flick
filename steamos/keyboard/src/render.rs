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

pub struct Canvas {
    pub pixmap: Pixmap,
    fonts: Fonts,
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
        Ok(Canvas { pixmap, fonts: Fonts::load()? })
    }

    pub fn width(&self) -> f32 {
        self.pixmap.width() as f32
    }

    pub fn height(&self) -> f32 {
        self.pixmap.height() as f32
    }

    /// Make rows y0..y1 transparent.
    pub fn clear_rows(&mut self, y0: u32, y1: u32) {
        let (w, h) = (self.pixmap.width(), self.pixmap.height());
        let (a, b) = ((y0.min(h) * w * 4) as usize, (y1.min(h) * w * 4) as usize);
        if a < b {
            self.pixmap.data_mut()[a..b].fill(0);
        }
    }

    fn fill(&mut self, path: Option<Path>, rgba: Rgba) {
        if let Some(path) = path {
            self.pixmap.fill_path(&path, &paint(rgba), FillRule::Winding, Transform::identity(), None);
        }
    }

    /// A filled rectangle with rounded corners.
    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, rgba: Rgba) {
        self.fill(rounded(x, y, w, h, r), rgba);
    }

    /// The outline of a rectangle with rounded corners.
    pub fn stroke_rect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, width: f32, rgba: Rgba) {
        if let Some(path) = rounded(x, y, w, h, r) {
            let stroke = Stroke { width, ..Stroke::default() };
            self.pixmap.stroke_path(&path, &paint(rgba), &stroke, Transform::identity(), None);
        }
    }

    pub fn circle(&mut self, x: f32, y: f32, r: f32, rgba: Rgba) {
        self.fill(PathBuilder::from_circle(x, y, r), rgba);
    }

    pub fn polygon(&mut self, points: &[(f32, f32)], rgba: Rgba) {
        let mut pb = PathBuilder::new();
        for (i, &(x, y)) in points.iter().enumerate() {
            if i == 0 { pb.move_to(x, y) } else { pb.line_to(x, y) }
        }
        pb.close();
        self.fill(pb.finish(), rgba);
    }

    pub fn label_width(&self, text: &str, size: f32) -> f32 {
        let size = size.round();
        text.chars().map(|c| {
            let (f, g) = self.fonts.glyph(c);
            f.as_scaled(Fonts::scale(f, size)).h_advance(g)
        }).sum()
    }

    /// Draw text vertically centred on y; returns the x where it ends.
    pub fn label(&mut self, text: &str, x: f32, y: f32, size: f32, rgba: Rgba, anchor: Anchor) -> f32 {
        let size = size.round(); // as Pango, given "{size:.0f}px"
        let width = self.label_width(text, size);
        let first = &self.fonts.faces[0];
        let metrics = first.as_scaled(Fonts::scale(first, size));
        let (ascent, descent) = (metrics.ascent(), metrics.descent());
        let baseline = y - (ascent - descent) / 2.0 + ascent;
        let mut pen = if anchor == Anchor::Centre { x - width / 2.0 } else { x };
        let start = pen;

        let Canvas { pixmap, fonts } = self;
        let (w, h) = (pixmap.width() as i32, pixmap.height() as i32);
        let data = pixmap.data_mut();
        for c in text.chars() {
            let (f, g) = fonts.glyph(c);
            let scale = Fonts::scale(f, size);
            let glyph = g.with_scale_and_position(scale, point(pen, baseline));
            pen += f.as_scaled(scale).h_advance(g);
            let Some(outline) = f.outline_glyph(glyph) else { continue };
            let b = outline.px_bounds();
            outline.draw(|gx, gy, cov| {
                let px = b.min.x as i32 + gx as i32;
                let py = b.min.y as i32 + gy as i32;
                if px < 0 || py < 0 || px >= w || py >= h {
                    return;
                }
                let a = rgba[3] * cov.min(1.0);
                let i = ((py * w + px) * 4) as usize;
                for (k, &v) in rgba[..3].iter().enumerate() {
                    data[i + k] = (v * a * 255.0 + data[i + k] as f32 * (1.0 - a)).round() as u8;
                }
                data[i + 3] = (a * 255.0 + data[i + 3] as f32 * (1.0 - a)).round() as u8;
            });
        }
        start + width
    }
}
