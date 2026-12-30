//! Даты в аргументах инструментов: разбор, часовой пояс, запись момента.

use crate::failure::GitError;
use crate::tz::{
    Local, MAX_MOMENT, MIN_MOMENT, Zone, civil_from_days, days_from_civil, days_in_month,
};

/// Момент в ISO-8601 и обозначение его пояса.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moment {
    pub text: String,
    pub offset: String,
}

/// Курсор по строке даты. Числа читаются как в `strptime`: пробелы перед числом
/// пропускаются, знак допустим только у года.
struct Cursor<'a> {
    rest: &'a [u8],
}

impl Cursor<'_> {
    fn skip_spaces(&mut self) {
        while let Some(byte) = self.rest.first() {
            if !byte.is_ascii_whitespace() {
                break;
            }
            self.rest = &self.rest[1..];
        }
    }

    fn number(&mut self, width: usize) -> Option<i64> {
        self.skip_spaces();
        let mut value = 0;
        let mut count = 0;
        while count < width && count < self.rest.len() && self.rest[count].is_ascii_digit() {
            value = value * 10 + (self.rest[count] - b'0') as i64;
            count += 1;
        }
        self.rest = &self.rest[count..];
        if count == 0 { None } else { Some(value) }
    }

    /// Пробелы перед знаком недопустимы, а после него — можно.
    fn year(&mut self) -> Option<i64> {
        let sign = match self.rest.first() {
            Some(b'-') => -1,
            Some(b'+') => 1,
            _ => return self.number(4),
        };
        self.rest = &self.rest[1..];
        Some(sign * self.number(4)?)
    }

    fn within(&mut self, low: i64, high: i64) -> Option<i64> {
        let value = self.number(2)?;
        if value < low || value > high {
            None
        } else {
            Some(value)
        }
    }

    fn literal(&mut self, wanted: u8) -> Option<()> {
        if self.rest.first() != Some(&wanted) {
            return None;
        }
        self.rest = &self.rest[1..];
        Some(())
    }
}

/// Дата или дата со временем в секундах без пояса. Время после даты отделяет
/// пробел или `T`; у даты без времени второе значение ложно.
fn read_naive(text: &str) -> Option<(i64, bool)> {
    let mut cursor = Cursor {
        rest: text.as_bytes(),
    };
    let year = cursor.year()?;
    cursor.literal(b'-')?;
    let month = cursor.within(1, 12)?;
    cursor.literal(b'-')?;
    let day = cursor.within(1, 31)?;
    if day > days_in_month(year, month) {
        return None;
    }
    let date = days_from_civil(year, month, day) * 86_400;
    if cursor.rest.is_empty() {
        return Some((date, false));
    }
    if cursor.literal(b'T').is_none() {
        // Пробел в образце соответствует любому числу пробелов, даже ни одному.
        cursor.skip_spaces();
    }
    let hour = cursor.within(0, 23)?;
    cursor.literal(b':')?;
    let minute = cursor.within(0, 59)?;
    if !cursor.rest.is_empty() {
        return None;
    }
    Some((date + hour * 3600 + minute * 60, true))
}

/// Смещение `+03:00`, `-05:00`, `UTC` или `Z` в секундах.
pub fn parse_offset(text: &str) -> Option<i32> {
    let trimmed = text.trim();
    let body = if trimmed.eq_ignore_ascii_case("utc") || trimmed.eq_ignore_ascii_case("z") {
        "+00:00"
    } else {
        trimmed
    };
    let (head, tail) = match body.split_once(':') {
        Some(parts) => parts,
        None => return None,
    };
    if !(head.starts_with('+') || head.starts_with('-')) {
        return None;
    }
    let hours = head
        .trim_start_matches('+')
        .trim_start_matches('-')
        .parse::<i32>()
        .ok()?;
    let minutes = tail.parse::<i32>().ok()?;
    if !(0..=14).contains(&hours) || !(0..=59).contains(&minutes) {
        return None;
    }
    let size = hours * 3600 + minutes * 60;
    Some(if head.starts_with('-') { -size } else { size })
}

fn offset_text(offset: i32) -> String {
    let size = offset.unsigned_abs();
    let sign = if offset < 0 { '-' } else { '+' };
    let mut out = format!("{sign}{:02}:{:02}", size / 3600, size / 60 % 60);
    if size % 60 != 0 {
        out.push_str(&format!(":{:02}", size % 60));
    }
    out
}

fn describe(moment: i64, offset: i32) -> Moment {
    let local = moment + offset as i64;
    let (year, month, day) = civil_from_days(local.div_euclid(86_400));
    let seconds = local.rem_euclid(86_400);
    let offset = offset_text(offset);
    let text = format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}{offset}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    );
    Moment { text, offset }
}

/// Текущий момент. Пояс, который не разобрать, заменяет пояс машины.
pub fn now_in(tz: Option<&str>) -> Moment {
    let zone = match tz.and_then(parse_offset) {
        Some(offset) => Zone::fixed(offset),
        None => Zone::system(),
    };
    let now = crate::revparse::now();
    describe(now, zone.offset_at(now))
}

/// Дата из аргумента инструмента. Дата без времени означает начало дня или, если
/// `end_of_day`, его последнюю секунду.
pub fn parse_moment(
    alias: &str,
    input: &str,
    end_of_day: bool,
    tz: Option<&str>,
) -> Result<Moment, GitError> {
    let naive = match read_naive(input) {
        Some((naive, false)) if end_of_day => naive + 86_399,
        Some((naive, _)) => naive,
        None => {
            let message = format!(
                "не удалось разобрать '{input}': ожидается ревизия, YYYY-MM-DD, \
                 YYYY-MM-DD HH:MM или YYYY-MM-DDTHH:MM"
            );
            return Err(GitError::new(alias, message.as_str()).with_input(input));
        }
    };
    let text = match tz {
        Some(text) => text,
        None => return local_moment(alias, input, naive, &Zone::system()),
    };
    let offset = match parse_offset(text) {
        Some(offset) => offset,
        None => {
            let message =
                format!("не удалось разобрать часовой пояс '{text}': ожидается +03:00 или UTC");
            return Err(GitError::new(alias, message.as_str()).with_input(input));
        }
    };
    let moment = naive - offset as i64;
    if !(MIN_MOMENT..=MAX_MOMENT).contains(&moment) {
        let message = format!("момент '{input}' не существует в поясе {text}");
        return Err(GitError::new(alias, message.as_str()).with_input(input));
    }
    Ok(describe(moment, offset))
}

pub fn local_moment(alias: &str, input: &str, naive: i64, zone: &Zone) -> Result<Moment, GitError> {
    let (message, hint) = match zone.local(naive) {
        Local::One(offset) => {
            let moment = naive - offset as i64;
            if (MIN_MOMENT..=MAX_MOMENT).contains(&moment) {
                return Ok(describe(moment, offset));
            }
            (format!("локальный момент '{input}' вне диапазона"), None)
        }
        Local::Fold => (
            format!("локальный момент '{input}' неоднозначен из-за перехода часового пояса"),
            Some("укажите дату без времени, другое время или параметр tz"),
        ),
        Local::Gap => (
            format!("локальный момент '{input}' не существует из-за перехода часового пояса"),
            Some("укажите параметр tz со смещением, например +03:00"),
        ),
    };
    let error = GitError::new(alias, message.as_str()).with_input(input);
    Err(match hint {
        Some(hint) => error.with_hint(hint),
        None => error,
    })
}
