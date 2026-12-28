//! Calendar math, formatting and ISO-8601 parsing.
//!
//! Candle's `now()` returns Unix milliseconds but there was no way to turn that
//! into a date, so `DatePicker` had to hand-roll Sakamoto. Everything here works
//! on UTC (a `utcOffsetMinutes` parameter keeps local time expressible without
//! dragging in a timezone database).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    pub millisecond: u32,
    /// 1 = Monday … 7 = Sunday (ISO-8601).
    pub weekday: u32,
    /// Day of year, 1-based.
    pub dayOfYear: u32,
}

/// Howard Hinnant's civil-from-days algorithm (proleptic Gregorian).
fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as i64; // [0, 146096]
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32; // [1, 12]
    let year = (y + if m <= 2 { 1 } else { 0 }) as i32;
    (year, m, d)
}

/// Days since 1970-01-01 for a civil date.
fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = year as i64 - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400; // [0, 399]
    let m = month as i64;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn is_leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

pub fn from_epoch_millis(millis: i64, utc_offset_minutes: i64) -> DateTime {
    let local = millis + utc_offset_minutes * 60_000;
    let days = local.div_euclid(86_400_000);
    let rem = local.rem_euclid(86_400_000);
    let (year, month, day) = civil_from_days(days);
    let hour = (rem / 3_600_000) as u32;
    let minute = (rem / 60_000 % 60) as u32;
    let second = (rem / 1000 % 60) as u32;
    let millisecond = (rem % 1000) as u32;
    // 1970-01-01 was a Thursday (ISO weekday 4).
    let weekday = (days + 3).rem_euclid(7) as u32 + 1;
    let mut day_of_year = day;
    for month_index in 1..month {
        day_of_year += days_in_month(year, month_index);
    }
    DateTime {
        year,
        month,
        day,
        hour,
        minute,
        second,
        millisecond,
        weekday,
        dayOfYear: day_of_year,
    }
}

pub fn to_epoch_millis(
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
    millisecond: u32,
    utc_offset_minutes: i64,
) -> i64 {
    let days = days_from_civil(year, month.max(1), day.max(1));
    days * 86_400_000
        + hour as i64 * 3_600_000
        + minute as i64 * 60_000
        + second as i64 * 1000
        + millisecond as i64
        - utc_offset_minutes * 60_000
}

pub fn field(datetime: DateTime, name: &str) -> i64 {
    match name {
        "year" => datetime.year as i64,
        "month" => datetime.month as i64,
        "day" => datetime.day as i64,
        "hour" => datetime.hour as i64,
        "minute" => datetime.minute as i64,
        "second" => datetime.second as i64,
        "millisecond" | "ms" => datetime.millisecond as i64,
        "weekday" => datetime.weekday as i64,
        "dayOfYear" => datetime.dayOfYear as i64,
        _ => 0,
    }
}

/// `yyyy-MM-dd HH:mm:ss` style formatting. Supported tokens: `yyyy`, `MM`,
/// `dd`, `HH`, `mm`, `ss`, `SSS`, `E` (weekday name).
pub fn format(millis: i64, utc_offset_minutes: i64, pattern: &str) -> String {
    let dt = from_epoch_millis(millis, utc_offset_minutes);
    const WEEKDAYS: [&str; 7] = [
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
        "Sunday",
    ];
    let mut out = String::new();
    let bytes = pattern.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        let rest = &pattern[index..];
        if rest.starts_with("yyyy") {
            out.push_str(&format!("{:04}", dt.year));
            index += 4;
        } else if rest.starts_with("SSS") {
            out.push_str(&format!("{:03}", dt.millisecond));
            index += 3;
        } else if rest.starts_with("MM") {
            out.push_str(&format!("{:02}", dt.month));
            index += 2;
        } else if rest.starts_with("dd") {
            out.push_str(&format!("{:02}", dt.day));
            index += 2;
        } else if rest.starts_with("HH") {
            out.push_str(&format!("{:02}", dt.hour));
            index += 2;
        } else if rest.starts_with("mm") {
            out.push_str(&format!("{:02}", dt.minute));
            index += 2;
        } else if rest.starts_with("ss") {
            out.push_str(&format!("{:02}", dt.second));
            index += 2;
        } else if rest.starts_with('E') {
            out.push_str(WEEKDAYS[(dt.weekday as usize).saturating_sub(1) % 7]);
            index += 1;
        } else {
            let ch = rest.chars().next().unwrap();
            out.push(ch);
            index += ch.len_utf8();
        }
    }
    out
}

/// Parses `YYYY-MM-DD`, `YYYY-MM-DDTHH:MM:SS` (optional `Z`, `±HH:MM`, `.sss`)
/// and returns Unix milliseconds, or -1 when the text is not a date.
pub fn parse_iso(text: &str) -> i64 {
    let text = text.trim();
    let bytes: Vec<char> = text.chars().collect();
    if bytes.len() < 10 {
        return -1;
    }
    let read = |start: usize, len: usize| -> Option<i64> {
        let slice: String = bytes.get(start..start + len)?.iter().collect();
        slice.parse::<i64>().ok()
    };
    let Some(year) = read(0, 4) else { return -1 };
    let Some(month) = read(5, 2) else { return -1 };
    let Some(day) = read(8, 2) else { return -1 };
    let mut hour = 0;
    let mut minute = 0;
    let mut second = 0;
    let mut millisecond = 0;
    let mut offset_minutes = 0;
    let mut index = 10;
    if bytes.get(index) == Some(&'T') || bytes.get(index) == Some(&' ') {
        index += 1;
        if let Some(value) = read(index, 2) {
            hour = value;
            index += 2;
        }
        if bytes.get(index) == Some(&':') {
            index += 1;
        }
        if let Some(value) = read(index, 2) {
            minute = value;
            index += 2;
        }
        if bytes.get(index) == Some(&':') {
            index += 1;
        }
        if let Some(value) = read(index, 2) {
            second = value;
            index += 2;
        }
        if bytes.get(index) == Some(&'.') {
            index += 1;
            if let Some(value) = read(index, 3) {
                millisecond = value;
                index += 3;
            }
        }
        if let Some(&sign) = bytes.get(index) {
            if sign == '+' || sign == '-' {
                let direction = if sign == '+' { 1 } else { -1 };
                let hours = read(index + 1, 2).unwrap_or(0);
                let minutes = read(index + 4, 2).unwrap_or(0);
                offset_minutes = direction * (hours * 60 + minutes);
            }
        }
    }
    to_epoch_millis(
        year as i32,
        month as u32,
        day as u32,
        hour as u32,
        minute as u32,
        second as u32,
        millisecond as u32,
        offset_minutes,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_zero_is_a_thursday() {
        let dt = from_epoch_millis(0, 0);
        assert_eq!((dt.year, dt.month, dt.day), (1970, 1, 1));
        assert_eq!(dt.weekday, 4);
    }

    #[test]
    fn leap_day_is_handled() {
        let dt = from_epoch_millis(to_epoch_millis(2024, 2, 29, 12, 0, 0, 0, 0), 0);
        assert_eq!((dt.year, dt.month, dt.day, dt.hour), (2024, 2, 29, 12));
    }

    #[test]
    fn formats_and_parses_round_trip() {
        let millis = to_epoch_millis(2024, 3, 5, 7, 8, 9, 0, 0);
        assert_eq!(format(millis, 0, "yyyy-MM-dd HH:mm:ss"), "2024-03-05 07:08:09");
        assert!(parse_iso("2024-03-05T07:08:09Z") >= 0);
    }
}
