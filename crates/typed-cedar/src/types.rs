//! Values for Cedar's extension types, validated on construction.
//!
//! Cedar's own constructors (`RestrictedExpression::new_ip` and friends) don't validate; an
//! invalid string only fails when the entity is built. These types validate when they are
//! created, so converting them to Cedar can't fail.

use std::{fmt, str::FromStr};

#[allow(
    unused_imports,
    reason = "used by the extension type impls, each behind a feature"
)]
#[cfg(feature = "engine")]
use {crate::CedarValue, cedar_policy::RestrictedExpression};

use crate::{ValueType, kinds};

/// A string that is not a valid value of an extension type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    kind: &'static str,
    input: String,
    reason: &'static str,
}

impl ParseError {
    fn new(kind: &'static str, input: &str, reason: &'static str) -> Self {
        Self {
            kind,
            input: input.to_owned(),
            reason,
        }
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:?} is not a valid {}: {}",
            self.input, self.kind, self.reason
        )
    }
}

impl std::error::Error for ParseError {}

// --- ipaddr ------------------------------------------------------------------------------------

/// An IP address or CIDR range (`10.0.0.1`, `10.0.0.0/8`, `::1/128`): Cedar's `ipaddr`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct IpNet {
    addr: std::net::IpAddr,
    prefix: Option<u8>,
}

impl IpNet {
    /// Parses an address with an optional `/prefix`.
    pub fn parse(s: &str) -> Result<Self, ParseError> {
        let err = |reason| ParseError::new("ipaddr", s, reason);
        let (addr, prefix) = match s.split_once('/') {
            Some((a, p)) => (a, Some(p)),
            None => (s, None),
        };
        let addr: std::net::IpAddr = addr.parse().map_err(|_| err("invalid address"))?;
        let prefix = match prefix {
            None => None,
            Some(p) => {
                if p.is_empty() || p.len() > 3 || !p.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(err("invalid prefix length"));
                }
                let p: u8 = p.parse().map_err(|_| err("invalid prefix length"))?;
                let max = if addr.is_ipv4() { 32 } else { 128 };
                if p > max {
                    return Err(err("prefix length too long"));
                }
                Some(p)
            }
        };
        Ok(Self { addr, prefix })
    }

    /// A CIDR range. Fails if the prefix is longer than the address.
    pub fn new(addr: std::net::IpAddr, prefix: u8) -> Result<Self, ParseError> {
        Self::parse(&format!("{addr}/{prefix}"))
    }

    pub fn addr(&self) -> std::net::IpAddr {
        self.addr
    }

    pub fn prefix(&self) -> Option<u8> {
        self.prefix
    }
}

impl From<std::net::IpAddr> for IpNet {
    fn from(addr: std::net::IpAddr) -> Self {
        Self { addr, prefix: None }
    }
}

impl FromStr for IpNet {
    type Err = ParseError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl fmt::Display for IpNet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.prefix {
            Some(p) => write!(f, "{}/{p}", self.addr),
            None => write!(f, "{}", self.addr),
        }
    }
}

impl ValueType for IpNet {
    type Kind = kinds::IpAddr;
}
#[cfg(all(feature = "engine", feature = "ipaddr"))]
impl CedarValue for IpNet {
    fn to_expr(&self) -> RestrictedExpression {
        RestrictedExpression::new_ip(self.to_string())
    }
}

// --- decimal -----------------------------------------------------------------------------------

/// A fixed-point decimal with up to 4 decimal places: Cedar's `decimal`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Decimal(i64);

impl Decimal {
    const SCALE: i64 = 10_000;

    /// Parses `[-]digits.digits` with 1 to 4 decimal places (`"0.85"`, `"-12.5000"`).
    /// Integers without a decimal point are accepted too.
    pub fn parse(s: &str) -> Result<Self, ParseError> {
        let err = |reason| ParseError::new("decimal", s, reason);
        let (neg, body) = match s.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, s),
        };
        let (int, frac) = body.split_once('.').unwrap_or((body, ""));
        if int.is_empty() || !int.bytes().all(|b| b.is_ascii_digit()) {
            return Err(err("expected digits before the decimal point"));
        }
        if !frac.bytes().all(|b| b.is_ascii_digit()) {
            return Err(err("expected digits after the decimal point"));
        }
        if frac.len() > 4 {
            return Err(err("more than 4 decimal places"));
        }
        if body.contains('.') && frac.is_empty() {
            return Err(err("expected digits after the decimal point"));
        }
        let int: i128 = int.parse().map_err(|_| err("out of range"))?;
        let frac: i128 = if frac.is_empty() {
            0
        } else {
            frac.parse::<i128>().map_err(|_| err("out of range"))?
                * 10i128.pow(4 - frac.len() as u32)
        };
        let mut v = int * i128::from(Self::SCALE) + frac;
        if neg {
            v = -v;
        }
        i64::try_from(v).map(Self).map_err(|_| err("out of range"))
    }

    /// The value times 10,000 (`Decimal::from_scaled(8500)` is `0.85`).
    pub const fn from_scaled(scaled: i64) -> Self {
        Self(scaled)
    }

    /// A whole number. Fails beyond Cedar's range (about ±922 trillion).
    pub fn from_int(v: i64) -> Option<Self> {
        v.checked_mul(Self::SCALE).map(Self)
    }

    /// The value times 10,000.
    pub const fn scaled(&self) -> i64 {
        self.0
    }
}

impl FromStr for Decimal {
    type Err = ParseError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl fmt::Display for Decimal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let v = i128::from(self.0);
        let sign = if v < 0 { "-" } else { "" };
        let v = v.abs();
        let scale = i128::from(Self::SCALE);
        let frac = format!("{:04}", v % scale);
        let frac = frac.trim_end_matches('0');
        let frac = if frac.is_empty() { "0" } else { frac };
        write!(f, "{sign}{}.{frac}", v / scale)
    }
}

impl ValueType for Decimal {
    type Kind = kinds::Decimal;
}
#[cfg(all(feature = "engine", feature = "decimal"))]
impl CedarValue for Decimal {
    fn to_expr(&self) -> RestrictedExpression {
        RestrictedExpression::new_decimal(self.to_string())
    }
}

// --- datetime ----------------------------------------------------------------------------------

/// An instant with millisecond precision: Cedar's `datetime`.
///
/// Cedar's text format limits years to 0000–9999.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Datetime(i64);

const MIN_MS: i64 = -62_167_219_200_000; // 0000-01-01T00:00:00Z
const MAX_MS: i64 = 253_402_300_799_999; // 9999-12-31T23:59:59.999Z

impl Datetime {
    /// Milliseconds since the Unix epoch. Fails outside years 0000–9999.
    pub fn from_unix_millis(ms: i64) -> Result<Self, ParseError> {
        if (MIN_MS..=MAX_MS).contains(&ms) {
            Ok(Self(ms))
        } else {
            Err(ParseError::new(
                "datetime",
                &ms.to_string(),
                "outside years 0000-9999",
            ))
        }
    }

    pub const fn unix_millis(&self) -> i64 {
        self.0
    }

    /// Parses Cedar's formats: `YYYY-MM-DD`, `YYYY-MM-DDThh:mm:ss[.SSS]Z` and
    /// `YYYY-MM-DDThh:mm:ss[.SSS](+|-)hhmm`.
    pub fn parse(s: &str) -> Result<Self, ParseError> {
        let err = |reason| ParseError::new("datetime", s, reason);
        let b = s.as_bytes();
        let num = |r: std::ops::Range<usize>| -> Result<i64, ParseError> {
            let part = s.get(r).ok_or_else(|| err("truncated"))?;
            if part.bytes().all(|c| c.is_ascii_digit()) {
                Ok(part.parse().unwrap_or(0))
            } else {
                Err(err("expected digits"))
            }
        };
        if b.len() < 10 || b[4] != b'-' || b[7] != b'-' {
            return Err(err("expected YYYY-MM-DD"));
        }
        let (y, mo, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
        if !(1..=12).contains(&mo) || d < 1 || d > days_in_month(y, mo) {
            return Err(err("invalid date"));
        }
        let mut ms = days_from_civil(y, mo, d) * 86_400_000;
        if b.len() > 10 {
            if b[10] != b'T' || b.len() < 20 || b[13] != b':' || b[16] != b':' {
                return Err(err("expected Thh:mm:ss"));
            }
            let (h, mi, sec) = (num(11..13)?, num(14..16)?, num(17..19)?);
            if h > 23 || mi > 59 || sec > 59 {
                return Err(err("invalid time"));
            }
            ms += ((h * 60 + mi) * 60 + sec) * 1000;
            let mut i = 19;
            if b[i] == b'.' {
                ms += num(20..23)?;
                i = 23;
            }
            match b.get(i) {
                Some(b'Z') if b.len() == i + 1 => {}
                Some(sign @ (b'+' | b'-')) if b.len() == i + 5 => {
                    let (oh, om) = (num(i + 1..i + 3)?, num(i + 3..i + 5)?);
                    if oh > 23 || om > 59 {
                        return Err(err("invalid offset"));
                    }
                    let off = (oh * 60 + om) * 60_000;
                    ms += if *sign == b'+' { -off } else { off };
                }
                _ => return Err(err("expected Z or an offset (+hhmm)")),
            }
        }
        Self::from_unix_millis(ms).map_err(|_| err("outside years 0000-9999"))
    }
}

impl FromStr for Datetime {
    type Err = ParseError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl fmt::Display for Datetime {
    /// `YYYY-MM-DDThh:mm:ss.SSSZ`, in UTC.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let days = self.0.div_euclid(86_400_000);
        let rem = self.0.rem_euclid(86_400_000);
        let (y, m, d) = civil_from_days(days);
        let (h, rem) = (rem / 3_600_000, rem % 3_600_000);
        let (mi, rem) = (rem / 60_000, rem % 60_000);
        let (s, ms) = (rem / 1000, rem % 1000);
        write!(f, "{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}:{s:02}.{ms:03}Z")
    }
}

impl ValueType for Datetime {
    type Kind = kinds::Datetime;
}
#[cfg(all(feature = "engine", feature = "datetime"))]
impl CedarValue for Datetime {
    fn to_expr(&self) -> RestrictedExpression {
        RestrictedExpression::new_datetime(self.to_string())
    }
}

fn is_leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

fn days_in_month(y: i64, m: i64) -> i64 {
    match m {
        2 if is_leap(y) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

// Howard Hinnant's algorithms (http://howardhinnant.github.io/date_algorithms.html).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

// --- duration ----------------------------------------------------------------------------------

/// A signed duration with millisecond precision: Cedar's `duration`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Duration(i64);

impl Duration {
    pub const fn from_millis(ms: i64) -> Self {
        Self(ms)
    }

    pub const fn millis(&self) -> i64 {
        self.0
    }

    /// Parses Cedar's format: units `d`, `h`, `m`, `s`, `ms` in that order (`1h30m`, `-2d`, `500ms`).
    pub fn parse(s: &str) -> Result<Self, ParseError> {
        let err = |reason| ParseError::new("duration", s, reason);
        let (neg, mut rest) = match s.strip_prefix('-') {
            Some(r) => (true, r),
            None => (false, s),
        };
        if rest.is_empty() {
            return Err(err("empty"));
        }
        const UNITS: [(&str, i64); 5] = [
            ("d", 86_400_000),
            ("h", 3_600_000),
            ("m", 60_000),
            ("s", 1000),
            ("ms", 1),
        ];
        let mut total: i64 = 0;
        let mut next_unit = 0;
        while !rest.is_empty() {
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            if digits == 0 {
                return Err(err("expected a number"));
            }
            let n: i64 = rest[..digits].parse().map_err(|_| err("out of range"))?;
            rest = &rest[digits..];
            let unit = if rest.starts_with("ms") {
                "ms"
            } else {
                rest.get(..1).ok_or_else(|| err("missing unit"))?
            };
            let Some(pos) = UNITS.iter().position(|(u, _)| *u == unit) else {
                return Err(err("unknown unit"));
            };
            if pos < next_unit {
                return Err(err("units out of order"));
            }
            next_unit = pos + 1;
            total = n
                .checked_mul(UNITS[pos].1)
                .and_then(|v| total.checked_add(v))
                .ok_or_else(|| err("out of range"))?;
            rest = &rest[unit.len()..];
        }
        Ok(Self(if neg { -total } else { total }))
    }
}

impl FromStr for Duration {
    type Err = ParseError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl fmt::Display for Duration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0 == 0 {
            return f.write_str("0ms");
        }
        let mut v = i128::from(self.0);
        if v < 0 {
            f.write_str("-")?;
            v = -v;
        }
        for (unit, size) in [
            ("d", 86_400_000),
            ("h", 3_600_000),
            ("m", 60_000),
            ("s", 1000),
            ("ms", 1),
        ] {
            if v >= size {
                write!(f, "{}{unit}", v / size)?;
                v %= size;
            }
        }
        Ok(())
    }
}

impl ValueType for Duration {
    type Kind = kinds::Duration;
}
#[cfg(all(feature = "engine", feature = "datetime"))]
impl CedarValue for Duration {
    fn to_expr(&self) -> RestrictedExpression {
        RestrictedExpression::new_duration(self.to_string())
    }
}

impl TryFrom<std::time::Duration> for Duration {
    type Error = ParseError;
    fn try_from(d: std::time::Duration) -> Result<Self, Self::Error> {
        i64::try_from(d.as_millis())
            .map(Self)
            .map_err(|_| ParseError::new("duration", &format!("{d:?}"), "out of range"))
    }
}

// --- ecosystem types ---------------------------------------------------------------------------

/// Converts an instant that must be within Cedar's datetime range.
#[allow(dead_code)]
fn datetime_ms(ms: i64, what: &str) -> Datetime {
    Datetime::from_unix_millis(ms).unwrap_or_else(|_| {
        panic!(
            "typed-cedar: {what} is outside the years 0000-9999 that Cedar datetimes can represent"
        )
    })
}

#[cfg(feature = "jiff")]
mod jiff_impls {
    use super::*;

    impl ValueType for jiff::Timestamp {
        type Kind = kinds::Datetime;
    }
    #[cfg(feature = "engine")]
    impl CedarValue for jiff::Timestamp {
        fn to_expr(&self) -> RestrictedExpression {
            datetime_ms(self.as_millisecond(), "jiff::Timestamp").to_expr()
        }
    }

    impl ValueType for jiff::ZonedDateTime {
        type Kind = kinds::Datetime;
    }
    #[cfg(feature = "engine")]
    impl CedarValue for jiff::ZonedDateTime {
        fn to_expr(&self) -> RestrictedExpression {
            datetime_ms(self.timestamp().as_millisecond(), "jiff::ZonedDateTime").to_expr()
        }
    }

    impl ValueType for jiff::SignedDuration {
        type Kind = kinds::Duration;
    }
    #[cfg(feature = "engine")]
    impl CedarValue for jiff::SignedDuration {
        fn to_expr(&self) -> RestrictedExpression {
            let ms = i64::try_from(self.as_millis()).unwrap_or(if self.is_negative() {
                i64::MIN
            } else {
                i64::MAX
            });
            Duration::from_millis(ms).to_expr()
        }
    }
}

#[cfg(feature = "time")]
mod time_impls {
    use super::*;

    impl ValueType for time::OffsetDateTime {
        type Kind = kinds::Datetime;
    }
    #[cfg(feature = "engine")]
    impl CedarValue for time::OffsetDateTime {
        fn to_expr(&self) -> RestrictedExpression {
            let ms = i64::try_from(self.unix_timestamp_nanos() / 1_000_000).unwrap_or(i64::MAX);
            datetime_ms(ms, "time::OffsetDateTime").to_expr()
        }
    }

    impl ValueType for time::Duration {
        type Kind = kinds::Duration;
    }
    #[cfg(feature = "engine")]
    impl CedarValue for time::Duration {
        fn to_expr(&self) -> RestrictedExpression {
            let ms = i64::try_from(self.whole_milliseconds()).unwrap_or(if self.is_negative() {
                i64::MIN
            } else {
                i64::MAX
            });
            Duration::from_millis(ms).to_expr()
        }
    }
}

#[cfg(feature = "rust_decimal")]
mod rust_decimal_impls {
    use super::*;

    impl From<rust_decimal::Decimal> for Decimal {
        /// Rounds to 4 decimal places (midpoint away from zero). Panics beyond Cedar's range
        /// (about ±922 trillion).
        fn from(d: rust_decimal::Decimal) -> Self {
            let mut r =
                d.round_dp_with_strategy(4, rust_decimal::RoundingStrategy::MidpointAwayFromZero);
            r.rescale(4);
            let scaled = i64::try_from(r.mantissa()).unwrap_or_else(|_| {
                panic!("typed-cedar: {d} is outside the range of a Cedar decimal")
            });
            Decimal(scaled)
        }
    }

    impl ValueType for rust_decimal::Decimal {
        type Kind = kinds::Decimal;
    }
    #[cfg(feature = "engine")]
    impl CedarValue for rust_decimal::Decimal {
        /// Rounds to 4 decimal places; panics beyond Cedar's range (about ±922 trillion).
        fn to_expr(&self) -> RestrictedExpression {
            Decimal::from(*self).to_expr()
        }
    }
}

#[cfg(feature = "ipnet")]
mod ipnet_impls {
    use super::*;

    macro_rules! net {
        ($($ty:ty),*) => {$(
            impl ValueType for $ty {
                type Kind = kinds::IpAddr;
            }
            #[cfg(feature = "engine")]
            impl CedarValue for $ty {
                fn to_expr(&self) -> RestrictedExpression { RestrictedExpression::new_ip(self.to_string()) }
            }
        )*};
    }
    net!(ipnet::IpNet, ipnet::Ipv4Net, ipnet::Ipv6Net);

    impl From<ipnet::IpNet> for IpNet {
        fn from(n: ipnet::IpNet) -> Self {
            Self {
                addr: n.addr(),
                prefix: Some(n.prefix_len()),
            }
        }
    }
}

#[cfg(feature = "uuid")]
impl ValueType for uuid::Uuid {
    type Kind = kinds::Str;
}
#[cfg(all(feature = "engine", feature = "uuid"))]
impl CedarValue for uuid::Uuid {
    fn to_expr(&self) -> RestrictedExpression {
        RestrictedExpression::new_string(self.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimal() {
        assert_eq!(Decimal::parse("0.85").unwrap().scaled(), 8500);
        assert_eq!(Decimal::parse("-12.5").unwrap().to_string(), "-12.5");
        assert_eq!(Decimal::parse("3").unwrap().to_string(), "3.0");
        assert!(Decimal::parse("0.12345").is_err());
        assert!(Decimal::parse("1.").is_err());
        assert!(Decimal::parse("abc").is_err());
        assert!(Decimal::parse("922337203685478.0").is_err());
    }

    #[test]
    fn datetime() {
        let d = Datetime::parse("2024-02-29T12:30:00.250+0100").unwrap();
        assert_eq!(d.to_string(), "2024-02-29T11:30:00.250Z");
        assert_eq!(Datetime::parse("1970-01-01").unwrap().unix_millis(), 0);
        assert_eq!(Datetime::parse("0000-01-01").unwrap().unix_millis(), MIN_MS);
        assert_eq!(
            Datetime::parse("9999-12-31T23:59:59.999Z")
                .unwrap()
                .unix_millis(),
            MAX_MS
        );
        assert!(Datetime::parse("2023-02-29").is_err());
        assert!(Datetime::parse("2024-01-01T25:00:00Z").is_err());
        assert!(Datetime::parse("2024-01-01T10:00:00").is_err());
        assert_eq!(
            Datetime::from_unix_millis(-1).unwrap().to_string(),
            "1969-12-31T23:59:59.999Z"
        );
    }

    #[test]
    fn duration() {
        assert_eq!(Duration::parse("1h30m").unwrap().millis(), 5_400_000);
        assert_eq!(Duration::parse("-2d").unwrap().to_string(), "-2d");
        assert_eq!(
            Duration::parse("1d2h3m4s5ms").unwrap().to_string(),
            "1d2h3m4s5ms"
        );
        assert_eq!(Duration::from_millis(0).to_string(), "0ms");
        assert!(Duration::parse("1m1h").is_err());
        assert!(Duration::parse("5").is_err());
        assert!(Duration::parse("5x").is_err());
    }

    #[test]
    fn ipnet() {
        assert_eq!(
            IpNet::parse("10.0.0.0/8").unwrap().to_string(),
            "10.0.0.0/8"
        );
        assert!(IpNet::parse("10.0.0.0/33").is_err());
        assert!(IpNet::parse("::1/129").is_err());
        assert!(IpNet::parse("10.0.0.300").is_err());
    }
}
