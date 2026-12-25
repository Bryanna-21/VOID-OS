//! Physical frame allocator over a caller-supplied bitmap (1 bit per 4 KiB frame).

pub const PAGE: u64 = 4096;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum FrameError {
    BitmapTooSmall,
    OutOfRange,
    Unaligned,
    DoubleFree,
}

pub struct FrameAlloc<'a> {
    bits: &'a mut [u64],
    base: u64,
    frames: usize,
    free: usize,
    hint: usize,
}

impl<'a> FrameAlloc<'a> {
    /// `bits` must hold at least `frames` bits. All frames start free.
    pub fn new(bits: &'a mut [u64], base: u64, frames: usize) -> Result<Self, FrameError> {
        if !base.is_multiple_of(PAGE) {
            return Err(FrameError::Unaligned);
        }
        if bits
            .len()
            .checked_mul(64)
            .ok_or(FrameError::BitmapTooSmall)?
            < frames
        {
            return Err(FrameError::BitmapTooSmall);
        }
        for w in bits.iter_mut() {
            *w = u64::MAX; // 1 = used; padding bits stay used.
        }
        let mut a = FrameAlloc {
            bits,
            base,
            frames,
            free: 0,
            hint: 0,
        };
        for i in 0..frames {
            a.set(i, false);
        }
        a.free = frames;
        Ok(a)
    }

    fn get(&self, i: usize) -> bool {
        self.bits[i / 64] >> (i % 64) & 1 == 1
    }

    fn set(&mut self, i: usize, used: bool) {
        if used {
            self.bits[i / 64] |= 1 << (i % 64);
        } else {
            self.bits[i / 64] &= !(1 << (i % 64));
        }
    }

    pub fn free_frames(&self) -> usize {
        self.free
    }

    pub fn total_frames(&self) -> usize {
        self.frames
    }

    /// Allocate `n` physically contiguous frames; returns the physical address.
    pub fn alloc_contig(&mut self, n: usize) -> Option<u64> {
        if n == 0 || n > self.free {
            return None;
        }
        // Two passes: from hint to end, then from start. Runs never wrap.
        for pass in 0..2 {
            let (lo, hi) = if pass == 0 {
                (self.hint, self.frames)
            } else {
                (0, self.frames)
            };
            let mut run = 0usize;
            let mut i = lo;
            while i < hi {
                if self.get(i) {
                    run = 0;
                } else {
                    run += 1;
                    if run == n {
                        let start = i + 1 - n;
                        for j in start..=i {
                            self.set(j, true);
                        }
                        self.free -= n;
                        self.hint = (i + 1) % self.frames.max(1);
                        return Some(self.base + start as u64 * PAGE);
                    }
                }
                i += 1;
            }
            if self.hint == 0 {
                break;
            }
        }
        None
    }

    /// `n` contiguous frames whose physical address is a multiple of `n` frames
    /// (`n` a power of two), as needed for ARMv7 first-level tables.
    pub fn alloc_aligned(&mut self, n: usize) -> Option<u64> {
        if !n.is_power_of_two() || n > self.free {
            return None;
        }
        let skew = (self.base / PAGE) as usize % n;
        let mut i = (n - skew) % n;
        while i + n <= self.frames {
            if (i..i + n).all(|j| !self.get(j)) {
                for j in i..i + n {
                    self.set(j, true);
                }
                self.free -= n;
                return Some(self.base + i as u64 * PAGE);
            }
            i += n;
        }
        None
    }

    pub fn alloc(&mut self) -> Option<u64> {
        self.alloc_contig(1)
    }

    /// Mark a physical range used (kernel image, DTB, MMIO holes inside RAM).
    pub fn reserve(&mut self, addr: u64, len: u64) {
        if len == 0 {
            return;
        }
        let start = addr.saturating_sub(self.base) / PAGE;
        let end = (addr + len - self.base.min(addr + len)).div_ceil(PAGE);
        let end = end.min(self.frames as u64);
        let mut i = start;
        while i < end {
            if !self.get(i as usize) {
                self.set(i as usize, true);
                self.free -= 1;
            }
            i += 1;
        }
    }

    pub fn free_contig(&mut self, addr: u64, n: usize) -> Result<(), FrameError> {
        if !addr.is_multiple_of(PAGE) {
            return Err(FrameError::Unaligned);
        }
        if addr < self.base {
            return Err(FrameError::OutOfRange);
        }
        let start = ((addr - self.base) / PAGE) as usize;
        let end = start.checked_add(n).ok_or(FrameError::OutOfRange)?;
        if n == 0 || end > self.frames {
            return Err(FrameError::OutOfRange);
        }
        if (start..end).any(|i| !self.get(i)) {
            return Err(FrameError::DoubleFree);
        }
        for i in start..end {
            self.set(i, false);
        }
        self.free += n;
        if start < self.hint {
            self.hint = start;
        }
        Ok(())
    }
}
