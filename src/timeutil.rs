use chrono::{DateTime, Datelike, NaiveDate, NaiveDateTime, Utc};

/// Local timezone offset (seconds east of UTC), read once from the system clock at startup.
/// Override with env `UP_TZ_OFFSET_SEC`. Tests use a fixed UTC+3 so results are machine-independent.
#[cfg(test)]
pub fn tz_offset() -> i64 {
    10_800
}

#[cfg(not(test))]
pub fn tz_offset() -> i64 {
    static OFF: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *OFF.get_or_init(|| {
        std::env::var("UP_TZ_OFFSET_SEC")
            .ok()
            .and_then(|v| v.trim().parse::<i64>().ok())
            .unwrap_or_else(|| chrono::Local::now().offset().local_minus_utc() as i64)
    })
}

/// Local day starts at 05:00.
pub const DAY_START_HOUR: i64 = 5;

/// Days from 0001-01-01 CE to 1970-01-01 (matches `NaiveDate::from_ymd_opt(1970, 1, 1).num_days_from_ce()`).
const UNIX_EPOCH_CE_DAYS: i32 = 719_163;

/// Shift in seconds so that `floor((ep - shift) / 86400)` yields the day index since 1970-01-01.
/// For UTC+3 (10800) and 05:00 day start: `5*3600 - 10800 = 7200.0`.
#[inline]
pub fn day_shift_sec(tz_offset_sec: i64) -> f64 {
    (DAY_START_HOUR * 3600 - tz_offset_sec) as f64
}

/// Convert a day index (days since 1970-01-01) to `YYYY-MM-DD`.
pub fn day_key_from_dk(dk: i64) -> String {
    let ce_days = UNIX_EPOCH_CE_DAYS
        .checked_add(dk as i32)
        .expect("day index out of range");
    let d = NaiveDate::from_num_days_from_ce_opt(ce_days).expect("invalid date from day index");
    d.format("%Y-%m-%d").to_string()
}

/// Day index (days since 1970-01-01) for a Unix timestamp.
#[inline]
pub fn day_dk_from_ts(ep: f64, tz_offset_sec: i64) -> i64 {
    let shift = day_shift_sec(tz_offset_sec);
    ((ep - shift) / 86400.0).floor() as i64
}

/// Local day string (`YYYY-MM-DD`) for a Unix timestamp.
pub fn day_key_from_ts(ep: f64, tz_offset_sec: i64) -> String {
    day_key_from_dk(day_dk_from_ts(ep, tz_offset_sec))
}

/// Start and end Unix timestamps `[start, start + 86400)` for a `YYYY-MM-DD` day string.
#[allow(dead_code)]
pub fn day_bounds(day_str: &str, tz_offset_sec: i64) -> Option<(f64, f64)> {
    let d = NaiveDate::parse_from_str(day_str.trim(), "%Y-%m-%d").ok()?;
    let dk = (d.num_days_from_ce() - UNIX_EPOCH_CE_DAYS) as i64;
    let start = dk as f64 * 86400.0 + day_shift_sec(tz_offset_sec);
    Some((start, start + 86400.0))
}

/// Today's local day string (`YYYY-MM-DD`).
pub fn today_key(now_ts: Option<f64>, tz_offset_sec: i64) -> String {
    let ts = now_ts.unwrap_or_else(now_unix_f64);
    day_key_from_ts(ts, tz_offset_sec)
}

/// Current Unix timestamp in seconds (f64).
pub fn now_unix_f64() -> f64 {
    let now = Utc::now();
    dt_to_timestamp_f64(now.timestamp(), now.timestamp_subsec_nanos())
}

/// Python-compatible round-half-to-even to i64.
#[inline]
pub fn py_round_i64(x: f64) -> i64 {
    x.round_ties_even() as i64
}

/// Format Unix timestamp `ep` as `"HH:MM"` in the given fixed UTC offset.
pub fn format_hhmm(ep: f64, tz_offset_sec: i64) -> String {
    let local_sec = (ep.floor() as i64) + tz_offset_sec;
    let sec_of_day = local_sec.rem_euclid(86400);
    let hh = sec_of_day / 3600;
    let mm = (sec_of_day % 3600) / 60;
    format!("{hh:02}:{mm:02}")
}

/// Validate a `YYYY-MM-DD` date string.
pub fn parse_day_date(day_str: &str) -> Option<NaiveDate> {
    let s = day_str.trim().trim_start_matches('\u{feff}').trim();
    if s.len() != 10 {
        return None;
    }
    NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()
}

/// Shift a `YYYY-MM-DD` date string by `delta_days` days.
pub fn shift_day_str(day_str: &str, delta_days: i64) -> Option<String> {
    let d = parse_day_date(day_str)?;
    let shifted = d + chrono::Duration::days(delta_days);
    Some(shifted.format("%Y-%m-%d").to_string())
}

/// Format a `NaiveDate` as `YYYY-MM-DD`.
pub fn format_day_date(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

/// Supported period granularities for `/api/period`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeriodKind {
    Week,
    Month,
}

impl PeriodKind {
    /// Parse `"week"` or `"month"` (strips UTF-8 BOM, trims spaces, ASCII case-insensitive).
    pub fn parse(raw: &str) -> Option<Self> {
        let cleaned = raw
            .trim()
            .trim_start_matches('\u{feff}')
            .trim()
            .to_ascii_lowercase();
        match cleaned.as_str() {
            "week" => Some(Self::Week),
            "month" => Some(Self::Month),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Week => "week",
            Self::Month => "month",
        }
    }
}

/// Inclusive calendar bounds and label for a week (ISO Monday..Sunday) or calendar month,
/// plus the full immediately preceding week/month.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeriodBounds {
    pub kind: &'static str,
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub prev_from: NaiveDate,
    pub prev_to: NaiveDate,
    pub label: String,
}

/// Compute ISO week (Monday..Sunday) or calendar month bounds containing `date`.
pub fn period_bounds(kind: PeriodKind, date: NaiveDate) -> PeriodBounds {
    match kind {
        PeriodKind::Week => {
            let offset_mon = date.weekday().num_days_from_monday() as i64;
            let from = date - chrono::Duration::days(offset_mon);
            let to = from + chrono::Duration::days(6);
            let prev_from = from - chrono::Duration::days(7);
            let prev_to = to - chrono::Duration::days(7);
            let iso = date.iso_week();
            let label = format!("{:04}-W{:02}", iso.year(), iso.week());
            PeriodBounds {
                kind: kind.as_str(),
                from,
                to,
                prev_from,
                prev_to,
                label,
            }
        }
        PeriodKind::Month => {
            let y = date.year();
            let m = date.month();
            let from = NaiveDate::from_ymd_opt(y, m, 1).expect("valid first of month");
            let next_first = if m == 12 {
                NaiveDate::from_ymd_opt(y + 1, 1, 1)
            } else {
                NaiveDate::from_ymd_opt(y, m + 1, 1)
            }
            .expect("valid next month");
            let to = next_first - chrono::Duration::days(1);
            let prev_from = if m == 1 {
                NaiveDate::from_ymd_opt(y - 1, 12, 1)
            } else {
                NaiveDate::from_ymd_opt(y, m - 1, 1)
            }
            .expect("valid previous month");
            let prev_to = from - chrono::Duration::days(1);
            let label = format!("{y:04}-{m:02}");
            PeriodBounds {
                kind: kind.as_str(),
                from,
                to,
                prev_from,
                prev_to,
                label,
            }
        }
    }
}

/// Count calendar days in `[from, to]` that are not in the future (`<= today`).
pub fn period_non_future_days(from: NaiveDate, to: NaiveDate, today: NaiveDate) -> usize {
    if from > today || to < from {
        return 0;
    }
    let eff_to = if to < today { to } else { today };
    ((eff_to - from).num_days() + 1) as usize
}

/// Compute average active seconds over non-future days in `[from, to]`.
pub fn period_avg_active_sec(
    active_sec: f64,
    from: NaiveDate,
    to: NaiveDate,
    today: NaiveDate,
) -> f64 {
    let n = period_non_future_days(from, to, today);
    if n == 0 {
        0.0
    } else {
        active_sec / (n as f64)
    }
}

/// Parse a local ISO timestamp (e.g. `2026-12-03T23:00:00`) using `tz_offset_sec`
/// if no explicit timezone offset is included.
pub fn parse_local_iso(raw: &str, tz_offset_sec: i64) -> Result<f64, String> {
    let s = raw.trim().trim_start_matches('\u{feff}').trim();
    if s.is_empty() {
        return Err("empty timestamp".to_string());
    }
    if s.ends_with('Z')
        || s.ends_with('z')
        || (s.len() > 10
            && s.is_char_boundary(10)
            && (s[10..].contains('+') || s[10..].contains('-')))
    {
        return parse_ts(s);
    }
    for fmt in &[
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(ndt) = NaiveDateTime::parse_from_str(s, fmt) {
            let dt = ndt.and_utc();
            return Ok(
                dt_to_timestamp_f64(dt.timestamp(), dt.timestamp_subsec_nanos())
                    - (tz_offset_sec as f64),
            );
        }
    }
    if let Ok(d) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        let dt = d.and_hms_opt(0, 0, 0).unwrap().and_utc();
        return Ok(dt_to_timestamp_f64(dt.timestamp(), 0) - (tz_offset_sec as f64));
    }
    Err(format!("invalid local ISO timestamp: {raw:?}"))
}

/// Split `[s, e)` at 05:00 local day boundaries, invoking `f(dk, piece_start, piece_end)`.
#[inline]
pub fn for_each_day_piece<F>(s: f64, e: f64, tz_offset_sec: i64, mut f: F)
where
    F: FnMut(i64, f64, f64),
{
    let shift = day_shift_sec(tz_offset_sec);
    let mut cur = s;
    while cur < e {
        let dk = ((cur - shift) / 86400.0).floor() as i64;
        let day_end = (dk + 1) as f64 * 86400.0 + shift;
        let nxt = if day_end < e { day_end } else { e };
        f(dk, cur, nxt);
        cur = nxt;
    }
}

#[inline]
fn dt_to_timestamp_f64(secs: i64, nanos: u32) -> f64 {
    let s = secs as f64;
    if nanos % 1000 == 0 {
        s + (nanos / 1000) as f64 / 1_000_000.0
    } else {
        s + nanos as f64 / 1_000_000_000.0
    }
}

/// Parse an ISO-8601 / ActivityWatch timestamp into Unix epoch seconds (f64).
/// Matches Python's `metrics.py:parse_ts` (strips spaces/BOM, treats `Z` as `+00:00`,
/// accepts space or `T` separator, treats naive timestamps as UTC).
pub fn parse_ts(raw: &str) -> Result<f64, String> {
    let s = raw.trim_start_matches('\u{feff}').trim();
    if s.is_empty() {
        return Err("empty timestamp".to_string());
    }

    // Fast path for standard ActivityWatch / RFC3339 timestamps (<= 64 bytes ASCII).
    // Handles both `YYYY-MM-DD HH:MM:SS[.ffffff]+00:00` and `YYYY-MM-DDTHH:MM:SS[.ffffff]Z`.
    if s.is_ascii() && s.len() <= 56 {
        let mut buf = [0u8; 64];
        let bytes = s.as_bytes();
        let has_z = matches!(bytes.last(), Some(b'Z' | b'z'));
        let len = if has_z {
            let prefix = bytes.len() - 1;
            buf[..prefix].copy_from_slice(&bytes[..prefix]);
            buf[prefix..prefix + 6].copy_from_slice(b"+00:00");
            prefix + 6
        } else {
            buf[..bytes.len()].copy_from_slice(bytes);
            bytes.len()
        };
        if len > 10 && (buf[10] == b' ' || buf[10] == b't') {
            buf[10] = b'T';
        }
        if let Ok(norm) = std::str::from_utf8(&buf[..len]) {
            if let Ok(dt) = DateTime::parse_from_rfc3339(norm) {
                return Ok(dt_to_timestamp_f64(
                    dt.timestamp(),
                    dt.timestamp_subsec_nanos(),
                ));
            }
        }
    }

    // Fallback for unusual offsets (`+0000`), naive datetimes, or date-only strings.
    let norm = if s.ends_with('Z') || s.ends_with('z') {
        format!("{}+00:00", &s[..s.len() - 1])
    } else {
        s.to_string()
    };

    if let Ok(dt) = DateTime::parse_from_rfc3339(&norm) {
        return Ok(dt_to_timestamp_f64(
            dt.timestamp(),
            dt.timestamp_subsec_nanos(),
        ));
    }
    for fmt in &[
        "%Y-%m-%dT%H:%M:%S%.f%#z",
        "%Y-%m-%d %H:%M:%S%.f%#z",
        "%Y-%m-%dT%H:%M:%S%#z",
        "%Y-%m-%d %H:%M:%S%#z",
    ] {
        if let Ok(dt) = DateTime::parse_from_str(&norm, fmt) {
            return Ok(dt_to_timestamp_f64(
                dt.timestamp(),
                dt.timestamp_subsec_nanos(),
            ));
        }
    }
    for fmt in &[
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M:%S",
    ] {
        if let Ok(ndt) = NaiveDateTime::parse_from_str(&norm, fmt) {
            let dt = ndt.and_utc();
            return Ok(dt_to_timestamp_f64(
                dt.timestamp(),
                dt.timestamp_subsec_nanos(),
            ));
        }
    }
    if let Ok(d) = NaiveDate::parse_from_str(&norm, "%Y-%m-%d") {
        let dt = d.and_hms_opt(0, 0, 0).unwrap().and_utc();
        return Ok(dt_to_timestamp_f64(dt.timestamp(), 0));
    }

    Err(format!("invalid timestamp: {raw:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_ts_formats() {
        let a = parse_ts("2024-02-15 05:34:46.942000+00:00").unwrap();
        let b = parse_ts("2024-02-15T05:34:46.942Z").unwrap();
        let c = parse_ts("\u{feff} 2024-02-15 05:34:46.942000 ").unwrap();
        assert!((a - b).abs() < 1e-9);
        assert!((a - c).abs() < 1e-9);

        let no_frac = parse_ts("2024-02-20 15:41:33+00:00").unwrap();
        assert_eq!(no_frac, 1708443693.0);
    }

    #[test]
    fn test_day_key_and_bounds() {
        // 2024-02-15 05:00:00+03:00 == 2024-02-15 02:00:00Z
        let t0 = parse_ts("2024-02-15T02:00:00Z").unwrap();
        assert_eq!(day_key_from_ts(t0, tz_offset()), "2024-02-15");
        assert_eq!(
            day_key_from_ts(t0 - 1.0, tz_offset()),
            "2024-02-14"
        );
        let (s, e) = day_bounds("2024-02-15", tz_offset()).unwrap();
        assert_eq!(s, t0);
        assert_eq!(e, t0 + 86400.0);
    }

    #[test]
    fn test_period_kind_parse_bom_and_spaces() {
        assert_eq!(PeriodKind::parse("week"), Some(PeriodKind::Week));
        assert_eq!(PeriodKind::parse("  \u{feff}MONTH  "), Some(PeriodKind::Month));
        assert_eq!(PeriodKind::parse("Week"), Some(PeriodKind::Week));
        assert_eq!(PeriodKind::parse("day"), None);
        assert_eq!(PeriodKind::parse(""), None);
    }

    #[test]
    fn test_week_bounds_monday_start_and_boundaries() {
        // 2026-12-03 is Thursday -> week spans Nov/Dec: Mon 2026-11-30 .. Sun 2026-12-06
        let d = NaiveDate::from_ymd_opt(2026, 12, 3).unwrap();
        let w = period_bounds(PeriodKind::Week, d);
        assert_eq!(w.kind, "week");
        assert_eq!(format_day_date(w.from), "2026-11-30");
        assert_eq!(format_day_date(w.to), "2026-12-06");
        assert_eq!(w.from.weekday(), chrono::Weekday::Mon);
        assert_eq!(w.to.weekday(), chrono::Weekday::Sun);
        assert_eq!(format_day_date(w.prev_from), "2026-11-23");
        assert_eq!(format_day_date(w.prev_to), "2026-11-29");
        assert_eq!(w.label, "2026-W49");

        // Monday itself and Sunday itself map to the exact same week
        let w_mon = period_bounds(PeriodKind::Week, NaiveDate::from_ymd_opt(2026, 11, 30).unwrap());
        let w_sun = period_bounds(PeriodKind::Week, NaiveDate::from_ymd_opt(2026, 12, 6).unwrap());
        assert_eq!(w_mon, w);
        assert_eq!(w_sun, w);

        // Year boundary: 2026-01-01 (Thu) -> ISO week 2026-W01: Mon 2025-12-29 .. Sun 2026-01-04
        let wy = period_bounds(PeriodKind::Week, NaiveDate::from_ymd_opt(2026, 1, 1).unwrap());
        assert_eq!(format_day_date(wy.from), "2025-12-29");
        assert_eq!(format_day_date(wy.to), "2026-01-04");
        assert_eq!(format_day_date(wy.prev_from), "2025-12-22");
        assert_eq!(format_day_date(wy.prev_to), "2025-12-28");
        assert_eq!(wy.label, "2026-W01");
        assert_eq!(
            period_bounds(PeriodKind::Week, NaiveDate::from_ymd_opt(2025, 12, 29).unwrap()),
            wy
        );

        // ISO week 53 spanning into next year: 2021-01-01 (Fri) belongs to 2020-W53
        let w53 = period_bounds(PeriodKind::Week, NaiveDate::from_ymd_opt(2021, 1, 1).unwrap());
        assert_eq!(format_day_date(w53.from), "2020-12-28");
        assert_eq!(format_day_date(w53.to), "2021-01-03");
        assert_eq!(w53.label, "2020-W53");

        // Leap day week: 2024-02-29 (Thu) spans Feb -> Mar
        let wl = period_bounds(PeriodKind::Week, NaiveDate::from_ymd_opt(2024, 2, 29).unwrap());
        assert_eq!(format_day_date(wl.from), "2024-02-26");
        assert_eq!(format_day_date(wl.to), "2024-03-03");
        assert_eq!(wl.label, "2024-W09");
    }

    #[test]
    fn test_month_bounds_lengths_and_leap_feb_2024() {
        // Leap year Feb 2024 -> 29 days
        let feb24 = period_bounds(PeriodKind::Month, NaiveDate::from_ymd_opt(2024, 2, 15).unwrap());
        assert_eq!(feb24.kind, "month");
        assert_eq!(format_day_date(feb24.from), "2024-02-01");
        assert_eq!(format_day_date(feb24.to), "2024-02-29");
        assert_eq!((feb24.to - feb24.from).num_days() + 1, 29);
        assert_eq!(format_day_date(feb24.prev_from), "2024-01-01");
        assert_eq!(format_day_date(feb24.prev_to), "2024-01-31");
        assert_eq!(feb24.label, "2024-02");

        // Non-leap Feb 2025 -> 28 days
        let feb25 = period_bounds(PeriodKind::Month, NaiveDate::from_ymd_opt(2025, 2, 10).unwrap());
        assert_eq!(format_day_date(feb25.from), "2025-02-01");
        assert_eq!(format_day_date(feb25.to), "2025-02-28");
        assert_eq!((feb25.to - feb25.from).num_days() + 1, 28);
        assert_eq!(feb25.label, "2025-02");

        // January -> prev month is Dec of previous year
        let jan26 = period_bounds(PeriodKind::Month, NaiveDate::from_ymd_opt(2026, 1, 1).unwrap());
        assert_eq!(format_day_date(jan26.from), "2026-01-01");
        assert_eq!(format_day_date(jan26.to), "2026-01-31");
        assert_eq!(format_day_date(jan26.prev_from), "2025-12-01");
        assert_eq!(format_day_date(jan26.prev_to), "2025-12-31");
        assert_eq!(jan26.label, "2026-01");

        // April -> 30 days, December -> 31 days
        let apr = period_bounds(PeriodKind::Month, NaiveDate::from_ymd_opt(2026, 4, 20).unwrap());
        assert_eq!((apr.to - apr.from).num_days() + 1, 30);
        assert_eq!(format_day_date(apr.to), "2026-04-30");

        let dec = period_bounds(PeriodKind::Month, NaiveDate::from_ymd_opt(2026, 12, 3).unwrap());
        assert_eq!((dec.to - dec.from).num_days() + 1, 31);
        assert_eq!(format_day_date(dec.to), "2026-12-31");
        assert_eq!(format_day_date(dec.prev_from), "2026-11-01");
        assert_eq!(format_day_date(dec.prev_to), "2026-11-30");
    }

    #[test]
    fn test_future_days_excluded_from_average() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 3).unwrap();

        // Current week 2026-11-30..2026-12-06: only 4 non-future days (Nov 30..Dec 3)
        let wk = period_bounds(PeriodKind::Week, today);
        assert_eq!(period_non_future_days(wk.from, wk.to, today), 4);
        assert!((period_avg_active_sec(4000.0, wk.from, wk.to, today) - 1000.0).abs() < 1e-9);

        // Current month 2026-12-01..2026-12-31: only 3 non-future days (Dec 1..3)
        let mo = period_bounds(PeriodKind::Month, today);
        assert_eq!(period_non_future_days(mo.from, mo.to, today), 3);
        assert!((period_avg_active_sec(3600.0, mo.from, mo.to, today) - 1200.0).abs() < 1e-9);

        // Past month Feb 2024: all 29 days counted
        let feb24 = period_bounds(PeriodKind::Month, NaiveDate::from_ymd_opt(2024, 2, 15).unwrap());
        assert_eq!(period_non_future_days(feb24.from, feb24.to, today), 29);
        assert!((period_avg_active_sec(2900.0, feb24.from, feb24.to, today) - 100.0).abs() < 1e-9);

        // Entirely future week: 0 non-future days -> average 0.0 (no NaN)
        let fut = period_bounds(PeriodKind::Week, NaiveDate::from_ymd_opt(2026, 12, 14).unwrap());
        assert_eq!(period_non_future_days(fut.from, fut.to, today), 0);
        assert_eq!(period_avg_active_sec(0.0, fut.from, fut.to, today), 0.0);
    }

    #[test]
    fn test_parse_local_iso_multibyte_utf8_no_panic() {
        assert!(parse_local_iso("2026-12-0ğ", tz_offset()).is_err());
        assert!(parse_local_iso("2026-12-0ğ+03:00", tz_offset()).is_err());
        assert!(parse_local_iso("ğğğğğğ", tz_offset()).is_err());
        let ok = parse_local_iso(" \u{feff} 2026-12-03T10:00:00 ", tz_offset());
        assert!(ok.is_ok());
    }
}
