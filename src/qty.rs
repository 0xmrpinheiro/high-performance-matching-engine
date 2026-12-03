use std::str::FromStr;

use crate::decimal::{scaled_from_f64, scaled_from_str, ParseDecimalError};
use crate::Price;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Qty(u64);

impl Qty {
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
        self.0 as f64 / Price::SCALE as f64
    }
}

impl FromStr for Qty {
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
    fn qty_construction_and_access() {
        let q = Qty::new(50);
        assert_eq!(q.inner(), 50);
    }

    #[test]
    fn qty_fixed_point_conversion() {
        let q = Qty::from_f64(3.125).unwrap();
        assert_eq!(q.inner(), 312_500_000);
        assert_eq!(q.to_f64(), 3.125);
    }

    #[test]
    fn qty_from_f64_rejects_bad_values() {
        assert_eq!(Qty::from_f64(f64::NAN), None);
        assert_eq!(Qty::from_f64(f64::INFINITY), None);
        assert_eq!(Qty::from_f64(-1.0), None);
        assert_eq!(Qty::from_f64(1e30), None);
        assert_eq!(Qty::from_f64(1e-9), None);
    }

    #[test]
    fn qty_parses_exactly() {
        assert_eq!("65000.00".parse(), Ok(Qty::new(6_500_000_000_000)));
        assert!("0.123456789".parse::<Qty>().is_err());
        assert!("abc".parse::<Qty>().is_err());
    }

    #[test]
    fn qty_ordering() {
        let q1 = Qty::new(100);
        let q2 = Qty::new(200);
        assert!(q1 < q2);
    }
}
