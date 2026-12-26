//! The last lines of kernel output, kept so that they can be shown on the screen.

pub const LINES: usize = 32;
pub const COLUMNS: usize = 72;

pub struct TextLog {
    text: [[u8; COLUMNS]; LINES],
    len: [u8; LINES],
    /// Line being written.
    at: usize,
    /// Lines started so far, at most `LINES`.
    used: usize,
}

impl Default for TextLog {
    fn default() -> Self {
        Self::new()
    }
}

impl TextLog {
    pub const fn new() -> Self {
        TextLog {
            text: [[0; COLUMNS]; LINES],
            len: [0; LINES],
            at: 0,
            used: 1,
        }
    }

    /// Append bytes. Lines longer than `COLUMNS` continue on the next one.
    pub fn push(&mut self, bytes: &[u8]) {
        for &b in bytes {
            if b == b'\n' {
                self.newline();
            } else if b != b'\r' {
                if self.len[self.at] as usize == COLUMNS {
                    self.newline();
                }
                self.text[self.at][self.len[self.at] as usize] = b;
                self.len[self.at] += 1;
            }
        }
    }

    fn newline(&mut self) {
        self.at = (self.at + 1) % LINES;
        self.len[self.at] = 0;
        self.used = (self.used + 1).min(LINES);
    }

    /// Call `row` with what fits on a screen `width` characters wide and `height` rows
    /// high: the newest output, long lines wrapped, top to bottom.
    pub fn rows(&self, width: usize, height: usize, mut row: impl FnMut(usize, &[u8])) {
        if width == 0 {
            return;
        }
        let pieces = |line: &[u8]| line.len().div_ceil(width).max(1);
        let total: usize = self.last(LINES).map(pieces).sum();
        let skip = total.saturating_sub(height);
        let all = self.last(LINES).flat_map(|line| {
            (0..pieces(line)).map(move |i| &line[i * width..line.len().min((i + 1) * width)])
        });
        for (n, piece) in all.skip(skip).enumerate() {
            row(n, piece);
        }
    }

    /// The newest `count` lines, oldest first. An unfinished empty line is left out.
    pub fn last(&self, count: usize) -> impl Iterator<Item = &[u8]> {
        let open = usize::from(self.len[self.at] == 0);
        let count = count.min(self.used - open);
        let first = self.at + LINES + 1 - open - count;
        (0..count).map(move |i| {
            let n = (first + i) % LINES;
            &self.text[n][..self.len[n] as usize]
        })
    }
}
