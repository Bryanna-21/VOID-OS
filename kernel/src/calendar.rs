//! Dates from a count of seconds since 1 January 1970 (the Gregorian calendar). Pure
//! code, shared by the kernel's filesystems, the apps and the host tests.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateTime {
    pub year: u32,
    /// 1 to 12.
    pub month: u32,
    /// 1 to 31.
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

/// The date and time `secs` after the start of 1970.
pub fn date_time(secs: u64) -> DateTime {
    // Count from 1 March 0000, so that the leap day ends each year.
    let days = secs / 86_400 + 719_468;
    let era = days / 146_097;
    let doe = days % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let rest = secs % 86_400;
    DateTime {
        year: (yoe + era * 400 + u64::from(month <= 2)) as u32,
        month: month as u32,
        day: (doy - (153 * mp + 2) / 5 + 1) as u32,
        hour: (rest / 3600) as u32,
        minute: (rest / 60 % 60) as u32,
        second: (rest % 60) as u32,
    }
}

pub fn days_in_month(year: u32, month: u32) -> u32 {
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    match month {
        2 => 28 + u32::from(leap),
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// 0 for Monday to 6 for Sunday. `year` must be 1970 or later.
pub fn weekday(year: u32, month: u32, day: u32) -> u32 {
    let y = u64::from(year) - u64::from(month <= 2);
    let m = u64::from((month + 9) % 12);
    let yoe = y % 400;
    let doy = (153 * m + 2) / 5 + u64::from(day) - 1;
    let days = y / 400 * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    // 1 January 1970 was a Thursday.
    ((days + 3) % 7) as u32
}
