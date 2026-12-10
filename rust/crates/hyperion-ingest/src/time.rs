//! Timestamps: OTLP sends unix nanoseconds, the database stores milliseconds, JSON prints three
//! decimals.

use chrono::{DateTime, SecondsFormat, Utc};

/// A unix-nanosecond timestamp as a UTC instant truncated to whole milliseconds, which is the
/// precision the `traces` and `spans` columns keep. `None` when the value is outside the range a
/// date can represent, which the caller turns into a rejection rather than a panic.
#[must_use]
pub(crate) fn from_unix_nanos(nanos: u64) -> Option<DateTime<Utc>> {
    let seconds = i64::try_from(nanos / 1_000_000_000).ok()?;
    let milliseconds = u32::try_from((nanos % 1_000_000_000) / 1_000_000).ok()?;
    DateTime::from_timestamp(seconds, milliseconds * 1_000_000)
}

/// The one instant format the conventions allow: RFC 3339, UTC, exactly three decimals.
#[must_use]
pub(crate) fn format(value: &DateTime<Utc>) -> String {
    value.to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// `#[serde(with = "rfc3339_millis")]` for a required instant.
pub(crate) mod rfc3339_millis {
    use chrono::{DateTime, Utc};
    use serde::{Deserialize, Deserializer, Serializer};

    pub(crate) fn serialize<S: Serializer>(
        value: &DateTime<Utc>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&super::format(value))
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<DateTime<Utc>, D::Error> {
        let raw = String::deserialize(deserializer)?;
        let parsed = DateTime::parse_from_rfc3339(&raw).map_err(serde::de::Error::custom)?;
        Ok(parsed.with_timezone(&Utc))
    }
}

/// `#[serde(with = "option_rfc3339_millis")]` for an instant that may be absent.
pub(crate) mod option_rfc3339_millis {
    use chrono::{DateTime, Utc};
    use serde::{Deserialize, Deserializer, Serializer};

    pub(crate) fn serialize<S: Serializer>(
        value: &Option<DateTime<Utc>>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match value {
            Some(instant) => serializer.serialize_some(&super::format(instant)),
            None => serializer.serialize_none(),
        }
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<DateTime<Utc>>, D::Error> {
        let raw = Option::<String>::deserialize(deserializer)?;
        match raw {
            None => Ok(None),
            Some(text) => {
                let parsed =
                    DateTime::parse_from_rfc3339(&text).map_err(serde::de::Error::custom)?;
                Ok(Some(parsed.with_timezone(&Utc)))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, reason = "tests")]

    use super::*;

    #[test]
    fn nanoseconds_become_milliseconds() {
        let instant = from_unix_nanos(1_544_712_660_123_456_789).expect("in range");
        assert_eq!(format(&instant), "2018-12-13T14:51:00.123Z");
    }

    #[test]
    fn whole_seconds_still_print_three_decimals() {
        let instant = from_unix_nanos(1_544_712_660_000_000_000).expect("in range");
        assert_eq!(format(&instant), "2018-12-13T14:51:00.000Z");
    }

    #[test]
    fn the_last_representable_nanosecond_does_not_panic() {
        assert!(from_unix_nanos(u64::MAX).is_some());
    }

    #[test]
    fn a_truncated_instant_round_trips_through_json() {
        #[derive(serde::Serialize, serde::Deserialize)]
        struct Holder(#[serde(with = "rfc3339_millis")] DateTime<Utc>);

        let instant = from_unix_nanos(1_544_712_660_999_999_999).expect("in range");
        let json = serde_json::to_string(&Holder(instant)).expect("serialises");
        assert_eq!(json, r#""2018-12-13T14:51:00.999Z""#);
        let back: Holder = serde_json::from_str(&json).expect("parses");
        assert_eq!(back.0, instant);
    }
}
