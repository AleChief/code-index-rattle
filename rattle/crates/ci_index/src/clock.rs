//! Время индексации в виде `ГГГГ-ММ-ДД ЧЧ:ММ:СС` (UTC), как в базе оригинала.

use std::time::{SystemTime, UNIX_EPOCH};

const DAY: i64 = 86_400;

/// Секунды Unix; всё, что раньше 1970 года, — ноль, как в оригинале.
pub fn seconds(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(passed) => i64::try_from(passed.as_secs()).unwrap_or(0),
        Err(_) => 0,
    }
}

pub fn now() -> String {
    format(seconds(SystemTime::now()))
}

/// Григорианский календарь со сдвигом начала года на март: високосный день в конце.
pub fn format(seconds: i64) -> String {
    let days = seconds.div_euclid(DAY) + 719_468;
    let rest = seconds.rem_euclid(DAY);
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = year_of_era + era * 400 + if month <= 2 { 1 } else { 0 };
    let (hour, minute, second) = (rest / 3600, rest / 60 % 60, rest % 60);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}")
}

fn number(text: &[u8], from: usize, to: usize) -> Option<i64> {
    let mut value = 0;
    let mut at = from;
    while at < to {
        if !text[at].is_ascii_digit() {
            return None;
        }
        value = value * 10 + (text[at] - b'0') as i64;
        at += 1;
    }
    Some(value)
}

/// Обратное к `format`. `None` — строка другого вида.
pub fn parse(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    if bytes.len() != 19
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b' '
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return None;
    }
    let year = number(bytes, 0, 4)?;
    let month = number(bytes, 5, 7)?;
    let day = number(bytes, 8, 10)?;
    let time = number(bytes, 11, 13)? * 3600 + number(bytes, 14, 16)? * 60 + number(bytes, 17, 19)?;
    if month < 1 || month > 12 {
        return None;
    }
    let shifted_year = if month <= 2 { year - 1 } else { year };
    let shifted_month = if month > 2 { month - 3 } else { month + 9 };
    let era = shifted_year.div_euclid(400);
    let year_of_era = shifted_year.rem_euclid(400);
    let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    Some((era * 146_097 + day_of_era - 719_468) * DAY + time)
}
