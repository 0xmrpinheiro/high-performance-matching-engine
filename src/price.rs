use std::str::FromStr;

use crate::decimal::{scaled_from_f64, scaled_from_str, ParseDecimalError};

pub const SCALE: u64 = 100_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Price(u64);

impl Price {
    pub const SCALE: u64 = 100_000_000;

    pub fn new(inner: u64) -> Self {
        Self(inner)
    }

    /// Converts a float, rounding to the nearest `1 / 10^8`.
    ///
    /// Returns `None` for NaN, infinities, negative values, positive values that
    /// would round to zero, and values from `2^25` (about 33.5 million) up, where
    /// a float is too coarse to give the exact step. Zero itself is accepted.
    ///
    /// For an exact conversion, or larger values, parse a string instead.
    pub fn from_f64(value: f64) -> Option<Self> {
        scaled_from_f64(value).map(Self)
    }

    pub fn inner(&self) -> u64 {
        self.0
    }

    pub fn to_f64(&self) -> f64 {
        self.0 as f64 / SCALE as f64
    }
}

impl FromStr for Price {
    type Err = ParseDecimalError;

    /// Reads a plain decimal such as `65000.25` exactly. Signs, exponents, spaces
    /// and more than 8 digits after the point are errors.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        scaled_from_str(text).map(Self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn price_construction_and_access() {
        let p = Price::new(100);
        assert_eq!(p.inner(), 100);
    }

    #[test]
    fn price_fixed_point_conversion() {
        let p = Price::from_f64(12.34).unwrap();
        assert_eq!(p.to_f64(), 12.34);
    }

    #[test]
    fn price_from_f64_rejects_bad_values() {
        assert_eq!(Price::from_f64(f64::NAN), None);
        assert_eq!(Price::from_f64(f64::INFINITY), None);
        assert_eq!(Price::from_f64(-1.0), None);
        assert_eq!(Price::from_f64(1e30), None);
        assert_eq!(Price::from_f64(1e-9), None);
    }

    #[test]
    fn price_parses_exactly() {
        assert_eq!("65000.00".parse(), Ok(Price::new(6_500_000_000_000)));
        assert!("0.123456789".parse::<Price>().is_err());
        assert!("abc".parse::<Price>().is_err());
    }

    #[test]
    fn price_ordering() {
        let p1 = Price::new(100);
        let p2 = Price::new(200);
        assert!(p1 < p2);
        assert!(p2 > p1);
    }
}
