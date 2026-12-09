//! Datas: escrita idêntica ao `datetime.isoformat()` do Python e leitura **tolerante**.

use chrono::{DateTime, NaiveDate, NaiveDateTime, SecondsFormat, TimeZone, Utc};

/// Formata como o Python: `2025-01-01T00:00:00+00:00`; microssegundos só se não forem zero.
///
/// Sempre UTC com sufixo `+00:00` (nunca `Z`), pois leitores existentes esperam esse formato.
#[must_use]
pub fn format_ts(dt: DateTime<Utc>) -> String {
    let precision = if dt.timestamp_subsec_micros() == 0 {
        SecondsFormat::Secs
    } else {
        SecondsFormat::Micros
    };
    dt.to_rfc3339_opts(precision, false)
}

/// Lê uma data em qualquer forma razoável (KB-4): RFC 3339 (`Z`/offset), data-hora sem fuso
/// (assume UTC, com `T` ou espaço), ou só a data (meia-noite UTC). `None` se não reconhecer.
#[must_use]
pub fn parse_ts(input: &str) -> Option<DateTime<Utc>> {
    let text = input.trim();
    if let Ok(dt) = DateTime::parse_from_rfc3339(text) {
        return Some(dt.with_timezone(&Utc));
    }
    for fmt in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(text, fmt) {
            return Some(Utc.from_utc_datetime(&naive));
        }
    }
    NaiveDate::parse_from_str(text, "%Y-%m-%d")
        .ok()
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .map(|naive| Utc.from_utc_datetime(&naive))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_like_python_isoformat() {
        let whole = Utc.with_ymd_and_hms(2025, 1, 1, 0, 0, 0).unwrap();
        assert_eq!(format_ts(whole), "2025-01-01T00:00:00+00:00");
        let micros = whole + chrono::Duration::microseconds(123_456);
        assert_eq!(format_ts(micros), "2025-01-01T00:00:00.123456+00:00");
    }

    #[test]
    fn parses_every_form_we_may_meet() {
        let expected = Utc.with_ymd_and_hms(2025, 1, 1, 0, 0, 0).unwrap();
        for ok in [
            "2025-01-01T00:00:00+00:00",
            "2025-01-01T00:00:00Z",
            "2025-01-01T03:00:00+03:00",
            "2025-01-01T00:00:00",
            "2025-01-01 00:00:00",
            "2025-01-01T00:00",
            "2025-01-01",
            "  2025-01-01  ",
        ] {
            assert_eq!(parse_ts(ok), Some(expected), "{ok}");
        }
        assert_eq!(
            parse_ts("2025-01-01T00:00:00.5"),
            Some(expected + chrono::Duration::milliseconds(500))
        );
        assert_eq!(parse_ts("ontem"), None);
        assert_eq!(parse_ts(""), None);
    }

    #[test]
    fn format_then_parse_round_trips() {
        let dt = Utc.with_ymd_and_hms(2024, 12, 31, 23, 59, 59).unwrap()
            + chrono::Duration::microseconds(7);
        assert_eq!(parse_ts(&format_ts(dt)), Some(dt));
    }
}
