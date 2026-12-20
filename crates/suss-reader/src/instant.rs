//! Source and compiler EDN representation of Clojure #inst literals.
//! The runtime uses BootstrapDate. No host clock or local timezone is involved.
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Instant(pub i64);

const DAY: i64 = 86_400_000;
const CUTOVER: i64 = -141427; // GregorianCalendar starts the Gregorian calendar on 1582-10-15.
const INVALID: &str = "Invalid #inst timestamp";

fn january(year: i64, gregorian: bool) -> i64 {
    let y = year - 1;
    let days = 365 * y + y.div_euclid(4) - 719162;
    if gregorian {
        days - y.div_euclid(100) + y.div_euclid(400)
    } else {
        days - 2
    }
}

fn days(year: i64, month: i64, gregorian: bool) -> i64 {
    match month {
        2 if year % 4 == 0 && (!gregorian || year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn number(s: &mut &str, width: usize) -> Result<i64, &'static str> {
    let (part, next) = s.split_at_checked(width).ok_or(INVALID)?;
    if !part.bytes().all(|c| c.is_ascii_digit()) {
        return Err(INVALID);
    }
    *s = next;
    part.parse().map_err(|_| INVALID)
}

impl Instant {
    pub fn parse(mut s: &str) -> Result<Self, &'static str> {
        let year = number(&mut s, 4)?;
        let mut fields = [1, 1, 0, 0, 0];
        let mut seconds_present = false;
        for (i, prefix) in ['-', '-', 'T', ':', ':'].into_iter().enumerate() {
            // A signed timezone can also follow a partial date.
            if i < 2 && s.len() == 6 && s.as_bytes()[3] == b':' {
                break;
            }
            let Some(next) = s.strip_prefix(prefix) else {
                break;
            };
            s = next;
            fields[i] = number(&mut s, 2)?;
            seconds_present = i == 4;
        }
        let [month, day, hour, minute, second] = fields;
        if !(1..=12).contains(&month)
            || !(1..=days(year, month, true)).contains(&day)
            || hour > 23
            || minute > 59
            || second > 59 + i64::from(minute == 59)
        {
            return Err(INVALID);
        }
        let mut millis = 0;
        if let Some(fraction) = s.strip_prefix('.') {
            let n = fraction.bytes().take_while(u8::is_ascii_digit).count();
            if !seconds_present || n == 0 {
                return Err(INVALID);
            }
            s = &fraction[n..];
            for digit in fraction
                .bytes()
                .take(n)
                .chain(std::iter::repeat(b'0'))
                .take(3)
            {
                millis = millis * 10 + i64::from(digit - b'0');
            }
        }
        let offset = match s {
            "" | "Z" => 0,
            _ if s.starts_with(['+', '-']) => {
                let sign = if s.starts_with('-') { -1 } else { 1 };
                s = &s[1..];
                let h = number(&mut s, 2)?;
                s = s.strip_prefix(':').ok_or(INVALID)?;
                let m = number(&mut s, 2)?;
                if h > 23 || m > 59 || !s.is_empty() {
                    return Err(INVALID);
                }
                sign * (60 * h + m)
            }
            _ => return Err(INVALID),
        };
        let gregorian = (year, month, day) >= (1582, 10, 15);
        let date = january(year, gregorian) + day - 1
            + (1..month).map(|m| days(year, m, gregorian)).sum::<i64>();
        Ok(Self(
            date * DAY + ((hour * 60 + minute - offset) * 60 + second) * 1000 + millis,
        ))
    }

    pub fn read(units: &[u16]) -> Result<Self, &'static str> {
        Self::parse(&String::from_utf16(units).map_err(|_| INVALID)?)
    }
}

impl fmt::Display for Instant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let date = self.0.div_euclid(DAY);
        let clock = self.0.rem_euclid(DAY);
        let gregorian = date >= CUTOVER;
        let (mut year, mut hi) = (-300_000_000i64, 300_000_000);
        while hi - year > 1 {
            let mid = (year + hi).div_euclid(2);
            if january(mid, gregorian) <= date {
                year = mid
            } else {
                hi = mid
            }
        }
        let mut day = date - january(year, gregorian) + 1;
        let mut month = 1;
        while day > days(year, month, gregorian) {
            day -= days(year, month, gregorian);
            month += 1;
        }
        let display_year = if year > 0 { year } else { 1 - year };
        write!(
            f,
            "{display_year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}-00:00",
            clock / 3600000,
            clock / 60000 % 60,
            clock / 1000 % 60,
            clock % 1000
        )
    }
}
