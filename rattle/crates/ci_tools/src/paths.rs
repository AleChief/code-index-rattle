//! Образцы путей: раскрытие `{a,b}` и `**/`, `GLOB` и `LIKE` как в SQLite, отбор как у `globset`.

use crate::unicode::nfc;
use ci_match::{Glob, GlobSet};

/// Больше вариантов образец не раскрывается: остаётся как записан.
const VARIANTS_CAP: usize = 64;

/// Одна группа `{a,b}` образца: текст до неё, варианты и остаток после.
struct Group {
    before: String,
    options: Vec<String>,
    after: String,
}

fn first_group(pattern: &str) -> Option<Group> {
    let open = pattern.find('{')?;
    let close = open + pattern[open..].find('}')?;
    let inner = &pattern[open + 1..close];
    if inner.is_empty() || inner.contains('{') {
        return None;
    }
    let mut options = Vec::new();
    for option in inner.split(',') {
        options.push(option.to_string());
    }
    Some(Group {
        before: pattern[..open].to_string(),
        options,
        after: pattern[close + 1..].to_string(),
    })
}

/// Варианты образца с группами `{a,b}`. Вложенные группы не раскрываются.
pub fn expand_braces(pattern: &str) -> Vec<String> {
    let mut groups: Vec<Group> = Vec::new();
    let mut rest = pattern.to_string();
    while let Some(group) = first_group(rest.as_str()) {
        rest = group.after.clone();
        groups.push(group);
    }
    let mut tails = vec![rest];
    while let Some(group) = groups.pop() {
        let mut out = Vec::new();
        let mut overflow = false;
        for option in &group.options {
            for tail in &tails {
                out.push(format!("{}{}{}", group.before, option, tail));
                if out.len() > VARIANTS_CAP {
                    overflow = true;
                    break;
                }
            }
            if overflow {
                break;
            }
        }
        if overflow {
            out = vec![format!(
                "{}{{{}}}{}",
                group.before,
                group.options.join(","),
                group.after
            )];
        }
        tails = out;
    }
    tails
}

/// Сегмент `**/` — «через каталоги» и «без них»: `**/*.md` → `*/*.md`, `*.md`.
pub fn expand_doublestar(pattern: &str) -> Vec<String> {
    let mut heads: Vec<(String, String)> = Vec::new();
    let mut rest = pattern.to_string();
    while let Some(at) = rest.find("**/") {
        let after = rest[at + 3..].to_string();
        heads.push((rest[..at].to_string(), after.clone()));
        rest = after;
    }
    let mut tails = vec![rest];
    while let Some((before, after)) = heads.pop() {
        let mut out = Vec::new();
        let mut overflow = false;
        for tail in &tails {
            out.push(format!("{before}*/{tail}"));
            out.push(format!("{before}{tail}"));
            if out.len() > VARIANTS_CAP {
                overflow = true;
                break;
            }
        }
        if overflow {
            out = vec![format!("{before}**/{after}")];
        }
        tails = out;
    }
    tails
}

/// NFC и одна звёздочка вместо нескольких подряд.
pub fn normalize_glob(pattern: &str) -> String {
    let mut out = String::new();
    let mut after_star = false;
    for c in nfc(pattern).chars() {
        if c == '*' && after_star {
            continue;
        }
        after_star = c == '*';
        out.push(c);
    }
    out
}

/// Путь без `./` в начале: так его печатают `find` и `rg`, а в индексе пути записаны от
/// корня репозитория.
pub fn without_current_dir(path: &str) -> &str {
    let mut rest = path;
    while let Some(next) = rest.strip_prefix("./").or(rest.strip_prefix(".\\")) {
        rest = next;
    }
    rest
}

/// Все варианты образца, готовые к сравнению.
pub fn glob_variants(pattern: &str) -> Vec<String> {
    let mut out = Vec::new();
    for braces in expand_braces(without_current_dir(pattern)) {
        for variant in expand_doublestar(braces.as_str()) {
            out.push(normalize_glob(variant.as_str()));
        }
    }
    out
}

/// Место после набора `[...]` и ответ, входит ли в него символ. `None` — набор не закрыт.
fn match_set(pattern: &[char], start: usize, c: char) -> Option<(usize, bool)> {
    let mut at = start;
    let mut seen = false;
    let mut invert = false;
    if pattern.get(at) == Some(&'^') {
        invert = true;
        at += 1;
    }
    if pattern.get(at) == Some(&']') {
        if c == ']' {
            seen = true;
        }
        at += 1;
    }
    let mut prior: Option<char> = None;
    loop {
        let current = *pattern.get(at)?;
        at += 1;
        if current == ']' {
            break;
        }
        let next = pattern.get(at).copied();
        if current == '-' && next.is_some() && next != Some(']') && prior.is_some() {
            let high = next?;
            at += 1;
            if let Some(low) = prior {
                if c >= low && c <= high {
                    seen = true;
                }
            }
            prior = None;
        } else {
            if c == current {
                seen = true;
            }
            prior = Some(current);
        }
    }
    Some((at, seen != invert))
}

/// Оператор `GLOB` SQLite: `*`, `?`, `[...]`, регистр важен, `/` — обычный символ. Здесь маска разбирается на знаки и для
/// каждого знака отмечается, какие знаки текста ему подходят; совпадение по этим отметкам считает доказанная
/// `ci_proved::glob` (Р82). Незакрытый набор `[` не совпадает ни с чем.
pub fn sqlite_glob(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let mut stars: Vec<bool> = Vec::new();
    let mut fits: Vec<Vec<bool>> = Vec::new();
    let mut p = 0;
    while p < pattern.len() {
        match pattern[p] {
            '*' => {
                stars.push(true);
                fits.push(Vec::new());
                p += 1;
            }
            '?' => {
                stars.push(false);
                fits.push(vec![true; text.len()]);
                p += 1;
            }
            '[' => {
                // Где набор кончается, от знака текста не зависит.
                let Some((after, _)) = match_set(&pattern, p + 1, '\0') else {
                    return false;
                };
                let mut row = Vec::with_capacity(text.len());
                for c in &text {
                    match match_set(&pattern, p + 1, *c) {
                        Some((_, seen)) => row.push(seen),
                        None => return false,
                    }
                }
                stars.push(false);
                fits.push(row);
                p = after;
            }
            literal => {
                stars.push(false);
                fits.push(text.iter().map(|c| *c == literal).collect());
                p += 1;
            }
        }
    }
    ci_proved::glob(&stars, &fits, text.len())
}

/// Оператор `LIKE` SQLite: `%`, `_`, регистр не важен только у латиницы.
pub fn sqlite_like(pattern: &str, text: &str, escape: Option<char>) -> bool {
    // Символ образца и признак, что он экранирован.
    let mut marks: Vec<(char, bool)> = Vec::new();
    let mut escaped = false;
    for c in pattern.chars() {
        if !escaped && Some(c) == escape {
            escaped = true;
            continue;
        }
        marks.push((c, escaped));
        escaped = false;
    }
    if escaped {
        return false;
    }
    let text: Vec<char> = text.chars().collect();
    let mut p = 0;
    let mut t = 0;
    let mut star: Option<(usize, usize)> = None;
    loop {
        if p < marks.len() && marks[p] == ('%', false) {
            star = Some((p + 1, t));
            p += 1;
            continue;
        }
        if t < text.len() && p < marks.len() {
            let same = marks[p].0 == text[t]
                || (marks[p].0.is_ascii() && marks[p].0.eq_ignore_ascii_case(&text[t]));
            if same || marks[p] == ('_', false) {
                p += 1;
                t += 1;
                continue;
            }
        }
        if t == text.len() && p == marks.len() {
            return true;
        }
        match star {
            Some((after, from)) if from < text.len() => {
                star = Some((after, from + 1));
                p = after;
                t = from + 1;
            }
            _ => return false,
        }
    }
}

/// Отбор пути по образцу до выборки (`GLOB` в SQL). Пустой образец пропускает всё.
#[derive(Debug, Clone)]
pub struct SqlGlob {
    variants: Vec<String>,
}

impl SqlGlob {
    /// `None` — отбора нет.
    pub fn of(pattern: Option<&str>) -> Option<SqlGlob> {
        match pattern {
            Some(text) => Some(SqlGlob {
                variants: glob_variants(text),
            }),
            None => None,
        }
    }

    pub fn is_match(&self, path: &str) -> bool {
        let path = nfc(path);
        for variant in &self.variants {
            if sqlite_glob(variant.as_str(), path.as_str()) {
                return true;
            }
        }
        false
    }
}

/// Проходит ли путь необязательный отбор.
pub fn passes(filter: &Option<SqlGlob>, path: &str) -> bool {
    match filter {
        Some(glob) => glob.is_match(path),
        None => true,
    }
}

/// Оставляет записи, прошедшие отбор: `passed[i]` — прошла ли запись `i`. Места выбирает
/// доказанная `ci_proved::chosen`: остаются только прошедшие, и ни одна прошедшая не пропадает.
pub fn keep_passed<T>(rows: Vec<T>, passed: &[bool]) -> Vec<T> {
    let picked = ci_proved::chosen(passed);
    let mut next = 0;
    let mut out = Vec::with_capacity(picked.len());
    for (at, row) in rows.into_iter().enumerate() {
        if next < picked.len() && picked[next] == at {
            out.push(row);
            next += 1;
        }
    }
    out
}

/// Отбор пути после выборки (`globset` оригинала).
#[derive(Debug, Clone)]
pub struct PathMatcher {
    globs: GlobSet,
}

impl PathMatcher {
    pub fn new(pattern: &str) -> Result<PathMatcher, String> {
        let mut globs = GlobSet::new();
        for variant in glob_variants(pattern) {
            match Glob::new(variant.as_str()) {
                Ok(glob) => globs.add(glob),
                Err(error) => return Err(format!("невалидный glob '{pattern}': {error}")),
            }
        }
        Ok(PathMatcher { globs })
    }

    pub fn is_match(&self, path: &str) -> bool {
        if path.is_empty() {
            return false;
        }
        self.globs.is_match(nfc(path).as_str())
    }
}

/// Годен ли путь по графу: шаги идут друг за другом от `start`, и их не больше `most`. Ответ даёт
/// доказанная `ci_proved::linked`; здесь узлы только получают номера.
pub fn is_linked<T: Eq + std::hash::Hash + Clone>(
    steps: &[(T, T)],
    start: &T,
    most: usize,
) -> bool {
    let mut numbers: std::collections::HashMap<T, usize> = std::collections::HashMap::new();
    let mut number = |node: &T| -> usize {
        let next = numbers.len();
        *numbers.entry(node.clone()).or_insert(next)
    };
    let start = number(start);
    let mut froms = Vec::with_capacity(steps.len());
    let mut tos = Vec::with_capacity(steps.len());
    for (from, to) in steps {
        froms.push(number(from));
        tos.push(number(to));
    }
    ci_proved::linked(&froms, &tos, start, most)
}
