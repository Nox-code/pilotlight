//! Cron expressions and next-run maths (pure, no dependencies).
//!
//! The syntax is cronical's / Unix's 5 fields: minute, hour, day of month, month, day of week,
//! each a list of `*`, `n`, `a-b`, with optional `/step`; month and weekday names (`jan`,
//! `mon-fri`); weekday 7 is Sunday too; and the macros `@hourly`, `@daily` (`@midnight`),
//! `@weekly`, `@monthly`, `@yearly` (`@annually`). As in Vixie cron, when both day fields are
//! restricted a day matches if either does.
//!
//! Times are Unix seconds. Cron fields are matched against the local wall clock, which a
//! [`Zone`] maps to and from UTC, so DST changes behave like Vixie cron: in the hour that repeats
//! (autumn) jobs with a wildcard hour run again but fixed-time jobs run once; a fixed time that
//! does not exist (spring) runs right after the clocks change.

/// The local clock: its offset from UTC (seconds, east positive) at a UTC instant.
pub trait Zone {
    fn offset(&self, utc: i64) -> i64;
}

/// A zone with a fixed offset (tests, and the fallback when Windows cannot say).
pub struct Fixed(pub i64);

impl Zone for Fixed {
    fn offset(&self, _utc: i64) -> i64 {
        self.0
    }
}

const DAY: i64 = 86_400;

/// Days since 1970-01-01 of a civil date (Howard Hinnant's algorithm).
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Civil date `(year, month 1-12, day 1-31)` of a day number.
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// 0 = Sunday.
pub fn weekday(days: i64) -> u32 {
    (days + 4).rem_euclid(7) as u32
}

/// Broken-down wall-clock time of "local seconds" (a local time written as if it were UTC).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Civil {
    pub year: i64,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

impl Civil {
    pub fn of(local: i64) -> Self {
        let (year, month, day) = civil_from_days(local.div_euclid(DAY));
        let s = local.rem_euclid(DAY);
        Civil {
            year,
            month,
            day,
            hour: (s / 3600) as u32,
            minute: (s % 3600 / 60) as u32,
            second: (s % 60) as u32,
        }
    }

    pub fn to_local(self) -> i64 {
        days_from_civil(self.year, self.month, self.day) * DAY
            + i64::from(self.hour * 3600 + self.minute * 60 + self.second)
    }
}

/// A parsed cron expression: one bit per allowed value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cron {
    minutes: u64,
    hours: u32,
    /// Bits 1..=31.
    days: u32,
    /// Bits 1..=12.
    months: u16,
    /// Bits 0..=6, Sunday = 0.
    weekdays: u8,
    days_star: bool,
    weekdays_star: bool,
    /// The hour field is a wildcard (`*`, `*/n`): such jobs also run in a repeated DST hour.
    hour_wild: bool,
}

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];
const WEEKDAYS: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

/// Expands a macro (`@daily`) to its 5 fields; `None` if it is not one.
fn macro_fields(expr: &str) -> Option<Result<&'static str, String>> {
    let m = expr.strip_prefix('@')?;
    Some(match m.to_ascii_lowercase().as_str() {
        "yearly" | "annually" => Ok("0 0 1 1 *"),
        "monthly" => Ok("0 0 1 * *"),
        "weekly" => Ok("0 0 * * 0"),
        "daily" | "midnight" => Ok("0 0 * * *"),
        "hourly" => Ok("0 * * * *"),
        "reboot" => Err("@reboot runs once at start, not on a schedule".to_string()),
        "service" => {
            Err("@service keeps a program running: add it as a site process instead".to_string())
        }
        other => Err(format!("unknown macro @{other}")),
    })
}

fn value(text: &str, names: &[&str], first: u32, what: &str) -> Result<u32, String> {
    if let Ok(n) = text.parse::<u32>() {
        return Ok(n);
    }
    let lower = text.to_ascii_lowercase();
    names
        .iter()
        .position(|n| *n == lower)
        .map(|i| i as u32 + first)
        .ok_or_else(|| {
            format!(
                "{what}: \"{text}\" is not a number{}",
                if names.is_empty() { "" } else { " or a name" }
            )
        })
}

/// Parses one field into a bit set over `min..=max`.
fn field(
    text: &str,
    min: u32,
    max: u32,
    names: &[&str],
    names_first: u32,
    what: &str,
) -> Result<u64, String> {
    let mut bits = 0u64;
    for item in text.split(',') {
        if item.is_empty() {
            return Err(format!("{what}: empty item in \"{text}\""));
        }
        let (range, step) = match item.split_once('/') {
            Some((r, s)) => {
                let step: u32 = s
                    .parse()
                    .map_err(|_| format!("{what}: step \"{s}\" is not a number"))?;
                if step == 0 {
                    return Err(format!("{what}: a step cannot be 0"));
                }
                (r, step)
            }
            None => (item, 1),
        };
        let (lo, hi) = if range == "*" {
            (min, max)
        } else if let Some((a, b)) = range.split_once('-') {
            (
                value(a, names, names_first, what)?,
                value(b, names, names_first, what)?,
            )
        } else {
            let v = value(range, names, names_first, what)?;
            // "5/15" means from 5 to the end in steps of 15
            (
                v,
                if step > 1 || item.contains('/') {
                    max
                } else {
                    v
                },
            )
        };
        if lo < min || hi > max || lo > hi {
            return Err(format!("{what}: {range} is outside {min}-{max}"));
        }
        let mut v = lo;
        while v <= hi {
            bits |= 1 << v;
            v += step;
        }
    }
    Ok(bits)
}

impl Cron {
    pub fn parse(expr: &str) -> Result<Cron, String> {
        let expr = expr.trim();
        let expanded;
        let text = match macro_fields(expr) {
            Some(r) => {
                expanded = r?;
                expanded
            }
            None => expr,
        };
        let parts: Vec<&str> = text.split_whitespace().collect();
        if parts.len() != 5 {
            return Err(format!(
                "a cron expression has 5 fields (minute hour day month weekday), this has {}",
                parts.len()
            ));
        }
        let minutes = field(parts[0], 0, 59, &[], 0, "minute")?;
        let hours = field(parts[1], 0, 23, &[], 0, "hour")? as u32;
        let days = field(parts[2], 1, 31, &[], 0, "day of month")? as u32;
        let months = field(parts[3], 1, 12, &MONTHS, 1, "month")? as u16;
        // 7 is Sunday too
        let mut wd = field(parts[4], 0, 7, &WEEKDAYS, 0, "weekday")?;
        if wd & (1 << 7) != 0 {
            wd = (wd & 0x7f) | 1;
        }
        let star = |f: &str| f.starts_with('*');
        let cron = Cron {
            minutes,
            hours,
            days,
            months,
            weekdays: wd as u8,
            days_star: star(parts[2]),
            weekdays_star: star(parts[4]),
            hour_wild: star(parts[1]),
        };
        // "0 0 30 2 *" can never run
        if cron.next_local(0).is_none() {
            return Err("this never runs (no such date)".into());
        }
        Ok(cron)
    }

    fn day_matches(&self, days: i64) -> bool {
        let (_, m, d) = civil_from_days(days);
        if self.months & (1 << m) == 0 {
            return false;
        }
        let dom = self.days & (1 << d) != 0;
        let dow = self.weekdays & (1 << weekday(days)) != 0;
        if self.days_star || self.weekdays_star {
            dom && dow
        } else {
            dom || dow
        }
    }

    /// The first matching local minute strictly after `local` (local seconds), looking up to
    /// 8 years ahead (enough for 29 February on a Monday).
    pub fn next_local(&self, local: i64) -> Option<i64> {
        let t = local.div_euclid(60) * 60 + 60;
        let first_day = t.div_euclid(DAY);
        let start_min = (t.rem_euclid(DAY) / 60) as u32;
        for day in first_day..first_day + 366 * 8 {
            if !self.day_matches(day) {
                continue;
            }
            let from = if day == first_day { start_min } else { 0 };
            for h in from / 60..24 {
                if self.hours & (1 << h) == 0 {
                    continue;
                }
                let m0 = if h == from / 60 { from % 60 } else { 0 };
                for m in m0..60 {
                    if self.minutes & (1 << m) != 0 {
                        return Some(day * DAY + i64::from(h * 3600 + m * 60));
                    }
                }
            }
        }
        None
    }

    /// The next run strictly after `after` (UTC seconds) in `zone`.
    pub fn next(&self, after: i64, zone: &dyn Zone) -> Option<i64> {
        let local_after = after + zone.offset(after);
        // Each offset in play is a "regime": look for the next local match as if that offset
        // held, and keep it if it really does at that instant. An instant computed with the
        // wrong offset reveals the right one, which is then tried too.
        let mut tried: Vec<i64> = Vec::new();
        let mut todo = vec![zone.offset(after)];
        let mut best: Option<i64> = None;
        while let Some(o) = todo.pop() {
            if tried.contains(&o) || tried.len() >= 6 {
                continue;
            }
            tried.push(o);
            let from = if self.hour_wild {
                after + o
            } else {
                (after + o).max(local_after)
            };
            let Some(n) = self.next_local(from) else {
                continue;
            };
            let u = n - o;
            let actual = zone.offset(u);
            let keep = if actual == o {
                true
            } else {
                todo.push(actual);
                // the clocks jumped forward over this time: run right after the change
                actual > o && u > after
            };
            if keep && u > after && best.is_none_or(|b| u < b) {
                best = Some(u);
            }
        }
        best
    }

    /// Plain-language description when the expression is a common shape, else `None`.
    pub fn describe(expr: &str) -> Option<String> {
        let parts: Vec<&str> = expr.split_whitespace().collect();
        let lower = expr.trim().to_ascii_lowercase();
        match lower.as_str() {
            "@hourly" => return Some("Every hour".into()),
            "@daily" | "@midnight" => return Some("Daily at 00:00".into()),
            "@weekly" => return Some("Weekly on Sun at 00:00".into()),
            "@monthly" => return Some("Monthly on the 1st at 00:00".into()),
            "@yearly" | "@annually" => return Some("Yearly on 1 Jan at 00:00".into()),
            _ => {}
        }
        if parts.len() != 5 {
            return None;
        }
        let num = |s: &str, max: u32| s.parse::<u32>().ok().filter(|v| *v <= max);
        let (mi, h, dom, mon, dow) = (parts[0], parts[1], parts[2], parts[3], parts[4]);
        if mon != "*" {
            return None;
        }
        if mi == "*" && h == "*" && dom == "*" && dow == "*" {
            return Some("Every minute".into());
        }
        if let (Some(n), "*", "*", "*") =
            (mi.strip_prefix("*/").and_then(|s| num(s, 59)), h, dom, dow)
        {
            return Some(format!("Every {n} minutes"));
        }
        let m = num(mi, 59)?;
        if h == "*" && dom == "*" && dow == "*" {
            return Some(if m == 0 {
                "Every hour".into()
            } else {
                format!("Every hour at :{m:02}")
            });
        }
        if let (Some(n), "*", "*") = (h.strip_prefix("*/").and_then(|s| num(s, 23)), dom, dow) {
            return Some(format!("Every {n} hours at :{m:02}"));
        }
        let hours: Vec<u32> = h.split(',').map(|x| num(x, 23)).collect::<Option<_>>()?;
        let at = hours
            .iter()
            .map(|hh| format!("{hh:02}:{m:02}"))
            .collect::<Vec<_>>()
            .join(", ");
        if dom == "*" && dow == "*" {
            return Some(format!("Daily at {at}"));
        }
        if dom == "*" {
            let days = weekday_list(dow)?;
            if days == [1, 2, 3, 4, 5] {
                return Some(format!("Weekdays at {at}"));
            }
            let names: Vec<String> = days
                .iter()
                .map(|d| title_case(WEEKDAYS[*d as usize]))
                .collect();
            return Some(format!("Weekly on {} at {at}", names.join(", ")));
        }
        if dow == "*" {
            let d = num(dom, 31).filter(|d| *d >= 1)?;
            return Some(format!("Monthly on the {} at {at}", ordinal(d)));
        }
        None
    }
}

fn title_case(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_ascii_uppercase().to_string() + c.as_str())
        .unwrap_or_default()
}

fn ordinal(n: u32) -> String {
    let suffix = match (n % 10, n % 100) {
        (1, 11) | (2, 12) | (3, 13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

/// `mon,wed` / `1-5` as sorted weekday numbers (only plain lists and ranges).
fn weekday_list(text: &str) -> Option<Vec<u32>> {
    let mut out = Vec::new();
    for item in text.split(',') {
        let one = |s: &str| {
            value(s, &WEEKDAYS, 0, "")
                .ok()
                .filter(|v| *v <= 7)
                .map(|v| v % 7)
        };
        match item.split_once('-') {
            Some((a, b)) => {
                let (a, b) = (
                    value(a, &WEEKDAYS, 0, "").ok()?,
                    value(b, &WEEKDAYS, 0, "").ok()?,
                );
                if a > b || b > 7 {
                    return None;
                }
                out.extend((a..=b).map(|v| v % 7));
            }
            None => out.push(one(item)?),
        }
    }
    out.sort_unstable();
    out.dedup();
    Some(out)
}

/// Next run of "every `secs` seconds", aligned to the local clock (every 5 minutes runs at
/// :00, :05...; every 6 hours at 00:00, 06:00...). Strictly after `after`.
pub fn next_every(secs: u32, after: i64, zone: &dyn Zone) -> i64 {
    let secs = i64::from(secs.max(1));
    let o = zone.offset(after);
    let local = after + o;
    let next = (local.div_euclid(secs) + 1) * secs - o;
    if next > after {
        next
    } else {
        after + secs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc(y: i64, mo: u32, d: u32, h: u32, mi: u32) -> i64 {
        Civil {
            year: y,
            month: mo,
            day: d,
            hour: h,
            minute: mi,
            second: 0,
        }
        .to_local()
    }

    /// UK rules for 2026: BST (+1) from 29 Mar 01:00 UTC to 25 Oct 01:00 UTC.
    struct Uk;
    impl Zone for Uk {
        fn offset(&self, t: i64) -> i64 {
            if (utc(2026, 3, 29, 1, 0)..utc(2026, 10, 25, 1, 0)).contains(&t) {
                3600
            } else {
                0
            }
        }
    }

    fn runs(expr: &str, from: i64, n: usize, zone: &dyn Zone) -> Vec<i64> {
        let c = Cron::parse(expr).unwrap();
        let mut out = Vec::new();
        let mut t = from;
        for _ in 0..n {
            t = c.next(t, zone).unwrap();
            out.push(t);
        }
        out
    }

    #[test]
    fn civil_round_trips() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(civil_from_days(days_from_civil(2024, 2, 29)), (2024, 2, 29));
        assert_eq!(weekday(days_from_civil(2026, 11, 17)), 2, "a Tuesday");
        let c = Civil::of(utc(2026, 12, 31, 23, 59) + 30);
        assert_eq!(
            (c.year, c.month, c.day, c.hour, c.minute, c.second),
            (2026, 12, 31, 23, 59, 30)
        );
    }

    #[test]
    fn parses_lists_ranges_steps_and_names() {
        assert!(Cron::parse("*/5 * * * *").is_ok());
        assert!(Cron::parse("0 8,17 * * mon-fri").is_ok());
        assert!(Cron::parse("30 2 * * SAT,sun").is_ok());
        assert!(Cron::parse("0 2 1 jan *").is_ok());
        assert!(Cron::parse("5/15 * * * *").is_ok());
        assert!(Cron::parse("@daily").is_ok());
        assert!(Cron::parse("* * * *").unwrap_err().contains("5 fields"));
        assert!(Cron::parse("60 * * * *").unwrap_err().contains("0-59"));
        assert!(Cron::parse("*/0 * * * *").is_err());
        assert!(Cron::parse("0 0 * * funday").is_err());
        assert!(Cron::parse("0 0 30 2 *").unwrap_err().contains("never"));
        assert!(Cron::parse("@reboot")
            .unwrap_err()
            .contains("once at start"));
        assert_eq!(
            Cron::parse("0 0 * * 7").unwrap(),
            Cron::parse("0 0 * * 0").unwrap()
        );
    }

    #[test]
    fn next_runs_in_a_fixed_zone() {
        let z = Fixed(0);
        let t = utc(2026, 11, 17, 14, 3);
        assert_eq!(
            runs("*/5 * * * *", t, 3, &z),
            [
                utc(2026, 11, 17, 14, 5),
                utc(2026, 11, 17, 14, 10),
                utc(2026, 11, 17, 14, 15)
            ]
        );
        // */7 restarts every hour: :49, :56, then :00
        assert_eq!(
            runs("*/7 * * * *", utc(2026, 11, 17, 14, 48), 3, &z),
            [
                utc(2026, 11, 17, 14, 49),
                utc(2026, 11, 17, 14, 56),
                utc(2026, 11, 17, 15, 0)
            ]
        );
        // exactly on a match: the next one, not this one
        assert_eq!(
            runs("0 * * * *", utc(2026, 11, 17, 14, 0), 1, &z),
            [utc(2026, 11, 17, 15, 0)]
        );
        // month ends: the 31st skips short months
        assert_eq!(
            runs("0 0 31 * *", t, 3, &z),
            [
                utc(2026, 12, 31, 0, 0),
                utc(2027, 1, 31, 0, 0),
                utc(2027, 3, 31, 0, 0)
            ]
        );
        // 29 February
        assert_eq!(runs("0 0 29 2 *", t, 1, &z), [utc(2028, 2, 29, 0, 0)]);
        // weekdays
        assert_eq!(
            runs("30 9 * * mon,fri", t, 2, &z),
            [utc(2026, 11, 20, 9, 30), utc(2026, 11, 23, 9, 30)]
        );
        // both day fields restricted: either matches (the 1st, or any Sunday)
        assert_eq!(
            runs("0 0 1 * sun", utc(2026, 11, 17, 0, 0), 3, &z),
            [
                utc(2026, 11, 22, 0, 0),
                utc(2026, 11, 29, 0, 0),
                utc(2026, 12, 1, 0, 0)
            ]
        );
        // a zone east of UTC: 09:00 local is 08:00 UTC
        assert_eq!(
            runs("0 9 * * *", t, 1, &Fixed(3600)),
            [utc(2026, 11, 18, 8, 0)]
        );
    }

    #[test]
    fn spring_forward_runs_a_skipped_time_after_the_change() {
        // 29 Mar 2026: 01:00 GMT becomes 02:00 BST; 01:30 local never happens
        let before = utc(2026, 3, 29, 0, 0); // 00:00 GMT
        let r = runs("30 1 * * *", before, 2, &Uk);
        assert_eq!(
            r[0],
            utc(2026, 3, 29, 1, 30),
            "02:30 BST, right after the change"
        );
        assert_eq!(r[1], utc(2026, 3, 30, 0, 30), "01:30 BST the next day");
        // every 15 minutes: 00:45 GMT, then 02:00 BST
        assert_eq!(
            runs("*/15 * * * *", utc(2026, 3, 29, 0, 40), 2, &Uk),
            [utc(2026, 3, 29, 0, 45), utc(2026, 3, 29, 1, 0)]
        );
    }

    #[test]
    fn fall_back_repeats_wildcard_jobs_but_not_fixed_ones() {
        // 25 Oct 2026: 02:00 BST becomes 01:00 GMT; 01:00-01:59 happens twice
        let t = utc(2026, 10, 24, 23, 50); // 00:50 BST
        let r = runs("30 1 * * *", t, 2, &Uk);
        assert_eq!(
            r,
            [utc(2026, 10, 25, 0, 30), utc(2026, 10, 26, 1, 30)],
            "once at the first 01:30, then 01:30 GMT the next day"
        );
        let r = runs("*/30 * * * *", t, 5, &Uk);
        assert_eq!(
            r,
            [
                utc(2026, 10, 25, 0, 0),
                utc(2026, 10, 25, 0, 30),
                utc(2026, 10, 25, 1, 0),
                utc(2026, 10, 25, 1, 30),
                utc(2026, 10, 25, 2, 0)
            ],
            "01:00, 01:30 BST then 01:00, 01:30, 02:00 GMT"
        );
        let r = runs("0 2 * * *", t, 1, &Uk);
        assert_eq!(r, [utc(2026, 10, 25, 2, 0)], "02:00 GMT, not an hour early");
    }

    #[test]
    fn monthly_jobs_cross_a_dst_change() {
        assert_eq!(
            runs("0 0 1 * *", utc(2026, 10, 10, 12, 0), 1, &Uk),
            [utc(2026, 11, 1, 0, 0)]
        );
        assert_eq!(
            runs("0 0 1 * *", utc(2026, 3, 10, 12, 0), 1, &Uk),
            [utc(2026, 3, 31, 23, 0)],
            "midnight BST on 1 April"
        );
    }

    #[test]
    fn every_n_seconds_aligns_to_the_local_clock() {
        let t = utc(2026, 11, 17, 14, 3) + 7;
        assert_eq!(next_every(300, t, &Fixed(0)), utc(2026, 11, 17, 14, 5));
        assert_eq!(next_every(1, t, &Fixed(0)), t + 1);
        assert_eq!(next_every(6 * 3600, t, &Fixed(0)), utc(2026, 11, 17, 18, 0));
        // half-hour zone: hourly runs on the local hour
        assert_eq!(
            next_every(3600, utc(2026, 11, 17, 14, 0), &Fixed(19_800)),
            utc(2026, 11, 17, 14, 30)
        );
    }

    #[test]
    fn describes_common_shapes() {
        assert_eq!(Cron::describe("* * * * *").as_deref(), Some("Every minute"));
        assert_eq!(
            Cron::describe("*/5 * * * *").as_deref(),
            Some("Every 5 minutes")
        );
        assert_eq!(
            Cron::describe("15 * * * *").as_deref(),
            Some("Every hour at :15")
        );
        assert_eq!(
            Cron::describe("0 3 * * *").as_deref(),
            Some("Daily at 03:00")
        );
        assert_eq!(
            Cron::describe("0 8,17 * * *").as_deref(),
            Some("Daily at 08:00, 17:00")
        );
        assert_eq!(
            Cron::describe("30 9 * * 1-5").as_deref(),
            Some("Weekdays at 09:30")
        );
        assert_eq!(
            Cron::describe("30 9 * * mon,fri").as_deref(),
            Some("Weekly on Mon, Fri at 09:30")
        );
        assert_eq!(
            Cron::describe("0 2 1 * *").as_deref(),
            Some("Monthly on the 1st at 02:00")
        );
        assert_eq!(Cron::describe("@hourly").as_deref(), Some("Every hour"));
        assert_eq!(Cron::describe("0 2 1 1 *"), None);
    }
}
