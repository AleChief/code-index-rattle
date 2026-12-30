//! Разбор команд оболочки: звенья цепочки, heredoc, переменные, смена каталога,
//! простое чтение через `sed` и `awk`.

use crate::paths::{is_absolute, join, normalize_dir};
use std::collections::BTreeMap;

/// Предел одного аргумента в Linux (MAX_ARG_STRLEN): команду длиннее оболочка не получит.
pub const MAX_COMMAND: usize = 131_072;
/// Предел звена после подстановки переменных: `a=xx; b=$a$a; c=$b$b; …` удваивает текст на
/// каждом шаге.
pub const EXPAND_LIMIT: usize = 65_536;
/// Предел длины пути в Linux.
const MAX_PATH: usize = 4096;

/// Выбрасывает тела heredoc (`… <<'TAG'` … строка `TAG`): это данные, а не команды, иначе
/// строка сообщения коммита, начатая с `ls `, выглядела бы поиском. Строка с `<<` остаётся.
pub fn strip_heredocs(cmd: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut closing: Option<&str> = None;
    for line in cmd.lines() {
        if let Some(tag) = closing {
            if line.trim() == tag {
                closing = None;
            }
            continue;
        }
        closing = heredoc_tag(line);
        out.push(line);
    }
    out.join("\n")
}

/// Метка heredoc: `git commit -F - <<'msg'` → `msg`.
fn heredoc_tag(line: &str) -> Option<&str> {
    let at = line.find("<<")?;
    let after = &line[at + 2..];
    if after.starts_with('<') {
        return None; // `<<<` — here-string, тела у неё нет
    }
    let after = after.strip_prefix('-').unwrap_or(after).trim_start();
    let (text, end) = if let Some(rest) = after.strip_prefix('\'') {
        (rest, rest.find('\''))
    } else if let Some(rest) = after.strip_prefix('"') {
        (rest, rest.find('"'))
    } else {
        (
            after,
            after.find(|c: char| !c.is_alphanumeric() && c != '_'),
        )
    };
    let tag = &text[..end.unwrap_or(text.len())];
    if tag.is_empty() { None } else { Some(tag) }
}

/// Выбрасывает тела here-string PowerShell (`@'` … `'@`, `@"` … `"@`): это тоже данные.
pub fn strip_here_strings(cmd: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut is_inside = false;
    for line in cmd.lines() {
        let trimmed = line.trim();
        if is_inside {
            if trimmed.starts_with("'@") || trimmed.starts_with("\"@") {
                is_inside = false;
            }
            continue;
        }
        is_inside = trimmed.ends_with("@'") || trimmed.ends_with("@\"");
        out.push(line);
    }
    out.join("\n")
}

/// Делит команду на звенья по `&&`, `||`, `;` и переводу строки, а на первой одиночной трубе
/// обрывает: правее фильтруется чужой вывод, а не файлы. Внутри кавычек не делит.
pub fn split_chain(cmd: &str) -> Vec<&str> {
    let bytes = cmd.as_bytes();
    let mut parts = Vec::new();
    let mut start = 0;
    let mut quote = 0u8;
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        if quote != 0 {
            if byte == quote {
                quote = 0;
            }
            at += 1;
            continue;
        }
        if byte == b'"' || byte == b'\'' {
            quote = byte;
            at += 1;
            continue;
        }
        let is_double = (byte == b'&' || byte == b'|') && bytes.get(at + 1) == Some(&byte);
        if is_double || byte == b';' || byte == b'\n' {
            parts.push(&cmd[start..at]);
            at += if is_double { 2 } else { 1 };
            start = at;
            continue;
        }
        if byte == b'|' {
            parts.push(&cmd[start..at]);
            return parts;
        }
        at += 1;
    }
    parts.push(&cmd[start..]);
    parts
}

/// Простое присваивание в начале звена: `root="/c/tmp"` (Bash) или `$root = "C:/tmp"`
/// (PowerShell) → имя и значение. Составное значение (подстановка, несколько слов без кавычек)
/// не разбирается: гадать о цели хуже, чем воздержаться.
pub fn parse_assignment(part: &str, is_powershell: bool) -> Option<(String, String)> {
    let text = part.trim();
    let text = if is_powershell {
        text.strip_prefix('$')?
    } else {
        text
    };
    let (name, value) = text.split_once('=')?;
    // В Bash пробел перед `=` означает команду с аргументами.
    if !is_powershell && name.ends_with(|c: char| c.is_whitespace()) {
        return None;
    }
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    for byte in name.bytes() {
        if !byte.is_ascii_alphanumeric() && byte != b'_' {
            return None;
        }
    }
    let raw = value.trim();
    let is_quoted = raw.len() > 1
        && ((raw.starts_with('"') && raw.ends_with('"'))
            || (raw.starts_with('\'') && raw.ends_with('\'')));
    let value = if is_quoted {
        &raw[1..raw.len() - 1]
    } else if raw.is_empty() || raw.contains(|c: char| c.is_whitespace()) {
        return None;
    } else {
        raw
    };
    if value.contains('$') || value.contains('`') {
        return None;
    }
    Some((name.to_string(), value.to_string()))
}

/// Переменные, присвоенные в самой команде.
#[derive(Default)]
pub struct Vars {
    list: BTreeMap<String, String>,
}

impl Vars {
    pub fn set(&mut self, name: String, value: String) {
        self.list.insert(name, value);
    }

    /// Подставляет `${name}` и `$name` за один проход и только по полному имени: `$a` внутри
    /// `$abc` — другая переменная. Неизвестные подстановки остаются как есть, а вместе с ними и
    /// весь текст, если он вышел бы длиннее `EXPAND_LIMIT`.
    pub fn expand(&self, text: &str) -> String {
        let mut out = String::new();
        let mut rest = text;
        while let Some(at) = rest.find('$') {
            out.push_str(&rest[..at]);
            let tail = &rest[at + 1..];
            rest = match self.reference(tail) {
                Some((value, len)) => {
                    out.push_str(value);
                    &tail[len..]
                }
                None => {
                    out.push('$');
                    tail
                }
            };
            if out.len() + rest.len() > EXPAND_LIMIT {
                return text.to_string();
            }
        }
        out.push_str(rest);
        out
    }

    /// Значение переменной, на которую ссылается текст после `$`, и сколько байт занимает её имя.
    fn reference(&self, tail: &str) -> Option<(&str, usize)> {
        let is_braced = tail.starts_with('{');
        let word = if is_braced { &tail[1..] } else { tail };
        let mut end = 0;
        while end < word.len() && is_word(word.as_bytes()[end]) {
            end += 1;
        }
        let after = word[end..].chars().next();
        let (is_whole, len) = if is_braced {
            (after == Some('}'), end + 2)
        } else {
            (!after.is_some_and(|c: char| c.is_alphanumeric()), end)
        };
        if !is_whole {
            return None;
        }
        Some((self.list.get(&word[..end])?.as_str(), len))
    }
}

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// `strip_prefix` без учёта регистра — для ключей команд (`-Path`, `/D`).
pub fn strip_prefix_ci<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    if head.eq_ignore_ascii_case(prefix) {
        text.get(prefix.len()..)
    } else {
        None
    }
}

fn unquote(text: &str) -> &str {
    text.trim().trim_matches('"').trim_matches('\'')
}

/// Каталог после звена смены каталога. `None` — звено каталог не меняет. Пустая строка —
/// каталог стал неизвестен (`popd`, `cd -`, нераскрытая подстановка), и судить дальше
/// по прежнему нельзя.
///
/// Пути в `part` и `home` уже приведены `fold_path` и `unify`.
pub fn dir_change(part: &str, base: &str, home: Option<&str>) -> Option<String> {
    let base = base.replace('\\', "/");
    let trimmed = base.trim_end_matches('/');
    // Корень `/` не должен превратиться в пустую строку: она значит «неизвестен».
    let base = if trimmed.is_empty() && !base.is_empty() {
        "/"
    } else {
        trimmed
    };
    let (cmd, arg) = match part.split_once(|c: char| c.is_whitespace()) {
        Some((cmd, arg)) => (cmd, arg),
        None => (part, ""),
    };
    let is_powershell = match cmd.to_lowercase().as_str() {
        "cd" | "pushd" => false,
        "set-location" | "sl" | "push-location" => true,
        "popd" | "pop-location" => return Some(String::new()),
        _ => return None,
    };
    let mut arg = unquote(arg);
    for key in ["-path ", "-literalpath ", "/d "] {
        if let Some(rest) = strip_prefix_ci(arg, key) {
            arg = rest;
            break;
        }
    }
    let arg = unquote(arg);
    if arg.is_empty() {
        // Голый `cd` в Bash уводит в домашний каталог, в PowerShell остаётся на месте.
        let folder = if is_powershell {
            base
        } else {
            home.unwrap_or("")
        };
        return Some(folder.to_string());
    }
    if arg == "-" || arg.contains('$') {
        return Some(String::new());
    }
    if arg == "~" || arg.starts_with("~/") {
        let home = match home {
            Some(home) => home,
            None => return Some(String::new()),
        };
        let rest = arg.trim_start_matches('~').trim_start_matches('/');
        if rest.is_empty() {
            return Some(normalize_dir(home));
        }
        return Some(normalize_dir(join(home, rest).as_str()));
    }
    if is_absolute(arg) {
        return Some(normalize_dir(arg));
    }
    // Такой длинной папки не бывает, а десять тысяч `cd` подряд складывали бы её секундами.
    if base.is_empty() || base.len() + arg.len() > MAX_PATH {
        return Some(String::new());
    }
    Some(normalize_dir(format!("{base}/{arg}").as_str()))
}

/// Слова простой команды с учётом кавычек: `awk 'NR<3' f` → `awk`, `NR<3`, `f`. `None` — это не
/// простое чтение: конвейер, перенаправление, цепочка, подстановка, маска, `~` или незакрытая
/// кавычка. В двойных кавычках `$` и обратная кавычка — тоже подстановка.
pub fn shell_words(cmd: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut quote: Option<char> = None;
    for c in cmd.chars() {
        if let Some(open) = quote {
            if c == open {
                quote = None;
            } else if open == '"' && (c == '$' || c == '`') {
                return None;
            } else {
                word.push(c);
            }
            continue;
        }
        match c {
            '\'' | '"' => {
                quote = Some(c);
                in_word = true;
            }
            '|' | '&' | ';' | '<' | '>' | '(' | ')' | '$' | '`' | '*' | '?' | '[' | '~' => {
                return None;
            }
            _ if c.is_whitespace() => {
                if in_word {
                    words.push(word);
                    word = String::new();
                    in_word = false;
                }
            }
            _ => {
                word.push(c);
                in_word = true;
            }
        }
    }
    if quote.is_some() {
        return None;
    }
    if in_word {
        words.push(word);
    }
    Some(words)
}

/// Какие строки файла выводит простое чтение.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Lines {
    All,
    /// С первой по вторую включительно; второй нет — до конца файла.
    Range(i64, Option<i64>),
    /// Последние N строк.
    Last(i64),
}

/// Номер строки: только цифры, без знака.
fn line_number(text: &str) -> Option<i64> {
    for byte in text.bytes() {
        if !byte.is_ascii_digit() {
            return None;
        }
    }
    text.parse::<i64>().ok()
}

fn without_spaces(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if !c.is_whitespace() {
            out.push(c);
        }
    }
    out
}

/// Простое чтение одним `sed` одного файла: `sed -n 'Np'`, `'N,Mp'`, `'N,$p'`, `'$p'` и
/// `sed 'Nq'`. Ключи — только `-n`/`--quiet`/`--silent` и `-e`: остальные меняют файл или вывод.
pub fn sed_read(args: &[String]) -> Option<(Lines, String)> {
    let mut is_quiet = false;
    let mut script: Option<&str> = None;
    let mut file: Option<&str> = None;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "-n" || arg == "--quiet" || arg == "--silent" {
            is_quiet = true;
        } else if arg == "-e" && script.is_none() {
            i += 1;
            script = Some(args.get(i)?.as_str());
        } else if arg.starts_with('-') {
            return None;
        } else if script.is_none() {
            script = Some(arg);
        } else if file.is_none() {
            file = Some(arg);
        } else {
            return None;
        }
        i += 1;
    }
    let script = without_spaces(script?);
    let lines = if is_quiet {
        sed_address(script.strip_suffix('p')?)?
    } else {
        Lines::Range(1, Some(line_number(script.strip_suffix('q')?)?))
    };
    Some((lines, file?.to_string()))
}

fn sed_address(address: &str) -> Option<Lines> {
    if address == "$" {
        return Some(Lines::Last(1));
    }
    match address.split_once(',') {
        None => {
            let line = line_number(address)?;
            Some(Lines::Range(line, Some(line)))
        }
        Some((start, "$")) => Some(Lines::Range(line_number(start)?, None)),
        Some((start, end)) => Some(Lines::Range(line_number(start)?, Some(line_number(end)?))),
    }
}

/// Простое чтение одним `awk` одного файла: условие на `NR` без действия либо с `{print}` или
/// `{print $0}`; `awk '1'` и `awk '{print}'` — весь файл. Любой ключ — не простое чтение.
pub fn awk_read(args: &[String]) -> Option<(Lines, String)> {
    if args.len() != 2 || args[0].starts_with('-') || args[1].starts_with('-') {
        return None;
    }
    let program = without_spaces(args[0].as_str());
    if program.is_empty() {
        return None; // `awk '' f` ничего не выводит
    }
    let mut condition = program.as_str();
    for action in ["{print}", "{print$0}"] {
        if let Some(rest) = condition.strip_suffix(action) {
            condition = rest;
            break;
        }
    }
    let lines = if condition.is_empty() || condition == "1" {
        Lines::All
    } else {
        awk_condition(condition)?
    };
    Some((lines, args[1].clone()))
}

fn awk_condition(condition: &str) -> Option<Lines> {
    if let Some((start, end)) = condition.split_once(',') {
        let start = line_number(start.strip_prefix("NR==")?)?;
        let end = line_number(end.strip_prefix("NR==")?)?;
        return Some(Lines::Range(start, Some(end)));
    }
    let (first, second) = match condition.split_once("&&") {
        Some((first, second)) => (first, Some(second)),
        None => (condition, None),
    };
    let (mut start, mut end) = awk_comparison(first)?;
    if let Some(second) = second {
        let (low, high) = awk_comparison(second)?;
        start = start.max(low);
        end = match (end, high) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
    }
    Some(Lines::Range(start, end))
}

/// `NR<3`, `NR>=10` и подобные → первая и последняя строки.
fn awk_comparison(text: &str) -> Option<(i64, Option<i64>)> {
    let rest = text.strip_prefix("NR")?;
    for sign in ["<=", ">=", "==", "<", ">"] {
        let line = match rest.strip_prefix(sign) {
            Some(number) => match line_number(number) {
                Some(line) => line,
                None => continue,
            },
            None => continue,
        };
        return match sign {
            "<" => Some((1, Some(line - 1))),
            "<=" => Some((1, Some(line))),
            // Больше последнего i64 строк не бывает.
            ">" => Some((line.checked_add(1)?, None)),
            ">=" => Some((line, None)),
            _ => Some((line, Some(line))),
        };
    }
    None
}
