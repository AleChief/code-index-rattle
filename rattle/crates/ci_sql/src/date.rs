//! Даты и время: `date`, `time`, `datetime`, `julianday`, `unixepoch`, `strftime`,
//! `timediff`. Перевод в местное время порт не делает: пояс машины ему неизвестен.

use crate::error::{NO_OFFSET, Res, unsupported};
use crate::func::Func;
use crate::number::{is_space, parse_real, real_to_int};
use crate::printf::{real_text, until_nul};
use crate::value::{Value, text_value};

/// Миллисекунды от начала юлианских дней до 1970-01-01.
const UNIX_ZERO: i64 = 210_866_760_000_000;
const DAY: i64 = 86_400_000;
/// 9999-12-31 23:59:59.999.
const LAST: i64 = 464_269_060_799_999;

/// Поля как в `struct DateTime`.
#[derive(Debug, Clone, Copy, Default)]
struct Moment {
    /// Юлианский день, умноженный на 86400000.
    jd: i64,
    year: i32,
    month: i32,
    day: i32,
    hour: i32,
    minute: i32,
    /// Пояс в минутах.
    zone: i32,
    second: f64,
    has_jd: bool,
    has_date: bool,
    has_time: bool,
    /// На столько дней день месяца больше последнего.
    floor: i32,
    /// В `second` лежит число из аргумента, ещё не истолкованное.
    raw: bool,
    error: bool,
    subsec: bool,
}

fn byte(text: &[u8], at: usize) -> u8 {
    text.get(at).copied().unwrap_or(0)
}

/// Поля вида «цифры, минимум, максимум, знак за ними»; сколько полей подошло.
fn digits(text: &[u8], mut at: usize, fields: &[(usize, i32, i32, u8)], out: &mut [i32]) -> usize {
    let mut count = 0;
    for (length, min, max, next) in fields {
        let mut value = 0;
        for _ in 0..*length {
            let b = byte(text, at);
            if !b.is_ascii_digit() {
                return count;
            }
            value = value * 10 + (b - b'0') as i32;
            at += 1;
        }
        if value < *min || value > *max || (*next != 0 && *next != byte(text, at)) {
            return count;
        }
        out[count] = value;
        at += 1;
        count += 1;
    }
    count
}

fn skip_spaces(text: &[u8], mut at: usize) -> usize {
    while is_space(byte(text, at)) {
        at += 1;
    }
    at
}

fn month_days(year: i32, month: i32) -> i32 {
    if (1 << month) & 0x15aa != 0 {
        31
    } else if month != 2 {
        30
    } else if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) {
        29
    } else {
        28
    }
}

impl Moment {
    fn fail(&mut self) {
        *self = Moment {
            error: true,
            ..Moment::default()
        };
    }

    /// Пояс `+03:00`, `Z` или ничего; `false` — лишний текст.
    fn zone_at(&mut self, text: &[u8], at: usize) -> bool {
        let mut at = skip_spaces(text, at);
        self.zone = 0;
        let sign = match byte(text, at) {
            b'-' => -1,
            b'+' => 1,
            b'Z' | b'z' => 0,
            b => return b == 0,
        };
        at += 1;
        if sign != 0 {
            let mut found = [0; 2];
            if digits(text, at, &[(2, 0, 14, b':'), (2, 0, 59, 0)], &mut found) != 2 {
                return false;
            }
            at += 5;
            self.zone = sign * (found[1] + found[0] * 60);
        }
        byte(text, skip_spaces(text, at)) == 0
    }

    /// `ЧЧ:ММ[:СС[.ССС]][пояс]`.
    fn time_at(&mut self, text: &[u8], mut at: usize) -> bool {
        let mut found = [0; 2];
        if digits(text, at, &[(2, 0, 24, b':'), (2, 0, 59, 0)], &mut found) != 2 {
            return false;
        }
        at += 5;
        let mut second = [0];
        let mut part = 0.0;
        if byte(text, at) == b':' {
            at += 1;
            if digits(text, at, &[(2, 0, 59, 0)], &mut second) != 1 {
                return false;
            }
            at += 2;
            if byte(text, at) == b'.' && byte(text, at + 1).is_ascii_digit() {
                let mut scale = 1.0;
                at += 1;
                while byte(text, at).is_ascii_digit() {
                    part = part * 10.0 + (text[at] - b'0') as f64;
                    scale *= 10.0;
                    at += 1;
                }
                part /= scale;
                if part > 0.999 {
                    part = 0.999;
                }
            }
        }
        if found[0] == 24 && (found[1] != 0 || second[0] != 0 || part != 0.0) {
            return false;
        }
        self.has_jd = false;
        self.raw = false;
        self.has_time = true;
        self.hour = found[0];
        self.minute = found[1];
        self.second = second[0] as f64 + part;
        self.zone_at(text, at)
    }

    /// `ГГГГ-ММ-ДД[ время]`.
    fn date_at(&mut self, text: &[u8]) -> bool {
        let minus = byte(text, 0) == b'-';
        let mut at = if minus { 1 } else { 0 };
        let mut found = [0; 3];
        let fields = [(4, 0, 14712, b'-'), (2, 1, 12, b'-'), (2, 1, 31, 0)];
        if digits(text, at, &fields, &mut found) != 3 {
            return false;
        }
        let [mut year, mut month, mut day] = found;
        at += 10;
        while is_space(byte(text, at)) || byte(text, at) == b'T' {
            at += 1;
        }
        if self.time_at(text, at) {
            if self.hour == 24 {
                let last = month_days(year, month);
                self.hour = 0;
                day += 1;
                if day > last {
                    day -= last;
                    month += 1;
                    if month > 12 {
                        month = 1;
                        year += 1;
                    }
                }
            }
        } else if byte(text, at) == 0 {
            self.has_time = false;
        } else {
            return false;
        }
        self.has_jd = false;
        self.has_date = true;
        self.year = if minus { -year } else { year };
        self.month = month;
        self.day = day;
        self.find_floor();
        if self.zone != 0 {
            self.find_jd();
        }
        true
    }

    fn find_floor(&mut self) {
        let last = month_days(self.year, self.month);
        self.floor = (self.day - last).max(0);
    }

    fn find_jd(&mut self) {
        if self.has_jd {
            return;
        }
        let (mut year, mut month, mut day) = (2000, 1, 1);
        if self.has_date {
            year = self.year;
            month = self.month;
            day = self.day;
        } else if self.has_time && self.hour == 24 {
            self.hour = 0;
            day = 2;
        }
        if !(-4713..=9999).contains(&year) || self.raw {
            self.fail();
            return;
        }
        if month <= 2 {
            year -= 1;
            month += 12;
        }
        let a = (year + 4800) / 100;
        let b = 38 - a + a / 4;
        let x1 = 36525 * (year + 4716) / 100;
        let x2 = 306001 * (month + 1) / 10000;
        self.jd = ((x1 + x2 + day + b) as f64 - 1524.5).mul_ms();
        self.has_jd = true;
        if self.has_time {
            self.jd += self.hour as i64 * 3_600_000
                + self.minute as i64 * 60_000
                + (self.second * 1000.0 + 0.5) as i64;
            if self.zone != 0 {
                self.jd -= self.zone as i64 * 60_000;
                self.clear();
            }
        }
    }

    fn valid_jd(&self) -> bool {
        (0..=LAST).contains(&self.jd)
    }

    fn find_date(&mut self) {
        if self.has_date {
            return;
        }
        if !self.has_jd {
            self.year = 2000;
            self.month = 1;
            self.day = 1;
        } else if !self.valid_jd() {
            self.fail();
            return;
        } else {
            let z = ((self.jd + 43_200_000) / DAY) as i32;
            let alpha = ((z as f64 + 32044.75) / 36524.25) as i32 - 52;
            let a = z + 1 + alpha - (alpha + 100) / 4 + 25;
            let b = a + 1524;
            let c = ((b as f64 - 122.1) / 365.25) as i32;
            let d = 36525 * (c & 32767) / 100;
            let e = ((b - d) as f64 / 30.6001) as i32;
            self.day = b - d - (30.6001 * e as f64) as i32;
            self.month = if e < 14 { e - 1 } else { e - 13 };
            self.year = if self.month > 2 { c - 4716 } else { c - 4715 };
        }
        self.has_date = true;
    }

    fn find_time(&mut self) {
        if self.has_time {
            return;
        }
        self.find_jd();
        let ms = ((self.jd.saturating_add(43_200_000)) % DAY) as i32;
        self.second = (ms % 60000) as f64 / 1000.0;
        let minutes = ms / 60000;
        self.minute = minutes % 60;
        self.hour = minutes / 60;
        self.raw = false;
        self.has_time = true;
    }

    fn find_all(&mut self) {
        self.find_date();
        self.find_time();
    }

    fn clear(&mut self) {
        self.has_date = false;
        self.has_time = false;
        self.zone = 0;
    }

    fn set_number(&mut self, r: f64) {
        self.second = r;
        self.raw = true;
        if (0.0..5373484.5).contains(&r) {
            self.jd = (r * 86400000.0 + 0.5) as i64;
            self.has_jd = true;
        }
    }

    fn set_unix(&mut self, r: f64) {
        self.clear();
        self.jd = (r + 0.5) as i64;
        self.has_jd = true;
        self.raw = false;
    }

    fn move_by(&mut self, ms: i64) {
        self.jd = self.jd.saturating_add(ms);
    }

    /// Перенести лишние месяцы в годы.
    fn carry_months(&mut self) {
        let extra = if self.month > 0 {
            (self.month - 1) / 12
        } else {
            (self.month - 12) / 12
        };
        self.year += extra;
        self.month -= extra * 12;
        self.find_floor();
    }
}

/// Дни в миллисекунды тем же порядком действий, что в SQLite.
trait Days {
    fn mul_ms(self) -> i64;
}

impl Days for f64 {
    fn mul_ms(self) -> i64 {
        (self * 86400000.0) as i64
    }
}

fn same(text: &[u8], word: &str) -> bool {
    text.eq_ignore_ascii_case(word.as_bytes())
}

fn tail<'t>(text: &'t [u8], prefix: &str) -> Option<&'t [u8]> {
    let head = text.get(..prefix.len())?;
    if same(head, prefix) {
        text.get(prefix.len()..)
    } else {
        None
    }
}

/// `start of …`, `end of …`: `false` — такого периода нет.
fn period(p: &mut Moment, name: &[u8], end: bool) -> bool {
    if !p.has_jd && !p.has_date && !p.has_time {
        return false;
    }
    p.find_date();
    p.has_time = true;
    p.raw = false;
    p.zone = 0;
    p.has_jd = false;
    p.hour = if end { 23 } else { 0 };
    p.minute = if end { 59 } else { 0 };
    p.second = if end { 59.999 } else { 0.0 };
    if same(name, "day") {
        return true;
    }
    if same(name, "year") {
        p.month = if end { 12 } else { 1 };
        p.day = if end { 31 } else { 1 };
        return true;
    }
    if !same(name, "month") {
        return false;
    }
    p.day = 1;
    if end {
        p.month += 1;
        if p.month > 12 {
            p.year += 1;
            p.month = 1;
        }
        p.find_floor();
        p.find_jd();
        p.move_by(-DAY);
        p.clear();
    }
    true
}

fn weekday(p: &mut Moment, text: &[u8]) -> bool {
    let found = parse_real(text);
    let day = real_to_int(found.value);
    let whole = found.value == day as f64;
    if !found.prefix || !found.whole || !(-6.0..=6.0).contains(&found.value) || !whole {
        return false;
    }
    p.find_all();
    p.zone = 0;
    p.has_jd = false;
    p.find_jd();
    let day = day.abs();
    let mut now = (p.jd + 129_600_000) / DAY % 7;
    if now != day {
        if now > day {
            now -= 7;
        }
        p.move_by((day - now) * DAY);
        if text.contains(&b'-') {
            p.move_by(-7 * DAY);
        }
    }
    p.clear();
    true
}

/// `NNN days`: имя, наибольшее число, секунд в единице.
const UNITS: &[(&str, f32, f64)] = &[
    ("second", 4.6427e+14, 1.0),
    ("minute", 7.7379e+12, 60.0),
    ("hour", 1.2897e+11, 3600.0),
    ("day", 5373485.0, 86400.0),
    ("month", 176546.0, 2592000.0),
    ("year", 14713.0, 31536000.0),
];

fn units(p: &mut Moment, text: &[u8], mut r: f64) -> bool {
    let mut name = text;
    if name.len() < 3 || name.len() > 10 {
        return false;
    }
    if name[name.len() - 1].eq_ignore_ascii_case(&b's') {
        name = &name[..name.len() - 1];
    }
    p.find_jd();
    let half = if r < 0.0 { -0.5 } else { 0.5 };
    p.floor = 0;
    let mut done = false;
    for (unit, limit, seconds) in UNITS {
        let limit = *limit as f64;
        if !same(name, unit) || r <= -limit || r >= limit {
            continue;
        }
        if *unit == "month" || *unit == "year" {
            p.find_all();
            if *unit == "month" {
                p.month += r as i32;
                p.carry_months();
            } else {
                p.year += r as i32;
                p.find_floor();
            }
            p.has_jd = false;
            r -= (r as i32) as f64;
        }
        p.find_jd();
        p.move_by((r * 1000.0 * *seconds + half) as i64);
        done = true;
        break;
    }
    p.clear();
    done
}

/// `±ГГГГ-ММ-ДД[ ЧЧ:ММ]`, `±ЧЧ:ММ[:СС]`, `±NNN единиц`.
fn shift(p: &mut Moment, text: &[u8]) -> bool {
    let first = byte(text, 0);
    let mut end = 1;
    let mut year = [0];
    while end < text.len() {
        let b = text[end];
        if b == b':' || is_space(b) {
            break;
        }
        if b == b'-'
            && ((end == 5 && digits(text, 1, &[(4, 0, 14712, 0)], &mut year) == 1)
                || (end == 6 && digits(text, 1, &[(5, 0, 14712, 0)], &mut year) == 1))
        {
            break;
        }
        end += 1;
    }
    let number = parse_real(&text[..end]);
    if !number.prefix || !number.whole {
        return false;
    }
    let mut from = 0;
    if byte(text, end) == b'-' {
        if first != b'+' && first != b'-' {
            return false;
        }
        let mut found = [0; 3];
        let fields = [(end - 1, 0, 14712, b'-'), (2, 0, 12, b'-'), (2, 0, 31, 0)];
        if digits(text, 1, &fields, &mut found) != 3 || found[1] >= 12 || found[2] >= 31 {
            return false;
        }
        p.find_all();
        p.has_jd = false;
        let sign = if first == b'-' { -1 } else { 1 };
        p.year += sign * found[0];
        p.month += sign * found[1];
        p.carry_months();
        p.find_jd();
        p.has_time = false;
        p.has_date = false;
        p.move_by((sign * found[2]) as i64 * DAY);
        let after = end + 6;
        if byte(text, after) == 0 {
            return true;
        }
        let mut time = [0; 2];
        let fields = [(2, 0, 24, b':'), (2, 0, 59, 0)];
        if !is_space(byte(text, after)) || digits(text, after + 1, &fields, &mut time) != 2 {
            return false;
        }
        from = after + 1;
        end = from + 2;
    }
    if byte(text, end) == b':' {
        if !byte(text, from).is_ascii_digit() {
            from += 1;
        }
        let mut time = Moment::default();
        if !time.time_at(text, from) {
            return false;
        }
        time.find_jd();
        let ms = (time.jd - 43_200_000) % DAY;
        p.find_jd();
        p.clear();
        p.move_by(if first == b'-' { -ms } else { ms });
        return true;
    }
    units(p, &text[skip_spaces(text, end)..], number.value)
}

/// Изменить момент; `false` — изменение не понято, ответ NULL.
fn modifier(p: &mut Moment, text: &[u8], number: usize) -> Res<bool> {
    let first = byte(text, 0).to_ascii_lowercase();
    if same(text, "localtime") || same(text, "utc") {
        return unsupported("местное время в функциях дат", NO_OFFSET);
    }
    if first == b'+' || first == b'-' || first.is_ascii_digit() {
        return Ok(shift(p, text));
    }
    if let Some(name) = tail(text, "start of ") {
        return Ok(period(p, name, false));
    }
    if let Some(name) = tail(text, "end of ") {
        return Ok(period(p, name, true));
    }
    if let Some(day) = tail(text, "weekday ") {
        return Ok(weekday(p, day));
    }
    if same(text, "subsec") || same(text, "subsecond") {
        p.subsec = true;
        return Ok(true);
    }
    if same(text, "ceiling") || same(text, "floor") {
        p.find_jd();
        if first == b'f' {
            p.move_by(-(p.floor as i64) * DAY);
        } else {
            p.floor = 0;
        }
        p.clear();
        return Ok(true);
    }
    if number > 1 {
        return Ok(false);
    }
    if same(text, "auto") {
        if !p.raw || p.has_jd {
            p.raw = false;
        } else if (-210866760000.0..=253402300799.0).contains(&p.second) {
            p.set_unix(p.second * 1000.0 + UNIX_ZERO as f64);
        }
        return Ok(true);
    }
    if same(text, "julianday") && p.has_jd && p.raw {
        p.raw = false;
        return Ok(true);
    }
    if same(text, "unixepoch") && p.raw {
        let r = p.second * 1000.0 + UNIX_ZERO as f64;
        if (0.0..464269060800000.0).contains(&r) {
            p.set_unix(r);
            return Ok(true);
        }
    }
    Ok(false)
}

/// Момент из аргументов; `None` — ответ NULL. `now` — юлианские миллисекунды.
fn moment(args: &[Value], now: i64) -> Res<Option<Moment>> {
    let mut p = Moment::default();
    let current = Moment {
        jd: now,
        has_jd: true,
        ..Moment::default()
    };
    match args.first() {
        None => return Ok(Some(current)),
        Some(Value::Null) => return Ok(None),
        Some(Value::Int(_) | Value::Real(_)) => p.set_number(args[0].as_real()),
        Some(value) => {
            let text = value.to_owned_text();
            let text = until_nul(text.as_str()).as_bytes();
            let mut date = Moment::default();
            let number = parse_real(text);
            if date.date_at(text) {
                p = date;
            } else if p.time_at(text, 0) {
            } else if same(text, "now") {
                p = current;
            } else if number.prefix && number.whole {
                p = Moment::default();
                p.set_number(number.value);
            } else if same(text, "subsec") || same(text, "subsecond") {
                p = Moment {
                    subsec: true,
                    ..current
                };
            } else {
                return Ok(None);
            }
        }
    }
    let mut number = 1;
    while number < args.len() {
        if args[number].is_null() {
            return Ok(None);
        }
        let text = args[number].to_owned_text();
        if !modifier(&mut p, until_nul(text.as_str()).as_bytes(), number)? {
            return Ok(None);
        }
        number += 1;
    }
    p.find_jd();
    if p.error || !p.valid_jd() {
        return Ok(None);
    }
    if args.len() == 1 && p.has_date && p.day > 28 {
        p.has_date = false;
    }
    Ok(Some(p))
}

fn date_text(p: &Moment) -> String {
    let sign = if p.year < 0 { "-" } else { "" };
    format!(
        "{sign}{:04}-{:02}-{:02}",
        p.year.abs() % 10000,
        p.month,
        p.day
    )
}

fn time_text(p: &Moment) -> String {
    if p.subsec {
        let ms = (1000.0 * p.second + 0.5) as i32;
        return format!(
            "{:02}:{:02}:{:02}.{:03}",
            p.hour,
            p.minute,
            ms / 1000 % 100,
            ms % 1000
        );
    }
    format!("{:02}:{:02}:{:02}", p.hour, p.minute, p.second as i32)
}

/// Дней после 1 января.
fn year_day(p: &Moment) -> i64 {
    let mut first = *p;
    first.has_jd = false;
    first.month = 1;
    first.day = 1;
    first.find_jd();
    (p.jd - first.jd + 43_200_000) / DAY
}

/// Дней после понедельника.
fn after_monday(p: &Moment) -> i64 {
    (p.jd + 43_200_000) / DAY % 7
}

fn after_sunday(p: &Moment) -> i64 {
    (p.jd + 129_600_000) / DAY % 7
}

fn thursday(p: &Moment) -> Moment {
    let mut out = *p;
    out.move_by((3 - after_monday(p)) * DAY);
    out.has_date = false;
    out.find_date();
    out
}

fn four(year: i32) -> String {
    if year < 0 {
        format!("-{:03}", -year)
    } else {
        format!("{year:04}")
    }
}

/// Одна буква `strftime`; `None` — такой нет.
fn piece(p: &Moment, letter: u8) -> Option<String> {
    let twelve = if p.hour % 12 == 0 { 12 } else { p.hour % 12 };
    Some(match letter {
        b'd' => format!("{:02}", p.day),
        b'e' => format!("{:2}", p.day),
        b'f' => real_text(b'f', 3, false, true, 6, p.second.min(59.999)),
        b'F' => format!("{}-{:02}-{:02}", four(p.year), p.month, p.day),
        b'G' => four(thursday(p).year),
        b'g' => format!("{:02}", thursday(p).year % 100),
        b'H' => format!("{:02}", p.hour),
        b'k' => format!("{:2}", p.hour),
        b'I' => format!("{twelve:02}"),
        b'l' => format!("{twelve:2}"),
        b'j' => format!("{:03}", year_day(p) + 1),
        b'J' => real_text(b'g', 16, false, false, 0, p.jd as f64 / 86400000.0),
        b'm' => format!("{:02}", p.month),
        b'M' => format!("{:02}", p.minute),
        b'p' => (if p.hour >= 12 { "PM" } else { "AM" }).to_string(),
        b'P' => (if p.hour >= 12 { "pm" } else { "am" }).to_string(),
        b'R' => format!("{:02}:{:02}", p.hour, p.minute),
        b's' if p.subsec => real_text(b'f', 3, false, false, 0, (p.jd - UNIX_ZERO) as f64 / 1000.0),
        b's' => (p.jd / 1000 - UNIX_ZERO / 1000).to_string(),
        b'S' => format!("{:02}", p.second as i32),
        b'T' => format!("{:02}:{:02}:{:02}", p.hour, p.minute, p.second as i32),
        b'u' if after_sunday(p) == 0 => "7".to_string(),
        b'u' | b'w' => after_sunday(p).to_string(),
        b'U' => format!("{:02}", (year_day(p) - after_sunday(p) + 7) / 7),
        b'V' => format!("{:02}", year_day(&thursday(p)) / 7 + 1),
        b'W' => format!("{:02}", (year_day(p) - after_monday(p) + 7) / 7),
        b'Y' => four(p.year),
        b'%' => "%".to_string(),
        _ => return None,
    })
}

fn strftime(args: &[Value], now: i64) -> Res<Option<String>> {
    let template = match args.first() {
        Some(value) if !value.is_null() => value.to_owned_text(),
        _ => return Ok(None),
    };
    let mut p = match moment(&args[1..], now)? {
        Some(p) => p,
        None => return Ok(None),
    };
    p.find_jd();
    p.find_all();
    let mut out = String::new();
    let mut chars = until_nul(template.as_str()).chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        let letter = match chars.next() {
            Some(c) if c.is_ascii() => c as u8,
            _ => return Ok(None),
        };
        match piece(&p, letter) {
            Some(text) => out.push_str(text.as_str()),
            None => return Ok(None),
        }
    }
    Ok(Some(out))
}

fn timediff(args: &[Value], now: i64) -> Res<Option<String>> {
    let (mut a, mut b) = match (moment(&args[..1], now)?, moment(&args[1..], now)?) {
        (Some(a), Some(b)) => (a, b),
        _ => return Ok(None),
    };
    a.find_all();
    b.find_all();
    let later = a.jd >= b.jd;
    let sign = if later { 1 } else { -1 };
    let mut years = sign * (a.year - b.year);
    if years != 0 {
        b.year = a.year;
        b.has_jd = false;
        b.find_jd();
    }
    let mut months = sign * (a.month - b.month);
    if months < 0 {
        years -= 1;
        months += 12;
    }
    if months != 0 {
        b.month = a.month;
        b.has_jd = false;
        b.find_jd();
    }
    while (later && a.jd < b.jd) || (!later && a.jd > b.jd) {
        months -= 1;
        if months < 0 {
            months = 11;
            years -= 1;
        }
        b.month -= sign;
        if b.month < 1 {
            b.month = 12;
            b.year -= 1;
        } else if b.month > 12 {
            b.month = 1;
            b.year += 1;
        }
        b.has_jd = false;
        b.find_jd();
        if b.error {
            return Ok(None);
        }
    }
    let mut rest = Moment {
        jd: (a.jd - b.jd).abs() + 148_699_540_800_000,
        has_jd: true,
        ..Moment::default()
    };
    rest.find_all();
    let second = real_text(b'f', 3, false, true, 6, rest.second);
    let mark = if later { '+' } else { '-' };
    Ok(Some(format!(
        "{mark}{}-{months:02}-{:02} {:02}:{:02}:{second}",
        four(years),
        rest.day - 1,
        rest.hour,
        rest.minute
    )))
}

/// Функция дат. `now` — миллисекунды от 1970 года.
pub fn call<'a>(func: Func, args: &[Value], now: i64) -> Res<Value<'a>> {
    let now = now.saturating_add(UNIX_ZERO);
    let text = match func {
        Func::StrfTime => strftime(args, now)?,
        Func::TimeDiff => timediff(args, now)?,
        _ => {
            let mut p = match moment(args, now)? {
                Some(p) => p,
                None => return Ok(Value::Null),
            };
            match func {
                Func::JulianDay => return Ok(Value::Real(p.jd as f64 / 86400000.0)),
                Func::UnixEpoch if p.subsec => {
                    return Ok(Value::Real((p.jd - UNIX_ZERO) as f64 / 1000.0));
                }
                Func::UnixEpoch => return Ok(Value::Int(p.jd / 1000 - UNIX_ZERO / 1000)),
                Func::Date | Func::CurrentDate => {
                    p.find_date();
                    Some(date_text(&p))
                }
                Func::Time | Func::CurrentTime => {
                    p.find_time();
                    Some(time_text(&p))
                }
                _ => {
                    p.find_all();
                    Some(format!("{} {}", date_text(&p), time_text(&p)))
                }
            }
        }
    };
    Ok(match text {
        Some(text) => text_value(text),
        None => Value::Null,
    })
}
