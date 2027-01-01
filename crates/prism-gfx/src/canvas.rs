use crate::dsl::Color;
use fontdue::{Font, FontSettings, Metrics};
use prism_hal::{DISPLAY_HEIGHT, DISPLAY_WIDTH, FRAMEBUFFER_RGBA_LEN};
use std::collections::HashMap;

static FONT_REGULAR_BYTES: &[u8] = include_bytes!("../assets/DejaVuSans.ttf");
static FONT_BOLD_BYTES: &[u8] = include_bytes!("../assets/DejaVuSans-Bold.ttf");
static FONT_MONO_BYTES: &[u8] = include_bytes!("../assets/DejaVuSansMono.ttf");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FontFace {
    Regular,
    Bold,
    Mono,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct GlyphKey {
    face: FontFace,
    ch: char,
    px_tenths: u32,
}

pub struct FontAtlas {
    regular: Font,
    bold: Font,
    mono: Font,
    cache: HashMap<GlyphKey, (Metrics, Vec<u8>)>,
}

impl Default for FontAtlas {
    fn default() -> Self {
        Self::new()
    }
}

impl FontAtlas {
    pub fn new() -> Self {
        let regular = Font::from_bytes(FONT_REGULAR_BYTES, FontSettings::default())
            .expect("embedded DejaVuSans.ttf must be valid");
        let bold = Font::from_bytes(FONT_BOLD_BYTES, FontSettings::default())
            .expect("embedded DejaVuSans-Bold.ttf must be valid");
        let mono = Font::from_bytes(FONT_MONO_BYTES, FontSettings::default())
            .expect("embedded DejaVuSansMono.ttf must be valid");
        Self {
            regular,
            bold,
            mono,
            cache: HashMap::new(),
        }
    }

    pub fn rasterize(&mut self, face: FontFace, ch: char, size: f32) -> &(Metrics, Vec<u8>) {
        let px_tenths = (size.clamp(8.0, 128.0) * 10.0) as u32;
        let key = GlyphKey {
            face,
            ch,
            px_tenths,
        };
        if !self.cache.contains_key(&key) {
            let font = match face {
                FontFace::Regular => &self.regular,
                FontFace::Bold => &self.bold,
                FontFace::Mono => &self.mono,
            };
            // Cap cache growth on memory-constrained XE-B (1 GB).
            if self.cache.len() > 2048 {
                self.cache.clear();
            }
            let entry = font.rasterize(ch, px_tenths as f32 / 10.0);
            self.cache.insert(key, entry);
        }
        self.cache.get(&key).unwrap()
    }

    pub fn measure_text(&mut self, text: &str, size: f32, face: FontFace) -> f32 {
        let mut width = 0.0f32;
        for ch in text.chars() {
            let (m, _) = self.rasterize(face, ch, size);
            width += m.advance_width;
        }
        width
    }
}

pub struct Canvas {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

impl Default for Canvas {
    fn default() -> Self {
        Self::new()
    }
}

impl Canvas {
    pub fn new() -> Self {
        let mut rgba = vec![0u8; FRAMEBUFFER_RGBA_LEN];
        for px in rgba.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        Self {
            width: DISPLAY_WIDTH,
            height: DISPLAY_HEIGHT,
            rgba,
        }
    }

    pub fn clear(&mut self, color: Color) {
        for px in self.rgba.as_chunks_mut::<4>().0 {
            px[0] = color.r;
            px[1] = color.g;
            px[2] = color.b;
            px[3] = 255;
        }
    }

    #[inline]
    pub fn blend_pixel(&mut self, x: i32, y: i32, color: Color) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let idx = ((y as usize) * self.width + (x as usize)) * 4;
        if color.a == 255 {
            self.rgba[idx] = color.r;
            self.rgba[idx + 1] = color.g;
            self.rgba[idx + 2] = color.b;
            self.rgba[idx + 3] = 255;
        } else if color.a > 0 {
            let a = color.a as u32;
            let inv = 255 - a;
            self.rgba[idx] = ((color.r as u32 * a + self.rgba[idx] as u32 * inv) / 255) as u8;
            self.rgba[idx + 1] =
                ((color.g as u32 * a + self.rgba[idx + 1] as u32 * inv) / 255) as u8;
            self.rgba[idx + 2] =
                ((color.b as u32 * a + self.rgba[idx + 2] as u32 * inv) / 255) as u8;
            self.rgba[idx + 3] = 255;
        }
    }

    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: Color) {
        if w <= 0 || h <= 0 {
            return;
        }
        let x0 = x.max(0);
        let y0 = y.max(0);
        let x1 = (x + w).min(self.width as i32);
        let y1 = (y + h).min(self.height as i32);
        for py in y0..y1 {
            for px in x0..x1 {
                self.blend_pixel(px, py, color);
            }
        }
    }

    pub fn stroke_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: Color, thickness: i32) {
        let t = thickness.max(1);
        self.fill_rect(x, y, w, t, color);
        self.fill_rect(x, y + h - t, w, t, color);
        self.fill_rect(x, y, t, h, color);
        self.fill_rect(x + w - t, y, t, h, color);
    }

    pub fn fill_round_rect(&mut self, x: i32, y: i32, w: i32, h: i32, radius: i32, color: Color) {
        if w <= 0 || h <= 0 {
            return;
        }
        let r = radius.max(0).min(w / 2).min(h / 2);
        if r == 0 {
            self.fill_rect(x, y, w, h, color);
            return;
        }
        // Center bands
        self.fill_rect(x + r, y, w - 2 * r, h, color);
        self.fill_rect(x, y + r, r, h - 2 * r, color);
        self.fill_rect(x + w - r, y + r, r, h - 2 * r, color);
        // Four rounded corners
        let r_sq = (r * r) as f32;
        for dy in 0..r {
            for dx in 0..r {
                let fx = (r - 1 - dx) as f32 + 0.5;
                let fy = (r - 1 - dy) as f32 + 0.5;
                if fx * fx + fy * fy <= r_sq {
                    self.blend_pixel(x + dx, y + dy, color);
                    self.blend_pixel(x + w - 1 - dx, y + dy, color);
                    self.blend_pixel(x + dx, y + h - 1 - dy, color);
                    self.blend_pixel(x + w - 1 - dx, y + h - 1 - dy, color);
                }
            }
        }
    }

    pub fn stroke_round_rect(&mut self, x: i32, y: i32, w: i32, h: i32, radius: i32, color: Color) {
        let r = radius.max(0).min(w / 2).min(h / 2);
        self.fill_rect(x + r, y, w - 2 * r, 1, color);
        self.fill_rect(x + r, y + h - 1, w - 2 * r, 1, color);
        self.fill_rect(x, y + r, 1, h - 2 * r, color);
        self.fill_rect(x + w - 1, y + r, 1, h - 2 * r, color);
        for dy in 0..=r {
            for dx in 0..=r {
                let fx = (r - dx) as f32;
                let fy = (r - dy) as f32;
                let dist = (fx * fx + fy * fy).sqrt();
                if (dist - r as f32).abs() <= 0.7 {
                    self.blend_pixel(x + dx, y + dy, color);
                    self.blend_pixel(x + w - 1 - dx, y + dy, color);
                    self.blend_pixel(x + dx, y + h - 1 - dy, color);
                    self.blend_pixel(x + w - 1 - dx, y + h - 1 - dy, color);
                }
            }
        }
    }

    pub fn fill_circle(&mut self, cx: i32, cy: i32, r: i32, color: Color) {
        if r <= 0 {
            return;
        }
        let r_sq = r * r;
        for dy in -r..=r {
            for dx in -r..=r {
                if dx * dx + dy * dy <= r_sq {
                    self.blend_pixel(cx + dx, cy + dy, color);
                }
            }
        }
    }

    pub fn draw_circle(&mut self, cx: i32, cy: i32, r: i32, color: Color) {
        if r <= 0 {
            return;
        }
        for dy in -r..=r {
            for dx in -r..=r {
                let dist = ((dx * dx + dy * dy) as f32).sqrt();
                if (dist - r as f32).abs() <= 0.75 {
                    self.blend_pixel(cx + dx, cy + dy, color);
                }
            }
        }
    }

    pub fn draw_line(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, color: Color, thickness: i32) {
        let mut x = x0;
        let mut y = y0;
        let dx = (x1 - x0).abs();
        let dy = -(y1 - y0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let sy = if y0 < y1 { 1 } else { -1 };
        let mut err = dx + dy;
        let half = (thickness.max(1) - 1) / 2;

        loop {
            if half == 0 {
                self.blend_pixel(x, y, color);
            } else {
                self.fill_rect(x - half, y - half, thickness.max(1), thickness.max(1), color);
            }
            if x == x1 && y == y1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x += sx;
            }
            if e2 <= dx {
                err += dx;
                y += sy;
            }
        }
    }

    pub fn draw_progress_bar(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        value: f32,
        accent: Color,
    ) {
        let clamped = value.clamp(0.0, 1.0);
        let r = h / 2;
        self.fill_round_rect(x, y, w, h, r, Color::SURFACE_HI);
        let fill_w = ((w as f32) * clamped) as i32;
        if fill_w > 0 {
            self.fill_round_rect(x, y, fill_w.max(r * 2).min(w), h, r, accent);
        }
    }

    pub fn draw_bitmap_rgba(&mut self, x: i32, y: i32, w: u32, h: u32, data: &[u8]) {
        let expected = (w as usize) * (h as usize) * 4;
        if data.len() < expected {
            return;
        }
        for row in 0..h as i32 {
            for col in 0..w as i32 {
                let idx = ((row as usize) * (w as usize) + (col as usize)) * 4;
                self.blend_pixel(
                    x + col,
                    y + row,
                    Color::rgba(data[idx], data[idx + 1], data[idx + 2], data[idx + 3]),
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_text(
        &mut self,
        atlas: &mut FontAtlas,
        x: i32,
        y: i32,
        text: &str,
        size: f32,
        color: Color,
        face: FontFace,
    ) -> i32 {
        let ascent = size * 0.85;
        let baseline = y as f32 + ascent;
        let mut cursor_x = x as f32;
        for ch in text.chars() {
            let (metrics, bitmap) = atlas.rasterize(face, ch, size);
            let gx = cursor_x.round() as i32 + metrics.xmin;
            let gy = (baseline - metrics.height as f32 - metrics.ymin as f32).round() as i32;
            for row in 0..metrics.height {
                for col in 0..metrics.width {
                    let cov = bitmap[row * metrics.width + col];
                    if cov > 0 {
                        let alpha = ((cov as u32 * color.a as u32) / 255) as u8;
                        self.blend_pixel(
                            gx + col as i32,
                            gy + row as i32,
                            Color::rgba(color.r, color.g, color.b, alpha),
                        );
                    }
                }
            }
            cursor_x += metrics.advance_width;
        }
        cursor_x.round() as i32
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_wrapped(
        &mut self,
        atlas: &mut FontAtlas,
        x: i32,
        y: i32,
        max_w: i32,
        max_lines: usize,
        text: &str,
        size: f32,
        color: Color,
        face: FontFace,
    ) -> i32 {
        let line_h = (size * 1.28).round() as i32;
        let mut cy = y;
        let mut drawn = 0usize;

        for para in text.split('\n') {
            if drawn >= max_lines {
                break;
            }
            if para.trim().is_empty() {
                cy += line_h / 2;
                drawn += 1;
                continue;
            }
            let mut line = String::new();
            for word in para.split_whitespace() {
                let candidate = if line.is_empty() {
                    word.to_string()
                } else {
                    format!("{line} {word}")
                };
                if atlas.measure_text(&candidate, size, face) <= max_w as f32 || line.is_empty() {
                    line = candidate;
                } else {
                    self.draw_text(atlas, x, cy, &line, size, color, face);
                    cy += line_h;
                    drawn += 1;
                    if drawn >= max_lines {
                        return cy;
                    }
                    line = word.to_string();
                }
            }
            if !line.is_empty() && drawn < max_lines {
                self.draw_text(atlas, x, cy, &line, size, color, face);
                cy += line_h;
                drawn += 1;
            }
        }
        cy
    }

    pub fn draw_icon(&mut self, name: &str, x: i32, y: i32, size: i32, color: Color) {
        let s = size.max(10);
        let cx = x + s / 2;
        let cy = y + s / 2;
        match name.trim().to_ascii_lowercase().as_str() {
            "wifi" => {
                self.fill_circle(cx, y + s - 3, (s / 10).max(2), color);
                for (r, dy) in [(s / 3, 2), (s / 2, 0)] {
                    for deg in -45..=45 {
                        let rad = (deg as f32).to_radians();
                        let px = cx + (rad.sin() * r as f32).round() as i32;
                        let py = y + s - 4 - (rad.cos() * (r as f32 + dy as f32)).round() as i32;
                        self.fill_rect(px, py, 2, 2, color);
                    }
                }
            }
            "battery" => {
                let bw = (s as f32 * 0.85) as i32;
                let bh = (s as f32 * 0.55) as i32;
                let by = cy - bh / 2;
                self.stroke_rect(x, by, bw, bh, color, 2);
                self.fill_rect(x + bw, cy - bh / 4, 3, bh / 2, color);
            }
            "bolt" => {
                self.draw_line(cx + 2, y + 2, cx - 3, cy, color, 2);
                self.draw_line(cx - 3, cy, cx + 2, cy, color, 2);
                self.draw_line(cx + 2, cy, cx - 2, y + s - 2, color, 2);
            }
            "thermal" => {
                self.fill_circle(cx, y + s - 5, 4, color);
                self.fill_rect(cx - 2, y + 3, 4, s - 8, color);
            }
            "clock" | "timer" => {
                self.draw_circle(cx, cy, s / 2 - 2, color);
                self.draw_line(cx, cy, cx, cy - s / 4, color, 2);
                self.draw_line(cx, cy, cx + s / 4, cy + 1, color, 2);
            }
            "bell" | "notify" => {
                self.fill_round_rect(cx - s / 4, y + 3, s / 2, s - 8, 4, color);
                self.fill_rect(cx - s / 3, y + s - 6, (s * 2) / 3, 2, color);
                self.fill_circle(cx, y + s - 2, 2, color);
            }
            "note" | "notes" => {
                self.stroke_round_rect(x + 2, y + 2, s - 4, s - 4, 3, color);
                self.fill_rect(x + 5, y + 6, s - 10, 2, color);
                self.fill_rect(x + 5, y + 10, s - 10, 2, color);
                self.fill_rect(x + 5, y + 14, s - 14, 2, color);
            }
            "settings" | "gear" => {
                self.draw_circle(cx, cy, s / 3, color);
                self.draw_circle(cx, cy, s / 6, color);
                self.fill_rect(cx - 1, y + 1, 3, 4, color);
                self.fill_rect(cx - 1, y + s - 5, 3, 4, color);
                self.fill_rect(x + 1, cy - 1, 4, 3, color);
                self.fill_rect(x + s - 5, cy - 1, 4, 3, color);
            }
            "alert" | "warn" => {
                let top_y = y + 2;
                let bot_y = y + s - 2;
                self.draw_line(cx, top_y, x + 2, bot_y, color, 2);
                self.draw_line(cx, top_y, x + s - 2, bot_y, color, 2);
                self.draw_line(x + 2, bot_y, x + s - 2, bot_y, color, 2);
                self.fill_rect(cx - 1, cy - 2, 2, s / 4, color);
                self.fill_rect(cx - 1, bot_y - 5, 2, 2, color);
            }
            "camera" => {
                self.stroke_round_rect(x + 1, y + 5, s - 2, s - 7, 3, color);
                self.fill_rect(cx - 4, y + 2, 8, 3, color);
                self.draw_circle(cx, cy + 2, s / 5, color);
            }
            "code" | "sdk" => {
                self.draw_line(x + 6, y + 5, x + 2, cy, color, 2);
                self.draw_line(x + 2, cy, x + 6, y + s - 5, color, 2);
                self.draw_line(x + s - 6, y + 5, x + s - 2, cy, color, 2);
                self.draw_line(x + s - 2, cy, x + s - 6, y + s - 5, color, 2);
            }
            "mute" => {
                self.draw_line(x + 3, y + 3, x + s - 3, y + s - 3, color, 2);
                self.draw_circle(cx, cy, s / 3, color);
            }
            _ => {
                self.fill_round_rect(x + 3, y + 3, s - 6, s - 6, 4, color);
            }
        }
    }
}
