//! `date` and `datetime` values are stored as UTC epoch milliseconds so `min` and `max`
//! never depend on the writer's time zone. A date is midnight UTC. A datetime with an offset
//! is converted to UTC; one without an offset is read as UTC, never as local time.

use chrono::{DateTime, NaiveDate, NaiveDateTime};

use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TemporalKind {
    Date,
    Datetime,
}

pub fn to_epoch_millis(text: &str, kind: TemporalKind) -> Result<i64> {
    let text = text.trim();
    let bad = || Error::InvalidIndexValue(format!("{text:?} is not a valid {kind:?}"));
    match kind {
        TemporalKind::Date => {
            let date = NaiveDate::parse_from_str(text, "%Y-%m-%d").map_err(|_| bad())?;
            Ok(date
                .and_hms_opt(0, 0, 0)
                .ok_or_else(bad)?
                .and_utc()
                .timestamp_millis())
        }
        TemporalKind::Datetime => {
            if let Ok(with_offset) = DateTime::parse_from_rfc3339(text) {
                return Ok(with_offset.timestamp_millis());
            }
            for format in [
                "%Y-%m-%dT%H:%M:%S%.f",
                "%Y-%m-%d %H:%M:%S%.f",
                "%Y-%m-%dT%H:%M",
            ] {
                if let Ok(naive) = NaiveDateTime::parse_from_str(text, format) {
                    return Ok(naive.and_utc().timestamp_millis());
                }
            }
            Err(bad())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use TemporalKind::{Date, Datetime};

    #[test]
    fn a_date_is_midnight_utc() {
        assert_eq!(to_epoch_millis("1970-01-02", Date).unwrap(), 86_400_000);
        assert_eq!(
            to_epoch_millis("2024-01-01", Date).unwrap(),
            to_epoch_millis("2024-01-01T00:00:00Z", Datetime).unwrap()
        );
    }

    #[test]
    fn offsets_convert_to_the_same_instant() {
        let utc = to_epoch_millis("2023-12-31T22:00:00Z", Datetime).unwrap();
        assert_eq!(
            to_epoch_millis("2024-01-01T00:00:00+02:00", Datetime).unwrap(),
            utc
        );
        assert_eq!(
            to_epoch_millis("2023-12-31T17:00:00-05:00", Datetime).unwrap(),
            utc
        );
    }

    #[test]
    fn a_datetime_without_an_offset_is_utc_and_keeps_milliseconds() {
        assert_eq!(
            to_epoch_millis("2024-01-01T00:00:00", Datetime).unwrap(),
            to_epoch_millis("2024-01-01T00:00:00Z", Datetime).unwrap()
        );
        assert_eq!(
            to_epoch_millis("1970-01-01T00:00:01.250", Datetime).unwrap(),
            1250
        );
    }

    #[test]
    fn invalid_text_is_refused() {
        for text in [
            "",
            "2024-13-01",
            "2024-02-30",
            "yesterday",
            "2024-01-01T25:00:00",
        ] {
            assert!(
                to_epoch_millis(text, Date).is_err() || text.len() > 10,
                "{text}"
            );
            assert!(to_epoch_millis(text, Datetime).is_err(), "{text}");
        }
    }
}
