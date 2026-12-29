//! The settings file, `home/settings`: one `name=value` per line. Unknown or damaged lines
//! are ignored, so an older system can read a newer file.
use crate::abi::{ZONE_MAX, ZONE_MIN};

pub const PATH: &str = "home/settings";
/// Longest file read or written. Every possible set of settings fits.
pub const SIZE: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Minutes east of UTC.
    pub zone: i32,
    /// 12 or 24.
    pub hours: u32,
    /// Seconds by which the time set by hand differs from the machine's clock.
    pub shift: i32,
}

impl Default for Settings {
    /// East Africa Time, 24-hour.
    fn default() -> Self {
        Settings {
            zone: 180,
            hours: 24,
            shift: 0,
        }
    }
}

impl Settings {
    pub fn parse(file: &[u8]) -> Settings {
        let mut s = Settings::default();
        for line in file.split(|&b| b == b'\n') {
            let Ok(line) = core::str::from_utf8(line) else {
                continue;
            };
            match line.split_once('=') {
                Some(("zone", v)) => {
                    if let Ok(z) = v.parse()
                        && (ZONE_MIN..=ZONE_MAX).contains(&z)
                    {
                        s.zone = z;
                    }
                }
                Some(("hours", v)) => {
                    if let Ok(h @ (12 | 24)) = v.parse() {
                        s.hours = h;
                    }
                }
                Some(("shift", v)) => {
                    if let Ok(n) = v.parse() {
                        s.shift = n;
                    }
                }
                _ => {}
            }
        }
        s
    }

    /// The file's contents, written into `out`; returns their length.
    pub fn write(&self, out: &mut [u8; SIZE]) -> usize {
        let text = crate::ui::Text::of(format_args!(
            "zone={}\nhours={}\nshift={}\n",
            self.zone, self.hours, self.shift
        ));
        out[..text.get().len()].copy_from_slice(text.get());
        text.get().len()
    }

    /// Read them from an open file.
    pub fn load(file: usize) -> Settings {
        let mut buf = [0u8; SIZE];
        crate::seek(file, 0);
        let got = crate::read(file, &mut buf).max(0) as usize;
        Settings::parse(&buf[..got.min(SIZE)])
    }
}

/// "UTC+03:00"
pub fn zone_name(zone: i32) -> crate::ui::Text {
    let sign = if zone < 0 { '-' } else { '+' };
    let z = zone.unsigned_abs();
    crate::ui::Text::of(format_args!("UTC{sign}{:02}:{:02}", z / 60, z % 60))
}

/// Tell the kernel how the saved settings want the time shown (the defaults if none are
/// saved). `display` must carry `RIGHT_CONTROL`. Returns false if the kernel refused.
pub fn apply(fs: usize, display: usize) -> bool {
    let file = crate::open(fs, PATH, 0);
    let s = if file < 0 {
        Settings::default()
    } else {
        let s = Settings::load(file as usize);
        crate::close(file as usize);
        s
    };
    crate::set_clock(display, s.zone, s.hours, s.shift) == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::{DateTime, date_time, days_in_month, weekday};

    #[test]
    fn settings_survive_a_round_trip_and_ignore_damage() {
        let s = Settings {
            zone: -210,
            hours: 12,
            shift: -86_400,
        };
        let mut buf = [0; SIZE];
        let n = s.write(&mut buf);
        assert_eq!(Settings::parse(&buf[..n]), s);
        assert_eq!(Settings::parse(b""), Settings::default());
        assert_eq!(
            Settings::parse(b"zone=9999\nhours=13\n\xff\nnew=1\n"),
            Settings::default()
        );
        assert_eq!(zone_name(-210).get(), b"UTC-03:30");
        assert_eq!(zone_name(180).get(), b"UTC+03:00");
    }

    #[test]
    fn dates_are_right_around_leap_days() {
        let at = |secs| date_time(secs);
        let day = |year, month, day| DateTime {
            year,
            month,
            day,
            hour: 0,
            minute: 0,
            second: 0,
        };
        assert_eq!(at(0), day(1970, 1, 1));
        assert_eq!(at(951_782_400), day(2000, 2, 29));
        assert_eq!(at(1_767_225_600), day(2026, 1, 1));
        // 2100 is not a leap year.
        assert_eq!(at(4_107_542_400 - 86_400), day(2100, 2, 28));
        assert_eq!(at(4_107_542_400), day(2100, 3, 1));
        assert_eq!((weekday(1970, 1, 1), weekday(2026, 12, 28)), (3, 0));
        assert_eq!(days_in_month(2028, 2), 29);
        assert_eq!(days_in_month(2100, 2), 28);
    }
}
