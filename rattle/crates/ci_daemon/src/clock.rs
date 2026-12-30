//! Время для ответов и журнала. Часового пояса у std нет, поэтому везде UTC.

use ci_index::clock::format;
use std::time::{SystemTime, UNIX_EPOCH};

/// Время в RFC 3339: `2026-12-24T02:09:28.330296455+00:00`. Дробная часть — 0, 3, 6 или 9 знаков.
pub fn rfc3339(time: SystemTime) -> String {
    let (seconds, nanos) = parts(time);
    let date = format(seconds).replace(' ', "T");
    let fraction = if nanos == 0 {
        String::new()
    } else if nanos % 1_000_000 == 0 {
        format!(".{:03}", nanos / 1_000_000)
    } else if nanos % 1000 == 0 {
        format!(".{:06}", nanos / 1000)
    } else {
        format!(".{nanos:09}")
    };
    format!("{date}{fraction}+00:00")
}

/// Отметка в начале строки журнала: `2026-12-24 02:09:28.330+00:00`.
pub fn journal(time: SystemTime) -> String {
    let (seconds, nanos) = parts(time);
    format!("{}.{:03}+00:00", format(seconds), nanos / 1_000_000)
}

fn parts(time: SystemTime) -> (i64, u32) {
    match time.duration_since(UNIX_EPOCH) {
        Ok(passed) => (
            i64::try_from(passed.as_secs()).unwrap_or(0),
            passed.subsec_nanos(),
        ),
        Err(_) => (0, 0),
    }
}
