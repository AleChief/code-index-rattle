//! Часовые пояса: файлы TZif из /usr/share/zoneinfo и строки POSIX TZ.
//!
//! Порядок поиска системного пояса — как у оригинала: `TZ`, затем
//! `/etc/localtime`. Пояс не нашёлся — считается UTC.

use crate::config::read_small;

const FOLDERS: [&str; 3] = [
    "/usr/share/zoneinfo",
    "/usr/share/lib/zoneinfo",
    "/etc/zoneinfo",
];

/// Границы моментов, которые различает оригинал.
pub const MIN_MOMENT: i64 = -377_705_023_201;
pub const MAX_MOMENT: i64 = 253_402_207_200;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Zone {
    /// Смещение до первого перехода, в секундах.
    first: i32,
    /// Момент перехода и смещение после него.
    changes: Vec<(i64, i32)>,
    /// Правило после последнего перехода.
    tail: Option<Rule>,
}

/// Правило POSIX TZ.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    standard: i32,
    summer: Option<Summer>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Summer {
    offset: i32,
    start: DayTime,
    end: DayTime,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DayTime {
    day: Day,
    second: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Day {
    /// 1..=365, 29 февраля не считается.
    Julian(i64),
    /// 0..=365 с учётом 29 февраля.
    Zero(i64),
    /// Месяц, неделя (5 — последняя), день недели (0 — воскресенье).
    Week(i64, i64, i64),
}

/// Что соответствует местному времени.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Local {
    One(i32),
    /// Часы переводили назад: такое время было дважды.
    Fold,
    /// Часы переводили вперёд: такого времени не было.
    Gap,
}

/// Дни от 1970-01-01 по григорианскому календарю.
pub fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let shifted = if month <= 2 { year - 1 } else { year };
    let era = shifted.div_euclid(400);
    let year_of_era = shifted.rem_euclid(400);
    let month_from_march = (month + 9).rem_euclid(12);
    let day_of_year = (153 * month_from_march + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Год, месяц и день по числу дней от 1970-01-01.
pub fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_from_march + 2) / 5 + 1;
    let month = if month_from_march < 10 {
        month_from_march + 3
    } else {
        month_from_march - 9
    };
    let year = year_of_era + era * 400 + if month <= 2 { 1 } else { 0 };
    (year, month, day)
}

pub fn is_leap(year: i64) -> bool {
    year.rem_euclid(4) == 0 && (year.rem_euclid(100) != 0 || year.rem_euclid(400) == 0)
}

pub fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap(year) {
                29
            } else {
                28
            }
        }
        _ => 31,
    }
}

impl Zone {
    pub fn fixed(offset: i32) -> Zone {
        Zone {
            first: offset,
            changes: Vec::new(),
            tail: None,
        }
    }

    /// Пояс исполняющей машины.
    pub fn system() -> Zone {
        if let Some(value) = std::env::var_os("TZ") {
            return match value.to_str() {
                Some(text) => from_variable(text).unwrap_or_else(|| Zone::fixed(0)),
                None => Zone::fixed(0),
            };
        }
        from_path("/etc/localtime").unwrap_or_else(|| Zone::fixed(0))
    }

    /// Смещение в этот момент, в секундах.
    pub fn offset_at(&self, moment: i64) -> i32 {
        let mut low = 0;
        let mut high = self.changes.len();
        while low < high {
            let middle = (low + high) / 2;
            if self.changes[middle].0 <= moment {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        if low == self.changes.len() {
            if let Some(rule) = &self.tail {
                return rule.offset_at(moment);
            }
        }
        if low == 0 {
            self.first
        } else {
            self.changes[low - 1].1
        }
    }

    /// Какой момент соответствует местному времени (секунды без пояса).
    pub fn local(&self, naive: i64) -> Local {
        let mut offsets = vec![self.first];
        for change in self.changes.iter() {
            if !offsets.contains(&change.1) {
                offsets.push(change.1);
            }
        }
        if let Some(rule) = &self.tail {
            if !offsets.contains(&rule.standard) {
                offsets.push(rule.standard);
            }
            if let Some(summer) = &rule.summer {
                if !offsets.contains(&summer.offset) {
                    offsets.push(summer.offset);
                }
            }
        }
        let mut found = None;
        for offset in offsets.iter() {
            if self.offset_at(naive - *offset as i64) == *offset {
                if found.is_some() {
                    return Local::Fold;
                }
                found = Some(*offset);
            }
        }
        match found {
            Some(offset) => Local::One(offset),
            None => Local::Gap,
        }
    }
}

/// Значение переменной `TZ`: правило POSIX, имя пояса или путь к файлу.
fn from_variable(text: &str) -> Option<Zone> {
    if text.is_empty() {
        return Some(Zone::fixed(0));
    }
    let name = match text.strip_prefix(':') {
        Some(name) => name,
        None => {
            if let Some(rule) = parse_rule(text.as_bytes()) {
                return Some(Zone {
                    first: rule.standard,
                    changes: Vec::new(),
                    tail: Some(rule),
                });
            }
            text
        }
    };
    if let Some(at) = name.rfind("zoneinfo/") {
        if let Some(zone) = by_name(&name[at + 9..]) {
            return Some(zone);
        }
    } else if let Some(zone) = by_name(name) {
        return Some(zone);
    }
    from_path(name)
}

/// Файл пояса; если это ссылка внутрь базы, сначала ищется пояс с таким именем.
fn from_path(path: &str) -> Option<Zone> {
    if let Ok(target) = std::fs::read_link(path) {
        if let Some(target) = target.to_str() {
            if let Some(at) = target.rfind("zoneinfo/") {
                if let Some(zone) = by_name(&target[at + 9..]) {
                    return Some(zone);
                }
            }
        }
    }
    parse_tzif(&read_small(path)?)
}

/// Пояс из базы; регистр имени не важен.
pub fn by_name(name: &str) -> Option<Zone> {
    if name.eq_ignore_ascii_case("UTC") || name.eq_ignore_ascii_case("Etc/Unknown") {
        return Some(Zone::fixed(0));
    }
    let mut folders = Vec::new();
    if let Ok(folder) = std::env::var("TZDIR") {
        folders.push(folder);
    }
    for folder in FOLDERS.iter() {
        folders.push(folder.to_string());
    }
    let folder = folders
        .into_iter()
        .find(|folder: &String| crate::odb::is_dir(folder))?;
    let mut path = folder;
    for part in name.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return None;
        }
        let mut found = None;
        for child in crate::odb::list_names(&path) {
            if child == part {
                found = Some(child);
                break;
            }
            if child.eq_ignore_ascii_case(part) {
                found = Some(child);
            }
        }
        path = format!("{path}/{}", found?);
    }
    parse_tzif(&read_small(&path)?)
}

struct Header {
    is_ut: usize,
    is_std: usize,
    leaps: usize,
    times: usize,
    types: usize,
    chars: usize,
}

fn read_header(raw: &[u8], at: usize) -> Option<(u8, Header)> {
    let head = raw.get(at..at + 44)?;
    if &head[..4] != b"TZif" {
        return None;
    }
    let number = |index: usize| crate::paged::be32(head, 20 + index * 4) as usize;
    let header = Header {
        is_ut: number(0),
        is_std: number(1),
        leaps: number(2),
        times: number(3),
        types: number(4),
        chars: number(5),
    };
    let biggest = header
        .is_ut
        .max(header.is_std)
        .max(header.leaps)
        .max(header.times)
        .max(header.types)
        .max(header.chars);
    if biggest > raw.len() || header.types == 0 {
        return None;
    }
    Some((head[4], header))
}

fn block_size(header: &Header, width: usize) -> usize {
    header.times * width
        + header.times
        + header.types * 6
        + header.chars
        + header.leaps * (width + 4)
        + header.is_std
        + header.is_ut
}

/// Разобрать файл TZif (RFC 8536).
pub fn parse_tzif(raw: &[u8]) -> Option<Zone> {
    let (version, first) = read_header(raw, 0)?;
    if version == 0 {
        return read_block(raw, 44, &first, 4, None);
    }
    let second_at = 44 + block_size(&first, 4);
    let (_, second) = read_header(raw, second_at)?;
    let at = second_at + 44;
    let end = at + block_size(&second, 8);
    let footer = raw.get(end..)?.strip_prefix(b"\n")?;
    let stop = footer.iter().position(|byte| *byte == b'\n')?;
    let tail = if stop == 0 {
        None
    } else {
        Some(parse_rule(&footer[..stop])?)
    };
    read_block(raw, at, &second, 8, tail)
}

fn read_block(
    raw: &[u8],
    at: usize,
    header: &Header,
    width: usize,
    tail: Option<Rule>,
) -> Option<Zone> {
    let block = raw.get(at..at + block_size(header, width))?;
    let kinds = header.times * width;
    let types = kinds + header.times;
    let mut offsets = Vec::with_capacity(header.types);
    for index in 0..header.types {
        let offset = crate::paged::be32(block, types + index * 6) as i32;
        if offset.unsigned_abs() > 93_599 {
            return None;
        }
        offsets.push(offset);
    }
    let mut changes = Vec::with_capacity(header.times);
    let mut previous = i64::MIN;
    for index in 0..header.times {
        let moment = if width == 8 {
            crate::paged::be64(block, index * 8) as i64
        } else {
            crate::paged::be32(block, index * 4) as i32 as i64
        };
        if index > 0 && moment <= previous {
            return None;
        }
        previous = moment;
        changes.push((moment, *offsets.get(block[kinds + index] as usize)?));
    }
    Some(Zone {
        first: offsets[0],
        changes,
        tail,
    })
}

impl Rule {
    fn offset_at(&self, moment: i64) -> i32 {
        let summer = match &self.summer {
            Some(summer) => summer,
            None => return self.standard,
        };
        let year = civil_from_days(moment.div_euclid(86_400)).0;
        let start = summer.start.moment(year, self.standard as i64);
        let mut end = summer.end.moment(year, summer.offset as i64);
        let last = days_from_civil(year + 1, 1, 1) * 86_400;
        // Лето круглый год: правило кончается там же, где начинается следующее.
        if start == days_from_civil(year, 1, 1) * 86_400 && end + self.standard as i64 >= last {
            end = last;
        }
        let inside = if start <= end {
            start <= moment && moment < end
        } else {
            !(end <= moment && moment < start)
        };
        if inside { summer.offset } else { self.standard }
    }
}

impl DayTime {
    /// Момент перехода в этом году; за пределы года он не выходит.
    fn moment(&self, year: i64, offset: i64) -> i64 {
        let first = days_from_civil(year, 1, 1);
        let last = days_from_civil(year + 1, 1, 1) * 86_400 - 1;
        let day = match self.day {
            Day::Julian(day) => {
                let shift = if is_leap(year) && day >= 60 { 1 } else { 0 };
                first + day - 1 + shift
            }
            Day::Zero(day) => {
                if day == 365 && !is_leap(year) {
                    return last;
                }
                first + day
            }
            Day::Week(month, week, weekday) => {
                let start = days_from_civil(year, month, 1);
                // 1970-01-01 — четверг.
                let shift = (weekday - (start + 4).rem_euclid(7)).rem_euclid(7);
                let mut day = shift + (week - 1) * 7;
                while day >= days_in_month(year, month) {
                    day -= 7;
                }
                start + day
            }
        };
        (day * 86_400 + self.second - offset).clamp(first * 86_400, last)
    }
}

struct Cursor<'a> {
    text: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn peek(&self) -> Option<u8> {
        self.text.get(self.at).copied()
    }

    fn eat(&mut self, byte: u8) -> Option<()> {
        if self.peek() == Some(byte) {
            self.at += 1;
            Some(())
        } else {
            None
        }
    }

    fn number(&mut self, most: usize) -> Option<i64> {
        let mut value = 0i64;
        let mut count = 0;
        while count < most {
            match self.peek() {
                Some(byte) if byte.is_ascii_digit() => {
                    value = value * 10 + (byte - b'0') as i64;
                    self.at += 1;
                    count += 1;
                }
                _ => break,
            }
        }
        if count == 0 { None } else { Some(value) }
    }

    fn sign(&mut self) -> i64 {
        match self.peek() {
            Some(b'-') => {
                self.at += 1;
                -1
            }
            Some(b'+') => {
                self.at += 1;
                1
            }
            _ => 1,
        }
    }

    /// Сокращение пояса: от трёх букв или любое в угловых скобках.
    fn name(&mut self) -> Option<()> {
        let quoted = self.peek() == Some(b'<');
        if quoted {
            self.at += 1;
        }
        let start = self.at;
        while let Some(byte) = self.peek() {
            let good = byte.is_ascii_alphabetic()
                || (quoted && (byte.is_ascii_digit() || byte == b'+' || byte == b'-'));
            if !good {
                break;
            }
            self.at += 1;
        }
        let length = self.at - start;
        if quoted {
            self.eat(b'>')?;
        }
        if (3..=30).contains(&length) {
            Some(())
        } else {
            None
        }
    }

    /// `часы[:минуты[:секунды]]` без знака.
    fn clock(&mut self, digits: usize, most: i64) -> Option<i64> {
        let hours = self.number(digits)?;
        if hours > most {
            return None;
        }
        let mut total = hours * 3600;
        for scale in [60i64, 1] {
            if self.eat(b':').is_none() {
                break;
            }
            let start = self.at;
            let value = self.number(2)?;
            if self.at - start != 2 || value > 59 {
                return None;
            }
            total += value * scale;
        }
        Some(total)
    }

    fn day_time(&mut self) -> Option<DayTime> {
        let day = match self.peek()? {
            b'J' => {
                self.at += 1;
                let day = self.number(3)?;
                if !(1..=365).contains(&day) {
                    return None;
                }
                Day::Julian(day)
            }
            b'M' => {
                self.at += 1;
                let month = self.number(2)?;
                self.eat(b'.')?;
                let week = self.number(1)?;
                self.eat(b'.')?;
                let weekday = self.number(1)?;
                if !(1..=12).contains(&month) || !(1..=5).contains(&week) || weekday > 6 {
                    return None;
                }
                Day::Week(month, week, weekday)
            }
            _ => {
                let day = self.number(3)?;
                if day > 365 {
                    return None;
                }
                Day::Zero(day)
            }
        };
        let mut second = 7200;
        if self.eat(b'/').is_some() {
            let sign = self.sign();
            second = sign * self.clock(3, 167)?;
        }
        Some(DayTime { day, second })
    }
}

/// Строка POSIX TZ вместе с правилом перехода, если есть летнее время.
pub fn parse_rule(text: &[u8]) -> Option<Rule> {
    let mut cursor = Cursor { text, at: 0 };
    cursor.name()?;
    let sign = cursor.sign();
    // У POSIX знак обратный: `MSK-3` — это UTC+3.
    let standard = (-sign * cursor.clock(2, 24)?) as i32;
    let mut summer = None;
    if cursor.peek().is_some() {
        cursor.name()?;
        let mut offset = standard + 3600;
        if cursor.peek()? != b',' {
            let sign = cursor.sign();
            offset = (-sign * cursor.clock(2, 24)?) as i32;
        }
        cursor.eat(b',')?;
        let start = cursor.day_time()?;
        cursor.eat(b',')?;
        let end = cursor.day_time()?;
        summer = Some(Summer { offset, start, end });
    }
    if cursor.at != text.len() {
        return None;
    }
    Some(Rule { standard, summer })
}
