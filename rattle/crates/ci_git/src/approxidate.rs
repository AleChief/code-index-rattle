//! Даты в свободной форме: `2 days ago`, `yesterday`, `2024-01-02 10:00 +0300`.
//!
//! git принимает почти любой текст и из непонятного берёт что получится;
//! здесь повторены и его странности: на них опираются `@{…}` и `--before=`.

use crate::tz::{Local, Zone, civil_from_days, days_from_civil};

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const WEEKDAYS: [&str; 7] = [
    "Sundays",
    "Mondays",
    "Tuesdays",
    "Wednesdays",
    "Thursdays",
    "Fridays",
    "Saturdays",
];
const NUMBERS: [&str; 11] = [
    "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
];
const UNITS: [(&str, i32); 5] = [
    ("seconds", 1),
    ("minutes", 60),
    ("hours", 3600),
    ("days", 86_400),
    ("weeks", 604_800),
];
/// Сокращение пояса и смещение в часах вместе с летним временем.
const ZONES: [(&str, i32); 44] = [
    ("IDLW", -12),
    ("NT", -11),
    ("CAT", -10),
    ("HST", -10),
    ("HDT", -9),
    ("YST", -9),
    ("YDT", -8),
    ("PST", -8),
    ("PDT", -7),
    ("MST", -7),
    ("MDT", -6),
    ("CST", -6),
    ("CDT", -5),
    ("EST", -5),
    ("EDT", -4),
    ("AST", -3),
    ("ADT", -2),
    ("WAT", -1),
    ("GMT", 0),
    ("UTC", 0),
    ("Z", 0),
    ("WET", 0),
    ("BST", 1),
    ("CET", 1),
    ("MET", 1),
    ("MEWT", 1),
    ("MEST", 2),
    ("CEST", 2),
    ("MESZ", 2),
    ("FWT", 1),
    ("FST", 2),
    ("EET", 2),
    ("EEST", 3),
    ("WAST", 7),
    ("WADT", 8),
    ("CCT", 8),
    ("JST", 9),
    ("EAST", 10),
    ("EADT", 11),
    ("GST", 10),
    ("NZT", 12),
    ("NZST", 12),
    ("NZDT", 13),
    ("IDLE", 12),
];

/// Разобранная дата; `-1` — поле ещё не известно.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Moment {
    /// Год от 1900.
    year: i32,
    /// Месяц от 0.
    month: i32,
    day: i32,
    hour: i32,
    minute: i32,
    second: i32,
    weekday: i32,
}

fn letter(text: &[u8], at: usize) -> u8 {
    match text.get(at) {
        Some(byte) => *byte,
        None => 0,
    }
}

fn digit_at(text: &[u8], at: usize) -> bool {
    letter(text, at).is_ascii_digit()
}

/// Число с этого места: значение и место за ним. Переполнение — предел типа.
fn number(text: &[u8], start: usize) -> (u64, usize) {
    let mut at = start;
    let mut value = 0u64;
    let mut large = false;
    while digit_at(text, at) {
        let digit = (letter(text, at) - b'0') as u64;
        match value
            .checked_mul(10)
            .and_then(|value: u64| value.checked_add(digit))
        {
            Some(next) => value = next,
            None => large = true,
        }
        at += 1;
    }
    if large { (u64::MAX, at) } else { (value, at) }
}

/// То же со знаковым пределом.
fn signed(text: &[u8], start: usize) -> (i64, usize) {
    let (value, end) = number(text, start);
    (value.min(i64::MAX as u64) as i64, end)
}

/// Сколько знаков совпало со словом; 0 — это другое слово.
fn match_word(text: &[u8], at: usize, word: &str) -> usize {
    let word = word.as_bytes();
    let mut count = 0;
    loop {
        let byte = letter(text, at + count);
        if byte == 0 {
            return count;
        }
        if byte.eq_ignore_ascii_case(&letter(word, count)) {
            count += 1;
            continue;
        }
        return if byte.is_ascii_alphanumeric() {
            0
        } else {
            count
        };
    }
}

fn from_seconds(naive: i64) -> Moment {
    let days = naive.div_euclid(86_400);
    let rest = naive.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    Moment {
        year: (year - 1900).clamp(i32::MIN as i64, i32::MAX as i64) as i32,
        month: month as i32 - 1,
        day: day as i32,
        hour: (rest / 3600) as i32,
        minute: (rest / 60 % 60) as i32,
        second: (rest % 60) as i32,
        weekday: (days + 4).rem_euclid(7) as i32,
    }
}

fn to_seconds(moment: &Moment) -> i64 {
    let months = moment.year as i64 * 12 + moment.month as i64;
    let first = days_from_civil(1900 + months.div_euclid(12), months.rem_euclid(12) + 1, 1);
    (first + moment.day as i64 - 1) * 86_400
        + moment.hour as i64 * 3600
        + moment.minute as i64 * 60
        + moment.second as i64
}

fn local_fields(time: i64, zone: &Zone) -> Moment {
    from_seconds(time.saturating_add(zone.offset_at(time) as i64))
}

/// Местное время в момент: выпавшее при переводе часов берётся по старому поясу.
fn to_time(moment: &Moment, zone: &Zone) -> i64 {
    let naive = to_seconds(moment);
    match zone.local(naive) {
        Local::One(offset) => naive - offset as i64,
        Local::Fold => {
            let early = zone.offset_at(naive.saturating_sub(86_400));
            naive - early as i64
        }
        Local::Gap => naive - zone.offset_at(naive.saturating_sub(86_400)) as i64,
    }
}

/// Поля как время UTC; только 1970–2099 и только если всё известно.
fn plain_time(moment: &Moment) -> Option<i64> {
    let year = moment.year as i64 - 70;
    if !(0..=129).contains(&year) || !(0..=11).contains(&moment.month) {
        return None;
    }
    if moment.hour < 0 || moment.minute < 0 || moment.second < 0 {
        return None;
    }
    let time = to_seconds(moment);
    if time == -1 { None } else { Some(time) }
}

/// Записать дату, если она возможна. `now` — запрет на даты из будущего.
fn set_date(
    year: i32,
    month: i32,
    day: i32,
    refuse: Option<(&Moment, i64)>,
    moment: &mut Moment,
) -> bool {
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return false;
    }
    let mut check = *moment;
    check.month = month - 1;
    check.day = day;
    if year == -1 {
        match refuse {
            Some((now, _)) => check.year = now.year,
            None => {
                *moment = check;
                return false;
            }
        }
    } else if (1970..2100).contains(&year) {
        check.year = year - 1900;
    } else if year > 70 && year < 100 {
        check.year = year;
    } else if year < 38 {
        check.year = year.wrapping_add(100);
    } else {
        // Месяц и день git к этому времени уже записал.
        if refuse.is_none() {
            *moment = check;
        }
        return false;
    }
    if let Some((_, now)) = refuse {
        if let Some(time) = plain_time(&check) {
            if now + 10 * 86_400 < time {
                return false;
            }
        }
    }
    moment.month = check.month;
    moment.day = check.day;
    if year != -1 {
        moment.year = check.year;
    }
    true
}

fn set_time(hour: i64, minute: i64, second: i64, moment: &mut Moment) -> bool {
    if (0..=24).contains(&hour) && (0..60).contains(&minute) && (0..=60).contains(&second) {
        moment.hour = hour as i32;
        moment.minute = minute as i32;
        moment.second = second as i32;
        return true;
    }
    false
}

/// `число разделитель число [разделитель число]`: время или дата. Возвращает
/// место за разобранным.
fn match_numbers(
    text: &[u8],
    first: u64,
    end: usize,
    moment: &mut Moment,
    now: i64,
) -> Option<usize> {
    let mark = letter(text, end);
    let (second, mut at) = signed(text, end + 1);
    let mut third = -1i64;
    if letter(text, at) == mark && digit_at(text, at + 1) {
        let (value, after) = signed(text, at + 1);
        third = value;
        at = after;
    }
    if mark == b':' {
        if !set_time(first as i64, second, third.max(0), moment) {
            return None;
        }
        let dated = moment.year != -1 && moment.month != -1 && moment.day != -1;
        if letter(text, at) == b'.' && digit_at(text, at + 1) && dated {
            at = number(text, at + 1).1;
        }
        return Some(at);
    }
    let today = from_seconds(now);
    let refuse = Some((&today, now));
    let (one, two, three) = (first as i32, second as i32, third as i32);
    if first > 70
        && (set_date(one, two, three, None, moment) || set_date(one, three, two, None, moment))
    {
        return Some(at);
    }
    if mark != b'.' && set_date(three, one, two, refuse, moment) {
        return Some(at);
    }
    if set_date(three, two, one, refuse, moment) {
        return Some(at);
    }
    if mark == b'.' && set_date(three, one, two, refuse, moment) {
        return Some(at);
    }
    None
}

/// Состояние строгого разбора.
struct Strict {
    moment: Moment,
    /// Смещение пояса в минутах; -1 — не указано.
    offset: i32,
    exact: bool,
    now: i64,
}

impl Strict {
    fn blank(&self) -> bool {
        let moment = &self.moment;
        moment.year < 0
            && moment.month < 0
            && moment.day < 0
            && moment.hour < 0
            && moment.minute < 0
            && moment.second < 0
    }

    fn word(&mut self, text: &[u8], at: usize) -> usize {
        for index in 0..MONTHS.len() {
            let count = match_word(text, at, MONTHS[index]);
            if count >= 3 {
                self.moment.month = index as i32;
                return count;
            }
        }
        for index in 0..WEEKDAYS.len() {
            let count = match_word(text, at, WEEKDAYS[index]);
            if count >= 3 {
                self.moment.weekday = index as i32;
                return count;
            }
        }
        for (name, hours) in ZONES.iter() {
            let count = match_word(text, at, name);
            if count >= 3 || count == name.len() {
                if self.offset == -1 {
                    self.offset = 60 * hours;
                }
                return count;
            }
        }
        if match_word(text, at, "PM") == 2 {
            self.moment.hour = self.moment.hour % 12 + 12;
            return 2;
        }
        if match_word(text, at, "AM") == 2 {
            self.moment.hour %= 12;
            return 2;
        }
        if letter(text, at) == b'T' && digit_at(text, at + 1) && self.moment.hour == -1 {
            self.moment.minute = 0;
            self.moment.second = 0;
            return 1;
        }
        let mut count = 1;
        while letter(text, at + count).is_ascii_alphabetic() {
            count += 1;
        }
        count
    }

    fn digits(&mut self, text: &[u8], at: usize) -> usize {
        let (value, end) = number(text, at);
        if value >= 100_000_000 && self.blank() {
            // Год за пределами `int` функция gmtime не принимает.
            let time = value as i64;
            if time < 67_000_000_000_000_000 {
                self.moment = from_seconds(time);
                self.exact = true;
                return end - at;
            }
        }
        if matches!(letter(text, end), b':' | b'.' | b'/' | b'-') && digit_at(text, end + 1) {
            if let Some(after) = match_numbers(text, value, end, &mut self.moment, self.now) {
                return after - at;
            }
        }
        let count = end - at;
        let small = value as u32;
        if count == 8 || count == 6 {
            let (one, two, three) = (small / 10_000, small % 10_000 / 100, small % 100);
            if count == 8 {
                set_date(one as i32, two as i32, three as i32, None, &mut self.moment);
            } else if set_time(one as i64, two as i64, three as i64, &mut self.moment)
                && letter(text, end) == b'.'
                && digit_at(text, end + 1)
            {
                return number(text, end + 1).1 - at;
            }
            return count;
        }
        let moment = &mut self.moment;
        if moment.hour == -1 && moment.minute == 0 && moment.second == 0 {
            let (hour, minute) = if count == 4 {
                (value / 100, value % 100)
            } else {
                (value, 0)
            };
            if (count == 4 || count == 2) && set_time(hour as i64, minute as i64, 0, moment) {
                return count;
            }
            moment.minute = -1;
            moment.second = -1;
        }
        if count == 4 {
            if value <= 1400 && self.offset == -1 {
                self.offset = (value / 100 * 60 + value % 100) as i32;
            } else if value > 1900 && value < 2100 {
                moment.year = value as i32 - 1900;
            }
            return count;
        }
        if count > 2 {
            return count;
        }
        let value = value as i32;
        if value > 0 && value < 32 && moment.day < 0 {
            moment.day = value;
            return count;
        }
        if count == 2 && moment.year < 0 {
            if value < 10 && moment.day >= 0 {
                moment.year = value + 100;
                return count;
            }
            if value >= 70 {
                moment.year = value;
                return count;
            }
        }
        if value > 0 && value < 13 && moment.month < 0 {
            moment.month = value - 1;
        }
        count
    }

    fn zone(&mut self, text: &[u8], at: usize) -> usize {
        let (value, mut end) = number(text, at + 1);
        let mut hour = value as i32;
        let mut minute = 0;
        let count = end - at - 1;
        if count == 4 {
            minute = hour % 100;
            hour /= 100;
        } else if count != 2 {
            minute = 99;
        } else if letter(text, end) == b':' {
            let mut start = end + 1;
            while matches!(letter(text, start), b' ' | 9..=13) {
                start += 1;
            }
            let sign = letter(text, start);
            if sign == b'+' || sign == b'-' {
                start += 1;
            }
            let (value, after) = number(text, start);
            if after == start {
                // Числа нет: git остаётся сразу за двоеточием.
                end += 1;
                minute = 99;
            } else {
                end = after;
                minute = if sign == b'-' {
                    (value as i32).wrapping_neg()
                } else {
                    value as i32
                };
                if end - at - 1 != 5 {
                    minute = 99;
                }
            }
        }
        if minute < 60 && hour < 24 {
            let offset = hour.wrapping_mul(60).wrapping_add(minute);
            self.offset = if letter(text, at) == b'-' {
                offset.wrapping_neg()
            } else {
                offset
            };
        }
        end - at
    }
}

/// `@секунды смещение` — так git пишет даты в объектах.
fn header_date(text: &[u8]) -> Option<u64> {
    if !digit_at(text, 0) {
        return None;
    }
    let (time, end) = number(text, 0);
    if letter(text, end) != b' '
        || time == u64::MAX
        || !matches!(letter(text, end + 1), b'+' | b'-')
    {
        return None;
    }
    let after = number(text, end + 2).1;
    if after != end + 6 || !matches!(letter(text, after), 0 | b'\n') {
        return None;
    }
    Some(time)
}

/// Дата, в которой известны и день, и время. `None` — чего-то не хватает.
fn strict(text: &[u8], now: i64, zone: &Zone) -> Option<u64> {
    if text.first() == Some(&b'@') {
        if let Some(time) = header_date(&text[1..]) {
            return Some(time);
        }
    }
    let moment = Moment {
        year: -1,
        month: -1,
        day: -1,
        hour: -1,
        minute: -1,
        second: -1,
        weekday: 0,
    };
    let mut state = Strict {
        moment,
        offset: -1,
        exact: false,
        now,
    };
    let mut at = 0;
    loop {
        let byte = letter(text, at);
        if byte == 0 || byte == b'\n' {
            break;
        }
        at += if byte.is_ascii_alphabetic() {
            state.word(text, at)
        } else if byte.is_ascii_digit() {
            state.digits(text, at)
        } else if (byte == b'-' || byte == b'+') && digit_at(text, at + 1) {
            state.zone(text, at)
        } else {
            1
        };
    }
    let time = plain_time(&state.moment)?;
    if state.exact {
        return Some(time as u64);
    }
    let offset = if state.offset == -1 {
        (time - to_time(&state.moment, zone)) / 60
    } else {
        state.offset as i64
    };
    Some((time - offset * 60) as u64)
}

/// Состояние свободного разбора.
struct Loose<'a> {
    moment: Moment,
    now: Moment,
    zone: &'a Zone,
    pending: i32,
    touched: bool,
}

impl<'a> Loose<'a> {
    /// Дополнить дату сегодняшней и отступить на `back` секунд.
    fn settle(&mut self, back: i64) -> i64 {
        if self.moment.day < 0 {
            self.moment.day = self.now.day;
        }
        if self.moment.month < 0 {
            self.moment.month = self.now.month;
        }
        if self.moment.year < 0 {
            self.moment.year = self.now.year;
            if self.moment.month > self.now.month {
                self.moment.year -= 1;
            }
        }
        let time = to_time(&self.moment, self.zone).saturating_sub(back);
        self.moment = local_fields(time, self.zone);
        time
    }

    /// Отложенное число: день, затем месяц, затем год.
    fn flush(&mut self) {
        let value = self.pending;
        if value == 0 {
            return;
        }
        self.pending = 0;
        if self.moment.day < 0 && value < 32 {
            self.moment.day = value;
        } else if self.moment.month < 0 && value < 13 {
            // У наименьшего числа git получает наибольшее: `int` заворачивается.
            self.moment.month = value.wrapping_sub(1);
        } else if self.moment.year < 0 {
            if value > 1969 && value < 2100 {
                self.moment.year = value - 1900;
            } else if value > 69 && value < 100 {
                self.moment.year = value;
            } else if value < 38 {
                self.moment.year = value.wrapping_add(100);
            }
        }
    }

    fn hour(&mut self, hour: i32) {
        self.flush();
        if self.moment.hour < hour {
            self.settle(86_400);
        }
        self.moment.hour = hour;
        self.moment.minute = 0;
        self.moment.second = 0;
    }

    fn half(&mut self, shift: i32) {
        let value = self.pending;
        self.pending = 0;
        let mut hour = self.moment.hour;
        if value != 0 {
            hour = value;
            self.moment.minute = 0;
            self.moment.second = 0;
        }
        self.moment.hour = hour % 12 + shift;
    }

    fn special(&mut self, text: &[u8], at: usize) -> bool {
        for name in [
            "yesterday",
            "noon",
            "midnight",
            "tea",
            "PM",
            "AM",
            "never",
            "now",
        ] {
            if match_word(text, at, name) != name.len() {
                continue;
            }
            match name {
                "yesterday" => {
                    self.pending = 0;
                    self.settle(86_400);
                }
                "noon" => self.hour(12),
                "midnight" => self.hour(0),
                "tea" => self.hour(17),
                "PM" => self.half(12),
                "AM" => self.half(0),
                "never" => {
                    self.moment = local_fields(0, self.zone);
                    self.pending = 0;
                }
                _ => {
                    self.pending = 0;
                    self.settle(0);
                }
            }
            return true;
        }
        false
    }

    fn word(&mut self, text: &[u8], at: usize) {
        for index in 0..MONTHS.len() {
            if match_word(text, at, MONTHS[index]) >= 3 {
                self.moment.month = index as i32;
                self.touched = true;
                return;
            }
        }
        if self.special(text, at) {
            self.touched = true;
            return;
        }
        if self.pending == 0 {
            for index in 1..NUMBERS.len() {
                if match_word(text, at, NUMBERS[index]) == NUMBERS[index].len() {
                    self.pending = index as i32;
                    self.touched = true;
                    return;
                }
            }
            if match_word(text, at, "last") == 4 {
                self.pending = 1;
                self.touched = true;
            }
            return;
        }
        for (name, size) in UNITS.iter() {
            if match_word(text, at, name) >= name.len() - 1 {
                self.settle(size.wrapping_mul(self.pending) as i64);
                self.pending = 0;
                self.touched = true;
                return;
            }
        }
        for index in 0..WEEKDAYS.len() {
            if match_word(text, at, WEEKDAYS[index]) >= 3 {
                let mut weeks = self.pending.wrapping_sub(1);
                self.pending = 0;
                let mut days = self.moment.weekday - index as i32;
                if days <= 0 {
                    weeks = weeks.wrapping_add(1);
                }
                days = days.wrapping_add(weeks.wrapping_mul(7));
                self.settle(days.wrapping_mul(86_400) as i64);
                self.touched = true;
                return;
            }
        }
        if match_word(text, at, "months") >= 5 {
            self.settle(0);
            let months = self.moment.month as i64 - self.pending as i64;
            self.pending = 0;
            self.moment.year = self.moment.year.wrapping_add(months.div_euclid(12) as i32);
            self.moment.month = months.rem_euclid(12) as i32;
            self.touched = true;
            return;
        }
        if match_word(text, at, "years") >= 4 {
            self.settle(0);
            self.moment.year = self.moment.year.wrapping_sub(self.pending);
            self.pending = 0;
            self.touched = true;
        }
    }
}

/// Разобрать дату. Второе значение — нашлось ли в тексте хоть что-то похожее.
pub fn approxidate(text: &str, now: i64, zone: &Zone) -> (u64, bool) {
    let text = text.as_bytes();
    if let Some(time) = strict(text, now, zone) {
        return (time, true);
    }
    let today = local_fields(now, zone);
    let moment = Moment {
        year: -1,
        month: -1,
        day: -1,
        ..today
    };
    let mut state = Loose {
        moment,
        now: today,
        zone,
        pending: 0,
        touched: false,
    };
    let mut at = 0;
    loop {
        let byte = letter(text, at);
        if byte == 0 {
            break;
        }
        if byte.is_ascii_digit() {
            state.flush();
            state.touched = true;
            let (value, end) = number(text, at);
            if matches!(letter(text, end), b':' | b'.' | b'/' | b'-') && digit_at(text, end + 1) {
                if let Some(after) = match_numbers(text, value, end, &mut state.moment, now) {
                    at = after;
                    continue;
                }
            }
            // `Dec 02` — день, `0002` — ничего.
            if byte != b'0' || end - at <= 2 {
                state.pending = value as i32;
            }
            at = end;
        } else if byte.is_ascii_alphabetic() {
            state.word(text, at);
            at += 1;
            while letter(text, at).is_ascii_alphabetic() {
                at += 1;
            }
        } else {
            at += 1;
        }
    }
    state.flush();
    let touched = state.touched;
    (state.settle(0) as u64, touched)
}
