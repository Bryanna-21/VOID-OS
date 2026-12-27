//! Drawing into a linear framebuffer in the formats display controllers use. Colours are
//! given as 0x00RRGGBB. Everything is clipped.
use crate::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// Bytes B, G, R, unused: a little-endian 0x00RRGGBB word.
    Xrgb8888,
    /// Bytes R, G, B, unused.
    Xbgr8888,
    /// Bytes B, G, R.
    Rgb888,
    Rgb565,
}

impl Format {
    pub fn bytes(self) -> usize {
        match self {
            Format::Xrgb8888 | Format::Xbgr8888 => 4,
            Format::Rgb888 => 3,
            Format::Rgb565 => 2,
        }
    }
    fn pack(self, c: u32) -> [u8; 4] {
        let [b, g, r, _] = c.to_le_bytes();
        match self {
            Format::Xrgb8888 | Format::Rgb888 => [b, g, r, 0],
            Format::Xbgr8888 => [r, g, b, 0],
            Format::Rgb565 => {
                let v = u16::from(r >> 3) << 11 | u16::from(g >> 2) << 5 | u16::from(b >> 3);
                let [low, high] = v.to_le_bytes();
                [low, high, 0, 0]
            }
        }
    }
}

pub struct Framebuffer<'a> {
    memory: &'a mut [u8],
    pub width: u32,
    pub height: u32,
    /// Bytes from one row to the next.
    stride: usize,
    format: Format,
}

impl<'a> Framebuffer<'a> {
    pub fn new(
        memory: &'a mut [u8],
        width: u32,
        height: u32,
        stride: usize,
        format: Format,
    ) -> Result<Self> {
        let row = (width as usize).checked_mul(format.bytes());
        let needed = stride.checked_mul(height as usize);
        match (row, needed) {
            (Some(row), Some(needed)) if row <= stride && needed <= memory.len() => {
                Ok(Framebuffer {
                    memory,
                    width,
                    height,
                    stride,
                    format,
                })
            }
            _ => Err(Error::Invalid),
        }
    }

    pub fn put(&mut self, x: u32, y: u32, colour: u32) {
        if x < self.width && y < self.height {
            let n = self.format.bytes();
            let at = y as usize * self.stride + x as usize * n;
            self.memory[at..at + n].copy_from_slice(&self.format.pack(colour)[..n]);
        }
    }

    pub fn fill(&mut self, x: u32, y: u32, width: u32, height: u32, colour: u32) {
        let right = x.saturating_add(width).min(self.width);
        let bottom = y.saturating_add(height).min(self.height);
        let n = self.format.bytes();
        let pixel = self.format.pack(colour);
        for row in y.min(bottom)..bottom {
            let start = row as usize * self.stride;
            let line =
                &mut self.memory[start + x.min(right) as usize * n..start + right as usize * n];
            for p in line.chunks_exact_mut(n) {
                p.copy_from_slice(&pixel[..n]);
            }
        }
    }

    /// Copy an image of 0x00RRGGBB pixels, `width` per row, with its top left at x, y.
    pub fn blit(&mut self, x: u32, y: u32, image: &[u32], width: u32) {
        if width == 0 {
            return;
        }
        for (row, pixels) in image.chunks_exact(width as usize).enumerate() {
            let Some(to) = u32::try_from(row).ok().and_then(|r| y.checked_add(r)) else {
                return;
            };
            if to >= self.height {
                return;
            }
            let visible = self.width.saturating_sub(x) as usize;
            for (column, &colour) in pixels.iter().take(visible).enumerate() {
                self.put(x + column as u32, to, colour);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_and_clipping() {
        let mut memory = [0xee; 4 * 8];
        let mut f = Framebuffer::new(&mut memory, 3, 4, 8, Format::Rgb565).unwrap();
        f.fill(1, 1, 100, 100, 0xff0000);
        f.put(0, 0, 0x00ff00);
        f.put(3, 0, 0);
        f.blit(2, 0, &[0x0000ff, 0xffffff], 2);
        assert_eq!(memory[..8], [0xe0, 0x07, 0xee, 0xee, 0x1f, 0, 0xee, 0xee]);
        assert_eq!(memory[8..16], [0xee, 0xee, 0, 0xf8, 0, 0xf8, 0xee, 0xee]);
        let mut memory = [0; 8];
        let mut f = Framebuffer::new(&mut memory, 2, 1, 8, Format::Xbgr8888).unwrap();
        f.fill(0, 0, 2, 1, 0x112233);
        assert_eq!(memory, [0x11, 0x22, 0x33, 0, 0x11, 0x22, 0x33, 0]);
        assert!(Framebuffer::new(&mut memory, 3, 1, 8, Format::Xrgb8888).is_err());
        assert!(Framebuffer::new(&mut memory, 2, 2, 8, Format::Xrgb8888).is_err());
    }
}
