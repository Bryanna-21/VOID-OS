//! Turns raw pointer events (Linux evdev numbering, as virtio-input delivers them) into
//! touches, and packs a touch into the one register a system call can return.
//! Shared by the kernel and user programs.

const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_ABS: u16 = 3;
const ABS_X: u16 = 0;
const ABS_Y: u16 = 1;
const BTN_LEFT: u16 = 0x110;
const BTN_TOUCH: u16 = 0x14a;
/// Range of absolute coordinates QEMU's tablet reports.
pub const ABS_MAX: u32 = 0x7fff;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Down = 1,
    Move = 2,
    Up = 3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Touch {
    pub phase: Phase,
    pub x: u16,
    pub y: u16,
}

impl Touch {
    /// Never zero, and positive in a 32-bit `isize`. Coordinates use 14 bits each.
    pub fn pack(self) -> usize {
        (self.phase as usize) << 28 | (self.x as usize & 0x3fff) << 14 | (self.y as usize & 0x3fff)
    }
    pub fn unpack(v: usize) -> Option<Touch> {
        let phase = match v >> 28 {
            1 => Phase::Down,
            2 => Phase::Move,
            3 => Phase::Up,
            _ => return None,
        };
        Some(Touch {
            phase,
            x: (v >> 14 & 0x3fff) as u16,
            y: (v & 0x3fff) as u16,
        })
    }
}

/// Touches waiting to be read.
const PENDING: usize = 64;

/// Touches between the device and whoever reads them, and how long the finger has been
/// down, which can be asked without taking any touch away.
pub struct Queue {
    ring: [Touch; PENDING],
    first: usize,
    len: usize,
    /// Where and when the finger came down, and where it is now.
    finger: Option<(u16, u16, u64, u16, u16)>,
}

impl Default for Queue {
    fn default() -> Self {
        Self::new()
    }
}

impl Queue {
    pub const fn new() -> Self {
        Queue {
            ring: [Touch {
                phase: Phase::Up,
                x: 0,
                y: 0,
            }; PENDING],
            first: 0,
            len: 0,
            finger: None,
        }
    }

    /// Add a touch that arrived at time `now`. When nobody is reading, movement is
    /// dropped first, then the oldest touch.
    pub fn push(&mut self, t: Touch, now: u64) {
        match (t.phase, self.finger) {
            (Phase::Down, _) => self.finger = Some((t.x, t.y, now, t.x, t.y)),
            (Phase::Move, Some((x, y, at, ..))) => self.finger = Some((x, y, at, t.x, t.y)),
            (Phase::Up, _) => self.finger = None,
            (Phase::Move, None) => {}
        }
        if self.len == PENDING {
            if t.phase == Phase::Move {
                return;
            }
            self.pop();
        }
        self.ring[(self.first + self.len) % PENDING] = t;
        self.len += 1;
    }

    pub fn pop(&mut self) -> Option<Touch> {
        if self.len == 0 {
            return None;
        }
        let t = self.ring[self.first];
        self.first = (self.first + 1) % PENDING;
        self.len -= 1;
        Some(t)
    }

    /// For how long a finger that came down inside the rectangle `(x, y, w, h)` has been
    /// down, if it is still inside it.
    pub fn held(&self, (x, y, w, h): (u32, u32, u32, u32), now: u64) -> u64 {
        let inside = |px: u16, py: u16| {
            let (px, py) = (u32::from(px), u32::from(py));
            px >= x && px - x < w && py >= y && py - y < h
        };
        match self.finger {
            Some((x0, y0, at, x1, y1)) if inside(x0, y0) && inside(x1, y1) => {
                now.saturating_sub(at)
            }
            _ => 0,
        }
    }
}

/// Collects events until the device says a report is complete.
pub struct Tracker {
    width: u32,
    height: u32,
    x: u16,
    y: u16,
    pressed: bool,
    was_pressed: bool,
    moved: bool,
}

impl Tracker {
    pub const fn new(width: u32, height: u32) -> Self {
        Tracker {
            width,
            height,
            x: 0,
            y: 0,
            pressed: false,
            was_pressed: false,
            moved: false,
        }
    }

    fn scale(value: u32, size: u32) -> u16 {
        (value.min(ABS_MAX) as u64 * size.saturating_sub(1) as u64 / ABS_MAX as u64) as u16
    }

    pub fn event(&mut self, kind: u16, code: u16, value: u32) -> Option<Touch> {
        match (kind, code) {
            (EV_ABS, ABS_X) => {
                self.x = Self::scale(value, self.width);
                self.moved = true;
            }
            (EV_ABS, ABS_Y) => {
                self.y = Self::scale(value, self.height);
                self.moved = true;
            }
            (EV_KEY, BTN_LEFT | BTN_TOUCH) => self.pressed = value != 0,
            (EV_SYN, 0) => {
                let phase = match (self.was_pressed, self.pressed) {
                    (false, true) => Some(Phase::Down),
                    (true, false) => Some(Phase::Up),
                    (true, true) if self.moved => Some(Phase::Move),
                    _ => None,
                };
                self.was_pressed = self.pressed;
                self.moved = false;
                return phase.map(|phase| Touch {
                    phase,
                    x: self.x,
                    y: self.y,
                });
            }
            _ => {}
        }
        None
    }
}
