//! Pure Files UI projections. Raw service timestamps/sorting remain unchanged.
use chrono::{DateTime, Local, TimeZone};

/// Local-time EN/RU labels, preprojected together so language can switch live
/// without IO or replacing the controller's selection/clipboard snapshot.
pub fn modified_labels(raw: &str) -> (String, String) {
    match DateTime::parse_from_rfc3339(raw) {
        Ok(date) => labels(&date.with_timezone(&Local)),
        Err(_) => ("—".into(), "—".into()),
    }
}

fn labels<T: TimeZone>(date: &DateTime<T>) -> (String, String)
where
    T::Offset: std::fmt::Display,
{
    (
        date.format("%m/%d/%Y, %I:%M:%S %p").to_string(),
        date.format("%d.%m.%Y, %H:%M:%S").to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn readable_labels_offsets_fraction_invalid_and_missing() {
        let date = DateTime::parse_from_rfc3339("2026-10-20T16:47:15.123456+03:00").unwrap();
        assert_eq!(
            labels(&date),
            (
                "10/20/2026, 04:47:15 PM".into(),
                "20.10.2026, 16:47:15".into()
            )
        );
        assert_eq!(
            modified_labels("2026-10-20T13:47:15Z"),
            modified_labels("2026-10-20T16:47:15.999+03:00")
        );
        for raw in ["", "unknown", "2026-99-20T00:00:00Z"] {
            assert_eq!(modified_labels(raw), ("—".into(), "—".into()));
        }
        let winter = DateTime::parse_from_rfc3339("2026-01-20T16:47:15-05:00").unwrap();
        assert_eq!(labels(&winter).1, "20.01.2026, 16:47:15");
    }
}
