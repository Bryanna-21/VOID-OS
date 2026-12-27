//! Input events: turning the list of fingers a panel reports into touches that start,
//! move and end, in screen coordinates.
use alloc::vec::Vec;

/// One finger as a panel reports it, in panel coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Contact {
    pub id: u8,
    pub x: u16,
    pub y: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Down,
    Move,
    Up,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Touch {
    pub id: u8,
    pub phase: Phase,
    pub x: u32,
    pub y: u32,
}

/// How panel coordinates map to the screen.
#[derive(Clone, Copy, Debug)]
pub struct Transform {
    /// Largest panel coordinates plus one.
    pub panel: (u16, u16),
    pub screen: (u32, u32),
    /// Applied in this order: swap the axes, then mirror.
    pub swap: bool,
    pub mirror_x: bool,
    pub mirror_y: bool,
}

impl Transform {
    pub fn apply(&self, c: Contact) -> (u32, u32) {
        let (mut x, mut y, mut w, mut h) = (c.x, c.y, self.panel.0, self.panel.1);
        if self.swap {
            (x, y, w, h) = (y, x, h, w);
        }
        let scale = |v: u16, from: u16, to: u32, mirror: bool| {
            let from = u64::from(from.max(1));
            let v = u64::from(v).min(from - 1);
            let at = (v * u64::from(to) / from) as u32;
            if mirror {
                to.saturating_sub(1).saturating_sub(at)
            } else {
                at
            }
        };
        (
            scale(x, w, self.screen.0, self.mirror_x),
            scale(y, h, self.screen.1, self.mirror_y),
        )
    }
}

/// Remembers which fingers are down.
#[derive(Default)]
pub struct Tracker {
    down: Vec<Touch>,
}

impl Tracker {
    /// Compare a new report with the previous one.
    pub fn update(&mut self, transform: &Transform, contacts: &[Contact]) -> Vec<Touch> {
        let mut events = Vec::new();
        let mut now: Vec<Touch> = Vec::new();
        for &c in contacts {
            if now.iter().any(|t| t.id == c.id) {
                continue;
            }
            let (x, y) = transform.apply(c);
            let phase = match self.down.iter().find(|t| t.id == c.id) {
                None => Some(Phase::Down),
                Some(t) if (t.x, t.y) != (x, y) => Some(Phase::Move),
                Some(_) => None,
            };
            let mut touch = Touch {
                id: c.id,
                phase: Phase::Move,
                x,
                y,
            };
            if let Some(phase) = phase {
                events.push(Touch { phase, ..touch });
            }
            touch.phase = Phase::Down;
            now.push(touch);
        }
        for &old in &self.down {
            if !now.iter().any(|t| t.id == old.id) {
                events.push(Touch {
                    phase: Phase::Up,
                    ..old
                });
            }
        }
        self.down = now;
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingers_go_down_move_and_up() {
        let t = Transform {
            panel: (1000, 2000),
            screen: (500, 1000),
            swap: false,
            mirror_x: false,
            mirror_y: true,
        };
        let c = |id, x, y| Contact { id, x, y };
        let mut tracker = Tracker::default();
        let e = tracker.update(&t, &[c(1, 100, 0)]);
        assert_eq!((e[0].phase, e[0].x, e[0].y), (Phase::Down, 50, 999));
        assert!(tracker.update(&t, &[c(1, 100, 0)]).is_empty(), "no change");
        let e = tracker.update(&t, &[c(1, 200, 0), c(2, 5000, 5000)]);
        assert_eq!((e[0].phase, e[1].phase), (Phase::Move, Phase::Down));
        assert_eq!((e[1].x, e[1].y), (499, 0), "clamped to the panel");
        let e = tracker.update(&t, &[]);
        assert_eq!(e.len(), 2);
        assert!(e.iter().all(|t| t.phase == Phase::Up));
        let turned = Transform {
            swap: true,
            mirror_y: false,
            screen: (1000, 500),
            ..t
        };
        assert_eq!(turned.apply(c(0, 100, 1000)), (500, 50));
    }
}
