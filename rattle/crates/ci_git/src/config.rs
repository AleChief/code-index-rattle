//! Настройки git: системные, личные, репозитория, рабочего дерева и из окружения.

use crate::clock::{Clock, Meter};
use crate::wildmatch::{CASEFOLD, PATHNAME, wildmatch_until};

/// Предел вложенности `include`.
const MAX_DEPTH: usize = 10;
/// Файл настроек длиннее этого — ошибка, а не повод занять всю память.
const MAX_FILE: u64 = 64 * 1024 * 1024;
/// Сколько всего байт настроек читать вместе с `include`. Каждый файл стоит ещё
/// `FILE_COST`: десяток строк `include` на каждом уровне — это миллиарды чтений.
const MAX_TOTAL: usize = 256 * 1024 * 1024;
const FILE_COST: usize = 16 * 1024;
/// Сколько настроек держать в памяти и сколько могут занять их имена: имя раздела
/// повторяется в имени каждого ключа.
const MAX_ENTRIES: usize = 1_000_000;
const MAX_NAMES: usize = 256 * 1024 * 1024;

#[derive(Clone, Debug, Default)]
pub struct Config {
    /// Имена разделов и ключей — строчными буквами, имя подраздела — как в файле.
    pub entries: Vec<(String, Option<String>)>,
}

/// Что известно о репозитории к моменту чтения: нужно условиям `includeIf`.
#[derive(Clone, Debug, Default)]
pub struct Place {
    pub git_dir: String,
    /// Короткое имя текущей ветки; пусто — HEAD отсоединён.
    pub branch: String,
    pub home: String,
    pub clock: Clock,
}

impl Config {
    /// Последнее значение ключа.
    pub fn get(&self, key: &str) -> Option<&str> {
        for (name, value) in self.entries.iter().rev() {
            if name == key {
                return value.as_deref();
            }
        }
        None
    }

    pub fn has(&self, key: &str) -> bool {
        self.entries
            .iter()
            .any(|entry: &(String, Option<String>)| entry.0 == key)
    }

    pub fn all(&self, key: &str) -> Vec<String> {
        let mut out = Vec::new();
        for (name, value) in self.entries.iter() {
            if name == key {
                if let Some(value) = value {
                    out.push(value.clone());
                }
            }
        }
        out
    }

    /// Логическое значение; ключ без `=` — истина. `None` — ключа нет или
    /// значение не логическое.
    pub fn flag(&self, key: &str) -> Option<bool> {
        for (name, value) in self.entries.iter().rev() {
            if name == key {
                return match value {
                    Some(value) => parse_bool(value),
                    None => Some(true),
                };
            }
        }
        None
    }

    pub fn number(&self, key: &str) -> Option<i64> {
        parse_number(self.get(key)?)
    }

    /// Настройки из окружения: `GIT_CONFIG_COUNT` и `GIT_CONFIG_PARAMETERS`.
    pub fn add_environment(&mut self) -> Result<(), String> {
        if let Ok(count) = std::env::var("GIT_CONFIG_COUNT") {
            let count: usize = match count.parse() {
                Ok(count) => count,
                Err(_) if count.is_empty() => 0,
                Err(_) => {
                    return Err("error: bogus count in GIT_CONFIG_COUNT\nfatal: unable to parse command-line config".to_string());
                }
            };
            for index in 0..count.min(100_000) {
                let key = std::env::var(format!("GIT_CONFIG_KEY_{index}"));
                let value = std::env::var(format!("GIT_CONFIG_VALUE_{index}"));
                let key = match key {
                    Ok(key) => key,
                    Err(_) => {
                        return Err(format!(
                            "error: missing config key GIT_CONFIG_KEY_{index}\nfatal: unable to parse command-line config"
                        ));
                    }
                };
                let value = match value {
                    Ok(value) => value,
                    Err(_) => {
                        return Err(format!(
                            "error: missing config value GIT_CONFIG_VALUE_{index}\nfatal: unable to parse command-line config"
                        ));
                    }
                };
                self.entries.push((canonical_key(&key), Some(value)));
            }
        }
        if let Ok(line) = std::env::var("GIT_CONFIG_PARAMETERS") {
            for (key, value) in parse_parameters(&line) {
                self.entries.push((canonical_key(&key), value));
            }
        }
        Ok(())
    }

    /// Дочитать файл; отсутствующий файл — не ошибка. `label` — путь в сообщениях.
    pub fn add_file(&mut self, path: &str, label: &str, place: &Place) -> Result<(), String> {
        let mut read = 0;
        self.add_nested(path, label, place, 0, &mut read)
    }

    fn add_nested(
        &mut self,
        path: &str,
        label: &str,
        place: &Place,
        depth: usize,
        read: &mut usize,
    ) -> Result<(), String> {
        let raw = match read_small(path) {
            Some(raw) => raw,
            None => return Ok(()),
        };
        let parsed = match parse(&raw) {
            Ok(parsed) => parsed,
            Err(line) => {
                return Err(format!("fatal: bad config line {line} in file {label}"));
            }
        };
        *read += raw.len() + FILE_COST;
        if *read > MAX_TOTAL || self.entries.len() + parsed.len() > MAX_ENTRIES {
            return Err(format!(
                "fatal: слишком много настроек: чтение остановлено на файле {label}"
            ));
        }
        if place.clock.is_over() {
            return Err(crate::failure::LATE.to_string());
        }
        for (name, value) in parsed.into_iter() {
            let target = match included_path(&name, &value, path, place) {
                Some(target) => target,
                None => {
                    self.entries.push((name, value));
                    continue;
                }
            };
            self.entries.push((name, value));
            if depth + 1 > MAX_DEPTH {
                return Err(format!(
                    "fatal: exceeded maximum include depth ({MAX_DEPTH}) while including\n\t{target}\nfrom\n\t{label}\nThis might be due to circular includes."
                ));
            }
            self.add_nested(&target, &target, place, depth + 1, read)?;
        }
        Ok(())
    }
}

/// Прочитать файл разумного размера.
pub fn read_small(path: &str) -> Option<Vec<u8>> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return None;
    }
    std::fs::read(path).ok()
}

/// Раздел и ключ — строчными, подраздел — как есть.
fn canonical_key(key: &str) -> String {
    let first = match key.find('.') {
        Some(first) => first,
        None => return key.to_ascii_lowercase(),
    };
    let last = match key.rfind('.') {
        Some(last) => last,
        None => first,
    };
    if first == last {
        return key.to_ascii_lowercase();
    }
    format!(
        "{}{}{}",
        key[..first].to_ascii_lowercase(),
        &key[first..last],
        key[last..].to_ascii_lowercase()
    )
}

/// `'ключ=значение'` или `'ключ'='значение'` через пробел, кавычки — как в shell.
fn parse_parameters(line: &str) -> Vec<(String, Option<String>)> {
    let bytes = line.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b' ' {
            at += 1;
            continue;
        }
        let (word, next) = match unquote(bytes, at) {
            Some(parts) => parts,
            None => return out,
        };
        at = next;
        if at < bytes.len() && bytes[at] == b'=' {
            at += 1;
            if at < bytes.len() && bytes[at] == b'\'' {
                match unquote(bytes, at) {
                    Some((value, next)) => {
                        out.push((word, Some(value)));
                        at = next;
                    }
                    None => return out,
                }
            } else {
                out.push((word, None));
            }
            continue;
        }
        match word.split_once('=') {
            Some((key, value)) => out.push((key.to_string(), Some(value.to_string()))),
            None => out.push((word, None)),
        }
    }
    out
}

fn unquote(bytes: &[u8], start: usize) -> Option<(String, usize)> {
    if *bytes.get(start)? != b'\'' {
        return None;
    }
    let mut out = Vec::new();
    let mut at = start + 1;
    loop {
        let byte = *bytes.get(at)?;
        at += 1;
        if byte != b'\'' {
            out.push(byte);
            continue;
        }
        // Между кавычками бывает экранированный знак: `'\''` или `'\!'`.
        if bytes.get(at) == Some(&b'\\') && bytes.get(at + 2) == Some(&b'\'') {
            out.push(*bytes.get(at + 1)?);
            at += 3;
            continue;
        }
        return Some((String::from_utf8_lossy(&out).to_string(), at));
    }
}

pub fn parse_bool(value: &str) -> Option<bool> {
    let lower = value.to_ascii_lowercase();
    match lower.as_str() {
        "true" | "yes" | "on" => Some(true),
        "false" | "no" | "off" | "" => Some(false),
        _ => parse_number(value).map(|number: i64| number != 0),
    }
}

/// Целое с необязательным множителем `k`, `m`, `g`.
pub fn parse_number(value: &str) -> Option<i64> {
    let value = value.trim_start();
    let last = value.chars().last()?;
    let (digits, scale) = match last {
        'k' | 'K' => (&value[..value.len() - 1], 1024),
        'm' | 'M' => (&value[..value.len() - 1], 1024 * 1024),
        'g' | 'G' => (&value[..value.len() - 1], 1024 * 1024 * 1024),
        _ => (value, 1),
    };
    let (sign, digits) = match digits.strip_prefix('-') {
        Some(rest) => (-1i64, rest),
        None => (1i64, digits.strip_prefix('+').unwrap_or(digits)),
    };
    let lower = digits.to_ascii_lowercase();
    let magnitude = if let Some(hex) = lower.strip_prefix("0x") {
        i64::from_str_radix(hex, 16).ok()?
    } else if lower.len() > 1 && lower.starts_with('0') {
        i64::from_str_radix(&lower[1..], 8).ok()?
    } else {
        lower.parse::<i64>().ok()?
    };
    magnitude.checked_mul(scale)?.checked_mul(sign)
}

/// Раскрыть `~/` в начале пути.
pub fn expand_home(path: &str, home: &str) -> String {
    if !home.is_empty() {
        if path == "~" {
            return home.to_string();
        }
        if let Some(rest) = path.strip_prefix("~/") {
            return format!("{home}/{rest}");
        }
    }
    path.to_string()
}

pub fn folder_of(path: &str) -> &str {
    match path.rfind('/') {
        Some(0) => "/",
        Some(at) => &path[..at],
        None => ".",
    }
}

fn included_path(name: &str, value: &Option<String>, file: &str, place: &Place) -> Option<String> {
    let value = value.as_ref()?;
    if name != "include.path" {
        let condition = name.strip_prefix("includeif.")?.strip_suffix(".path")?;
        if !condition_holds(condition, file, place) {
            return None;
        }
    }
    let target = expand_home(value, &place.home);
    if target.starts_with('/') {
        return Some(target);
    }
    Some(format!("{}/{target}", folder_of(file)))
}

fn condition_holds(condition: &str, file: &str, place: &Place) -> bool {
    if let Some(pattern) = condition.strip_prefix("gitdir:") {
        return inside_git_dir(pattern, file, place, 0);
    }
    if let Some(pattern) = condition.strip_prefix("gitdir/i:") {
        return inside_git_dir(pattern, file, place, CASEFOLD);
    }
    if let Some(pattern) = condition.strip_prefix("onbranch:") {
        if place.branch.is_empty() {
            return false;
        }
        let mut pattern = pattern.to_string();
        if pattern.ends_with('/') {
            pattern.push_str("**");
        }
        let mut meter = Meter::new(place.clock);
        return wildmatch_until(
            pattern.as_bytes(),
            place.branch.as_bytes(),
            PATHNAME,
            &mut meter,
        );
    }
    false
}

fn inside_git_dir(pattern: &str, file: &str, place: &Place, fold: u32) -> bool {
    if place.git_dir.is_empty() {
        return false;
    }
    let mut pattern = expand_home(pattern, &place.home);
    let mut prefix = 0;
    if let Some(rest) = pattern.strip_prefix("./") {
        let real = real_path(file);
        let folder = folder_of(&real).to_string();
        prefix = folder.len() + 1;
        pattern = format!("{folder}/{rest}");
    } else if !pattern.starts_with('/') {
        pattern = format!("**/{pattern}");
    }
    if pattern.ends_with('/') {
        pattern.push_str("**");
    }
    let mut meter = Meter::new(place.clock);
    for text in [real_path(&place.git_dir), place.git_dir.clone()] {
        let pattern = pattern.as_bytes();
        let text = text.as_bytes();
        if prefix > text.len() || prefix > pattern.len() {
            continue;
        }
        let same = if fold != 0 {
            pattern[..prefix].eq_ignore_ascii_case(&text[..prefix])
        } else {
            pattern[..prefix] == text[..prefix]
        };
        let flags = PATHNAME | fold;
        if same && wildmatch_until(&pattern[prefix..], &text[prefix..], flags, &mut meter) {
            return true;
        }
    }
    false
}

pub fn real_path(path: &str) -> String {
    match std::fs::canonicalize(path) {
        Ok(real) => match real.to_str() {
            Some(real) => real.to_string(),
            None => path.to_string(),
        },
        Err(_) => path.to_string(),
    }
}

struct Scanner<'a> {
    raw: &'a [u8],
    at: usize,
    line: usize,
    ended: bool,
}

impl<'a> Scanner<'a> {
    /// Следующий байт; `\r\n` — это `\n`, конец файла — тоже `\n`.
    fn next(&mut self) -> u8 {
        match self.raw.get(self.at) {
            Some(byte) => {
                self.at += 1;
                if *byte == b'\r' && self.raw.get(self.at) == Some(&b'\n') {
                    self.at += 1;
                    self.line += 1;
                    return b'\n';
                }
                if *byte == b'\n' {
                    self.line += 1;
                }
                *byte
            }
            None => {
                self.ended = true;
                self.line += 1;
                b'\n'
            }
        }
    }
}

fn is_space(byte: u8) -> bool {
    byte == b' ' || byte == b'\t' || byte == b'\n' || byte == b'\r'
}

fn is_key(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'-'
}

/// Разобрать файл; ошибка — номер строки.
pub fn parse(raw: &[u8]) -> Result<Vec<(String, Option<String>)>, usize> {
    let raw = raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(raw);
    let mut scanner = Scanner {
        raw,
        at: 0,
        line: 1,
        ended: false,
    };
    let mut out = Vec::new();
    let mut section: Vec<u8> = Vec::new();
    let mut comment = false;
    let mut names = 0;
    loop {
        let byte = scanner.next();
        if byte == b'\n' {
            if scanner.ended {
                return Ok(out);
            }
            comment = false;
            continue;
        }
        if comment || is_space(byte) {
            continue;
        }
        if byte == b'#' || byte == b';' {
            comment = true;
            continue;
        }
        if byte == b'[' {
            section = match parse_section(&mut scanner) {
                Some(section) if !section.is_empty() => section,
                _ => return Err(scanner.line),
            };
            section.push(b'.');
            continue;
        }
        if !byte.is_ascii_alphabetic() {
            return Err(scanner.line);
        }
        let mut name = section.clone();
        name.push(byte.to_ascii_lowercase());
        let mut byte = scanner.next();
        while is_key(byte) {
            name.push(byte.to_ascii_lowercase());
            byte = scanner.next();
        }
        while byte == b' ' || byte == b'\t' {
            byte = scanner.next();
        }
        let mut value = None;
        if byte != b'\n' {
            if byte != b'=' {
                return Err(scanner.line);
            }
            match parse_value(&mut scanner) {
                Some(text) => value = Some(String::from_utf8_lossy(&text).to_string()),
                None => return Err(scanner.line),
            }
        }
        names += name.len();
        if names > MAX_NAMES || out.len() >= MAX_ENTRIES {
            return Err(scanner.line);
        }
        out.push((String::from_utf8_lossy(&name).to_string(), value));
    }
}

fn parse_section(scanner: &mut Scanner) -> Option<Vec<u8>> {
    let mut name = Vec::new();
    loop {
        let mut byte = scanner.next();
        if scanner.ended {
            return None;
        }
        if byte == b']' {
            return Some(name);
        }
        if !is_space(byte) {
            if !is_key(byte) && byte != b'.' {
                return None;
            }
            name.push(byte.to_ascii_lowercase());
            continue;
        }
        while is_space(byte) {
            if byte == b'\n' {
                scanner.line -= 1;
                return None;
            }
            byte = scanner.next();
        }
        if byte != b'"' {
            return None;
        }
        name.push(b'.');
        loop {
            let mut byte = scanner.next();
            if byte == b'"' {
                break;
            }
            if byte == b'\\' {
                byte = scanner.next();
            }
            if byte == b'\n' {
                scanner.line -= 1;
                return None;
            }
            name.push(byte);
        }
        return if scanner.next() == b']' {
            Some(name)
        } else {
            None
        };
    }
}

fn parse_value(scanner: &mut Scanner) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut quoted = false;
    let mut comment = false;
    let mut spaces = 0;
    loop {
        let byte = scanner.next();
        if byte == b'\n' {
            if quoted {
                scanner.line -= 1;
                return None;
            }
            return Some(out);
        }
        if comment {
            continue;
        }
        if is_space(byte) && !quoted {
            if !out.is_empty() {
                spaces += 1;
            }
            continue;
        }
        if !quoted && (byte == b';' || byte == b'#') {
            comment = true;
            continue;
        }
        for _ in 0..spaces {
            out.push(b' ');
        }
        spaces = 0;
        if byte == b'\\' {
            match scanner.next() {
                b'\n' => {
                    if scanner.ended {
                        return Some(out);
                    }
                }
                b't' => out.push(b'\t'),
                b'b' => out.push(8),
                b'n' => out.push(b'\n'),
                b'\\' => out.push(b'\\'),
                b'"' => out.push(b'"'),
                _ => return None,
            }
            continue;
        }
        if byte == b'"' {
            quoted = !quoted;
            continue;
        }
        out.push(byte);
    }
}
