//! Conversions shared by `Price` and `Qty`, which are both `u64` counts of
//! `1 / Price::SCALE`.

use std::error::Error;
use std::fmt;

use crate::Price;

const FRACTION_DIGITS: usize = 8;

/// Below this value (2^25) neighbouring floats are closer than half a step, so the
/// rounded result is always the step that was meant. From here on it can be off by one.
const F64_LIMIT: f64 = 33_554_432.0;

/// The text is not a plain decimal number that fits exactly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParseDecimalError;

impl fmt::Display for ParseDecimalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(
            "expected a decimal number from 0 to 184467440737.09551615 \
             with at most 8 digits after the point",
        )
    }
}

impl Error for ParseDecimalError {}

pub(crate) fn scaled_from_f64(value: f64) -> Option<u64> {
    // Also false for NaN.
    if !(0.0..F64_LIMIT).contains(&value) {
        return None;
    }
    let scaled = (value * Price::SCALE as f64).round();
    if scaled == 0.0 && value > 0.0 {
        return None;
    }
    Some(scaled as u64)
}

pub(crate) fn scaled_from_str(text: &str) -> Result<u64, ParseDecimalError> {
    let (whole, fraction) = match text.split_once('.') {
        Some((_, "")) => return Err(ParseDecimalError),
        Some(parts) => parts,
        None => (text, ""),
    };
    if whole.is_empty() || fraction.len() > FRACTION_DIGITS {
        return Err(ParseDecimalError);
    }

    let padding = "0".repeat(FRACTION_DIGITS - fraction.len());
    let mut scaled: u64 = 0;
    for byte in whole.bytes().chain(fraction.bytes()).chain(padding.bytes()) {
        if !byte.is_ascii_digit() {
            return Err(ParseDecimalError);
        }
        scaled = scaled
            .checked_mul(10)
            .and_then(|value| value.checked_add(u64::from(byte - b'0')))
            .ok_or(ParseDecimalError)?;
    }
    Ok(scaled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f64_rejects_values_that_are_not_a_usable_number() {
        for value in [
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            -1.0,
            -1e-6,
            -f64::MIN_POSITIVE,
            1e30,
            f64::MAX,
        ] {
            assert_eq!(scaled_from_f64(value), None, "{value}");
        }
    }

    #[test]
    fn f64_rejects_positive_values_that_round_to_zero() {
        assert_eq!(scaled_from_f64(1e-9), None);
        assert_eq!(scaled_from_f64(4.9e-9), None);
        assert_eq!(scaled_from_f64(f64::MIN_POSITIVE), None);
        assert_eq!(scaled_from_f64(5.1e-9), Some(1));
        assert_eq!(scaled_from_f64(1e-8), Some(1));
    }

    #[test]
    fn f64_accepts_zero_and_the_documented_maximum() {
        assert_eq!(scaled_from_f64(0.0), Some(0));
        assert_eq!(scaled_from_f64(-0.0), Some(0));
        let last = f64::from_bits(F64_LIMIT.to_bits() - 1);
        assert_eq!(scaled_from_f64(last), Some(3_355_443_200_000_000));
        assert_eq!(scaled_from_f64(F64_LIMIT), None);
        assert_eq!(scaled_from_f64(45_035_996.273_704_92), None);
        assert_eq!(scaled_from_f64(184_467_440_737.0), None);
    }

    #[test]
    fn f64_returns_every_step_that_was_written_below_the_limit() {
        let limit = 3_355_443_200_000_000;
        // The last steps before the limit, then a spread over the whole range.
        let steps = (limit - 20_000..limit).chain((0..limit).step_by(16_777_259 * 10));
        for scaled in steps {
            let value = scaled as f64 / Price::SCALE as f64;
            assert_eq!(scaled_from_f64(value), Some(scaled), "{value}");
        }
    }

    #[test]
    fn str_is_exact() {
        for (text, scaled) in [
            ("0", 0),
            ("0.00000000", 0),
            ("0.00000001", 1),
            ("0.1", 10_000_000),
            ("007.5", 750_000_000),
            ("65000.00", 6_500_000_000_000),
            ("90071992.54740993", 9_007_199_254_740_993),
            ("184467440737.09551615", u64::MAX),
        ] {
            assert_eq!(scaled_from_str(text), Ok(scaled), "{text}");
        }
    }

    #[test]
    fn str_rejects_everything_else() {
        for text in [
            "",
            ".",
            "1.",
            ".5",
            "-1",
            "-0",
            "+1",
            " 1",
            "1 ",
            "1e3",
            "1_000",
            "1,000",
            "1.2.3",
            "0x10",
            "abc",
            "NaN",
            "inf",
            "٣",
            "0.123456789",
            "0.100000000",
            "184467440737.09551616",
            "184467440738",
            "99999999999999999999999999",
        ] {
            assert_eq!(scaled_from_str(text), Err(ParseDecimalError), "{text:?}");
        }
    }
}
