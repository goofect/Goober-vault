//! A number goes to exactly one of `value_int` and `value_num`. Doubles are exact only up to
//! 2^53, so an integer literal that fits `i64` is stored as an integer; everything else is a
//! double. The schema's CHECK refuses a row that sets both.

use serde_json::Number;

use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NumberColumns {
    pub value_int: Option<i64>,
    pub value_num: Option<f64>,
}

pub fn number_columns(number: &Number) -> Result<NumberColumns> {
    if let Some(int) = number.as_i64() {
        return Ok(NumberColumns {
            value_int: Some(int),
            value_num: None,
        });
    }
    // An integer above i64::MAX has no exact column; it falls to a double, like any real.
    match number.as_f64() {
        Some(real) if real.is_finite() => Ok(NumberColumns {
            value_int: None,
            value_num: Some(real),
        }),
        _ => Err(Error::InvalidIndexValue(format!(
            "{number} is not a finite number"
        ))),
    }
}

/// Parses number text (as written in a note) and routes it. `1.0` and `1e3` are doubles
/// even when their value is whole, so an authored real never turns into an integer.
pub fn parse_number_columns(text: &str) -> Result<NumberColumns> {
    let trimmed = text.trim();
    let number: Number = serde_json::from_str(trimmed)
        .map_err(|_| Error::InvalidIndexValue(format!("{trimmed:?} is not a number")))?;
    number_columns(&number)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integers_go_to_value_int_and_reals_to_value_num() {
        let int = parse_number_columns("9007199254740993").unwrap();
        assert_eq!(
            (int.value_int, int.value_num),
            (Some(9007199254740993), None)
        );
        let negative = parse_number_columns("-5").unwrap();
        assert_eq!(negative.value_int, Some(-5));
        for real in ["1.0", "2.5", "1e3", "-0.5"] {
            let columns = parse_number_columns(real).unwrap();
            assert_eq!(columns.value_int, None, "{real}");
            assert!(columns.value_num.is_some(), "{real}");
        }
    }

    #[test]
    fn never_sets_both_columns() {
        for text in [
            "0",
            "1",
            "1.0",
            "18446744073709551615",
            "1e308",
            "-9223372036854775808",
        ] {
            let columns = parse_number_columns(text).unwrap();
            assert!(
                columns.value_int.is_some() ^ columns.value_num.is_some(),
                "{text}"
            );
        }
    }

    #[test]
    fn the_integer_column_keeps_what_a_double_would_round() {
        let exact = parse_number_columns("9007199254740993").unwrap();
        assert_eq!(exact.value_int, Some(9_007_199_254_740_993));
        assert_eq!(9_007_199_254_740_993_i64 as f64, 9_007_199_254_740_992.0);
    }

    #[test]
    fn non_numbers_are_refused() {
        for text in ["", "abc", "NaN", "1,5", "true"] {
            assert!(parse_number_columns(text).is_err(), "{text:?}");
        }
    }
}
