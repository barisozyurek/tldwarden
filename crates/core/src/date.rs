//! Calendar arithmetic, date parsing and local time.

use crate::locales::texts;
use crate::{Locale, Timestamp};
use windows_sys::Win32::Foundation::SYSTEMTIME;
use windows_sys::Win32::System::Time::SystemTimeToTzSpecificLocalTimeEx;

const DAY: i64 = 86_400;

/// Days since 1970-01-01 (proleptic Gregorian).
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

pub fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

fn number(s: &str) -> Option<i64> {
    (!s.is_empty() && s.len() <= 4 && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse().ok())?
}

fn month(s: &str) -> Option<i64> {
    if let Some(n) = number(s) {
        return (s.len() <= 2).then_some(n);
    }
    // Registry dates use English month names.
    texts(Locale::En)
        .months
        .iter()
        .position(|f| s.len() >= 3 && f.get(..s.len()).is_some_and(|p| p.eq_ignore_ascii_case(s)))
        .map(|i| i as i64 + 1)
}

/// ISO 8601, 2027-Aug-22, 14-Sep-2027, dd/mm/yyyy, yyyy.mm.dd and so on.
/// Without a time, noon UTC is used so the local calendar day does not shift.
pub fn parse(text: &str) -> Option<Timestamp> {
    let s = text.trim().trim_end_matches('.');
    if !s.is_ascii() {
        return None;
    }
    let b = s.as_bytes();
    let (date, rest) = if b.len() >= 8 && b[..8].iter().all(u8::is_ascii_digit) {
        ([&s[..4], &s[4..6], &s[6..8]], &s[8..])
    } else {
        // Three fields separated by -, ., / or a space.
        let mut fields = [""; 3];
        let mut rest = s;
        for (i, field) in fields.iter_mut().enumerate() {
            let end = rest
                .find(|c: char| !c.is_ascii_alphanumeric())
                .unwrap_or(rest.len());
            // The ISO 'T'/'Z' is attached to the day field.
            let end = match rest[..end].find(['T', 'Z']) {
                Some(t) if i == 2 && rest[..t].bytes().all(|b| b.is_ascii_digit()) => t,
                _ => end,
            };
            *field = &rest[..end];
            rest = &rest[end..];
            if i < 2 {
                rest = rest.strip_prefix(['-', '.', '/', ' '])?;
            }
        }
        (fields, rest)
    };
    let (y, m, d) = if date[0].len() == 4 {
        (number(date[0])?, month(date[1])?, number(date[2])?)
    } else if date[2].len() == 4 {
        (number(date[2])?, month(date[1])?, number(date[0])?)
    } else {
        return None;
    };
    let days = days_from_civil(y, m, d);
    if !(1970..=9999).contains(&y) || civil_from_days(days) != (y, m, d) {
        return None;
    }
    Some(days * DAY + time_of_day(rest)?)
}

/// The "[T]hh:mm[:ss[.f]][Z|+-hh[:mm]|UTC]" part after the date; returns seconds in UTC.
fn time_of_day(rest: &str) -> Option<i64> {
    let mut s = rest.trim();
    s = s.strip_prefix(['T', 't']).unwrap_or(s).trim();
    let zone_only = |z: &str| matches!(z.trim(), "" | "Z" | "z" | "UTC" | "GMT" | "(UTC)");
    if zone_only(s) {
        return Some(DAY / 2);
    }
    let mut parts = [0i64; 3];
    for (i, part) in parts.iter_mut().enumerate() {
        if i > 0 {
            match s.strip_prefix(':') {
                Some(r) => s = r,
                None if i == 2 => break,
                None => return None,
            }
        }
        *part = number(s.get(..2)?)?;
        s = &s[2..];
    }
    let [h, m, sec] = parts;
    if h > 23 || m > 59 || sec > 60 {
        return None;
    }
    if let Some(r) = s.strip_prefix('.') {
        s = r.trim_start_matches(|c: char| c.is_ascii_digit());
    }
    s = s.trim();
    let mut offset = 0;
    if !zone_only(s) {
        s = s.strip_prefix("UTC").unwrap_or(s);
        let sign = match s.as_bytes().first()? {
            b'+' => 1,
            b'-' => -1,
            _ => return None,
        };
        let z = s[1..].replace(':', "");
        let (oh, om) = match z.len() {
            1 | 2 => (number(&z)?, 0),
            4 => (number(&z[..2])?, number(&z[2..])?),
            _ => return None,
        };
        if oh > 14 || om > 59 {
            return None;
        }
        offset = sign * (oh * 3600 + om * 60);
    }
    Some(h * 3600 + m * 60 + sec - offset)
}

/// Converts a UTC instant to local wall-clock seconds, using the DST rule of that date.
fn to_local(t: Timestamp) -> i64 {
    // A sane range for Win32 limits and overflow.
    let t = t.clamp(0, 250_000_000_000);
    let (y, m, d) = civil_from_days(t.div_euclid(DAY));
    let s = t.rem_euclid(DAY);
    let utc = SYSTEMTIME {
        wYear: y as u16,
        wMonth: m as u16,
        wDayOfWeek: 0,
        wDay: d as u16,
        wHour: (s / 3600) as u16,
        wMinute: (s / 60 % 60) as u16,
        wSecond: (s % 60) as u16,
        wMilliseconds: 0,
    };
    let mut l = SYSTEMTIME::default();
    // SAFETY: both pointers reference valid structs; null = the current time zone.
    if unsafe { SystemTimeToTzSpecificLocalTimeEx(std::ptr::null(), &utc, &mut l) } == 0 {
        return t;
    }
    days_from_civil(l.wYear.into(), l.wMonth.into(), l.wDay.into()) * DAY
        + i64::from(l.wHour) * 3600
        + i64::from(l.wMinute) * 60
        + i64::from(l.wSecond)
}

pub fn days_left(expires: Timestamp, now: Timestamp) -> i64 {
    to_local(expires).div_euclid(DAY) - to_local(now).div_euclid(DAY)
}

pub fn format_date_in(t: Timestamp, locale: Locale) -> String {
    let (y, m, d) = civil_from_days(to_local(t).div_euclid(DAY));
    format!("{d} {} {y}", texts(locale).months[m as usize - 1])
}

/// Like [`format_date_in`] with the month abbreviated, for narrow columns.
pub fn format_date_short_in(t: Timestamp, locale: Locale) -> String {
    let (y, m, d) = civil_from_days(to_local(t).div_euclid(DAY));
    format!("{d} {} {y}", texts(locale).months_short[m as usize - 1])
}

pub fn format_datetime_in(t: Timestamp, locale: Locale) -> String {
    let s = to_local(t).rem_euclid(DAY);
    let date = format_date_in(t, locale);
    format!("{date} {:02}:{:02}", s / 3600, s / 60 % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc(y: i64, m: i64, d: i64, h: i64, min: i64, s: i64) -> i64 {
        days_from_civil(y, m, d) * DAY + h * 3600 + min * 60 + s
    }

    #[test]
    fn civil_round_trip() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        for d in (-1000..100_000).step_by(7) {
            let (y, m, day) = civil_from_days(d);
            assert_eq!(days_from_civil(y, m, day), d);
        }
    }

    #[test]
    fn formats() {
        let noon = utc(2027, 8, 22, 12, 0, 0);
        for s in [
            "2027-Aug-22.",
            "2027-08-22",
            "2027.08.22",
            "2027/08/22",
            "20270822",
            "22-Aug-2027",
            "22.08.2027",
            "22/08/2027",
            "22 August 2027",
            "2027-08-22Z",
        ] {
            assert_eq!(parse(s), Some(noon), "{s}");
        }
        let t = utc(2027, 8, 16, 23, 59, 39);
        for s in [
            "16/08/2027 23:59:39",
            "2027-08-16T23:59:39Z",
            "2027-08-16T23:59:39.000123Z",
            "2027-08-16 23:59:39 UTC",
            "2027-08-17T02:59:39+03:00",
            "2027-08-16T18:59:39-0500",
            "16-Aug-2027 23:59:39",
        ] {
            assert_eq!(parse(s), Some(t), "{s}");
        }
    }

    #[test]
    fn rejects_garbage() {
        for s in [
            "",
            "none",
            "2027",
            "2027-13-01",
            "2027-02-29",
            "22-08-27",
            "2027-08-22 25:00:00",
            "2027-08-22 abc",
            "2027-08-22T10",
            "2027-08-22T10:00:00+99:00",
            "99999999999",
            "a\u{11f}ustos",
            "2027-Xyz-01",
        ] {
            assert_eq!(parse(s), None, "{s}");
        }
    }

    #[test]
    fn local_days_and_text() {
        let now = utc(2026, 12, 30, 12, 0, 0);
        assert_eq!(days_left(now + 10 * DAY, now), 10);
        assert_eq!(days_left(now - 3 * DAY, now), -3);
        assert_eq!(days_left(now, now), 0);
        let noon = utc(2027, 8, 22, 12, 0, 0);
        assert_eq!(format_date_in(noon, Locale::En), "22 August 2027");
        let s = format_datetime_in(utc(2026, 12, 30, 12, 7, 0), Locale::En);
        assert!(
            s.starts_with("30 December 2026 ") && s.ends_with(":07"),
            "{s}"
        );
        assert_eq!(format_date_short_in(noon, Locale::En), "22 Aug 2027");
        assert_eq!(format_date_short_in(noon, Locale::Tr), "22 A\u{11f}u 2027");
        let months: Vec<_> = (1..=12)
            .map(|m| format_date_short_in(utc(2027, m, 15, 12, 0, 0), Locale::Tr))
            .map(|date| date.split(' ').nth(1).unwrap().to_string())
            .collect();
        assert_eq!(
            months.join(" "),
            "Oca \u{15e}ub Mar Nis May Haz Tem A\u{11f}u Eyl Eki Kas Ara"
        );
        // Extreme values must not panic.
        format_date_short_in(i64::MIN, Locale::En);
        format_datetime_in(i64::MAX, Locale::En);
        format_date_in(i64::MIN, Locale::Tr);
        days_left(i64::MAX, i64::MIN);
    }
}
