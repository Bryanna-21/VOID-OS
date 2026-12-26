//! Drawing into a 32-bit `0x00RRGGBB` pixel buffer. Every operation clips. The 5x7 font
//! is our own; lower-case letters are drawn as capitals.

pub struct Canvas<'a> {
    px: &'a mut [u32],
    pub width: usize,
    pub height: usize,
}

/// Width of one character cell at scale 1, including the gap.
pub const CELL: usize = 6;

impl<'a> Canvas<'a> {
    /// `None` if the buffer is smaller than `width * height`.
    pub fn new(px: &'a mut [u32], width: usize, height: usize) -> Option<Self> {
        (width.checked_mul(height)? <= px.len()).then_some(Canvas { px, width, height })
    }

    pub fn pixels(&self) -> &[u32] {
        &self.px[..self.width * self.height]
    }

    pub fn rect(&mut self, x: usize, y: usize, w: usize, h: usize, colour: u32) {
        let right = x.saturating_add(w).min(self.width);
        for row in y.min(self.height)..y.saturating_add(h).min(self.height) {
            if x < right {
                self.px[row * self.width + x..row * self.width + right].fill(colour);
            }
        }
    }

    /// A line of squares `size` pixels wide from `a` to `b` (their centres), only inside
    /// `clip`. Returns the area that may have changed.
    pub fn stroke(
        &mut self,
        a: (usize, usize),
        b: (usize, usize),
        size: usize,
        clip: Rect,
        colour: u32,
    ) -> Option<Rect> {
        let (dx, dy) = (b.0 as isize - a.0 as isize, b.1 as isize - a.1 as isize);
        let steps = dx.unsigned_abs().max(dy.unsigned_abs()).max(1) as isize;
        let half = size / 2;
        for i in 0..=steps {
            let x = (a.0 as isize + dx * i / steps) as usize;
            let y = (a.1 as isize + dy * i / steps) as usize;
            let dot = Rect {
                x: x.saturating_sub(half),
                y: y.saturating_sub(half),
                w: size,
                h: size,
            };
            if let Some(d) = dot.intersect(clip) {
                self.rect(d.x, d.y, d.w, d.h, colour);
            }
        }
        let left = a.0.min(b.0).saturating_sub(half);
        let top = a.1.min(b.1).saturating_sub(half);
        Rect {
            x: left,
            y: top,
            w: a.0.max(b.0) - left + size,
            h: a.1.max(b.1) - top + size,
        }
        .intersect(clip)?
        .intersect(Rect {
            x: 0,
            y: 0,
            w: self.width,
            h: self.height,
        })
    }

    pub fn text(&mut self, x: usize, y: usize, scale: usize, colour: u32, text: &[u8]) {
        for (i, &c) in text.iter().enumerate() {
            let left = x + i * CELL * scale;
            for (row, bits) in glyph(c).iter().enumerate() {
                for col in 0..5 {
                    if bits & (0x10 >> col) != 0 {
                        self.rect(left + col * scale, y + row * scale, scale, scale, colour);
                    }
                }
            }
        }
    }

    /// `text` centred in the box.
    pub fn label(&mut self, b: Rect, scale: usize, colour: u32, text: &[u8]) {
        let w = (text.len() * CELL * scale).saturating_sub(scale);
        let x = b.x + b.w.saturating_sub(w) / 2;
        let y = b.y + b.h.saturating_sub(7 * scale) / 2;
        self.text(x, y, scale, colour, text);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

impl Rect {
    pub fn contains(&self, x: usize, y: usize) -> bool {
        x >= self.x && x - self.x < self.w && y >= self.y && y - self.y < self.h
    }

    pub fn intersect(&self, o: Rect) -> Option<Rect> {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        let right = (self.x + self.w).min(o.x + o.w);
        let bottom = (self.y + self.h).min(o.y + o.h);
        (x < right && y < bottom).then(|| Rect {
            x,
            y,
            w: right - x,
            h: bottom - y,
        })
    }
}

/// Seven rows, bit 4 is the leftmost pixel.
pub fn glyph(c: u8) -> [u8; 7] {
    match c.to_ascii_uppercase() {
        b' ' => [0; 7],
        b'A' => [0x0e, 0x11, 0x11, 0x1f, 0x11, 0x11, 0x11],
        b'B' => [0x1e, 0x11, 0x11, 0x1e, 0x11, 0x11, 0x1e],
        b'C' => [0x0e, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0e],
        b'D' => [0x1e, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1e],
        b'E' => [0x1f, 0x10, 0x10, 0x1e, 0x10, 0x10, 0x1f],
        b'F' => [0x1f, 0x10, 0x10, 0x1e, 0x10, 0x10, 0x10],
        b'G' => [0x0e, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0f],
        b'H' => [0x11, 0x11, 0x11, 0x1f, 0x11, 0x11, 0x11],
        b'I' => [0x0e, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0e],
        b'J' => [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0c],
        b'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        b'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1f],
        b'M' => [0x11, 0x1b, 0x15, 0x15, 0x11, 0x11, 0x11],
        b'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        b'O' => [0x0e, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0e],
        b'P' => [0x1e, 0x11, 0x11, 0x1e, 0x10, 0x10, 0x10],
        b'Q' => [0x0e, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0d],
        b'R' => [0x1e, 0x11, 0x11, 0x1e, 0x14, 0x12, 0x11],
        b'S' => [0x0f, 0x10, 0x10, 0x0e, 0x01, 0x01, 0x1e],
        b'T' => [0x1f, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        b'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0e],
        b'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0a, 0x04],
        b'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1b, 0x11],
        b'X' => [0x11, 0x11, 0x0a, 0x04, 0x0a, 0x11, 0x11],
        b'Y' => [0x11, 0x11, 0x0a, 0x04, 0x04, 0x04, 0x04],
        b'Z' => [0x1f, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1f],
        b'0' => [0x0e, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0e],
        b'1' => [0x04, 0x0c, 0x04, 0x04, 0x04, 0x04, 0x0e],
        b'2' => [0x0e, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1f],
        b'3' => [0x1e, 0x01, 0x01, 0x0e, 0x01, 0x01, 0x1e],
        b'4' => [0x02, 0x06, 0x0a, 0x12, 0x1f, 0x02, 0x02],
        b'5' => [0x1f, 0x10, 0x1e, 0x01, 0x01, 0x11, 0x0e],
        b'6' => [0x06, 0x08, 0x10, 0x1e, 0x11, 0x11, 0x0e],
        b'7' => [0x1f, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        b'8' => [0x0e, 0x11, 0x11, 0x0e, 0x11, 0x11, 0x0e],
        b'9' => [0x0e, 0x11, 0x11, 0x0f, 0x01, 0x02, 0x0c],
        b'.' => [0, 0, 0, 0, 0, 0x0c, 0x0c],
        b',' => [0, 0, 0, 0, 0x0c, 0x04, 0x08],
        b'?' => [0x0e, 0x11, 0x01, 0x02, 0x04, 0, 0x04],
        b'!' => [0x04, 0x04, 0x04, 0x04, 0x04, 0, 0x04],
        b':' => [0, 0x0c, 0x0c, 0, 0x0c, 0x0c, 0],
        b'-' => [0, 0, 0, 0x1f, 0, 0, 0],
        b'+' => [0, 0x04, 0x04, 0x1f, 0x04, 0x04, 0],
        b'*' => [0, 0x11, 0x0a, 0x04, 0x0a, 0x11, 0],
        b'/' => [0x01, 0x01, 0x02, 0x04, 0x08, 0x10, 0x10],
        b'=' => [0, 0, 0x1f, 0, 0x1f, 0, 0],
        b'_' => [0, 0, 0, 0, 0, 0, 0x1f],
        b'<' => [0x02, 0x04, 0x08, 0x10, 0x08, 0x04, 0x02],
        b'(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        b')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        b'[' => [0x0e, 0x08, 0x08, 0x08, 0x08, 0x08, 0x0e],
        b']' => [0x0e, 0x02, 0x02, 0x02, 0x02, 0x02, 0x0e],
        b'>' => [0x08, 0x04, 0x02, 0x01, 0x02, 0x04, 0x08],
        b'#' => [0x0a, 0x0a, 0x1f, 0x0a, 0x1f, 0x0a, 0x0a],
        b'%' => [0x18, 0x19, 0x02, 0x04, 0x08, 0x13, 0x03],
        b'\'' => [0x04, 0x04, 0x08, 0, 0, 0, 0],
        b'"' => [0x0a, 0x0a, 0x0a, 0, 0, 0, 0],
        b';' => [0, 0x0c, 0x0c, 0, 0x0c, 0x04, 0x08],
        // Anything without a shape shows as a box rather than vanishing.
        _ => [0x1f, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1f],
    }
}
