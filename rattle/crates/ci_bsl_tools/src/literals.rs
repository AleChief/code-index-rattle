//! Имя процедуры в строке кода: литерал `"Модуль.Метод"` может назначать обработчик, но
//! вызова не доказывает, поэтому о нём сообщает только подсказка.

use crate::BslRepo;
use crate::names::name_key;
use crate::qualified_callers::{exported_spellings, exports_named};
use ci_base::index::{Index, Ref};
use ci_base::segment::{FUNCTION_BODY, Texts};
use ci_bsl_base::ExportedProc;
use ci_bsl_graph::scan::scan_line;
use ci_match::{Regex, escape};
use ci_words::tokens::tokenize;

/// Сколько модулей и тел процедур просматривать, пока ответ не найден.
const LITERAL_STEPS: usize = 64;
const LITERAL_BYTES: usize = 512 * 1024;

/// Общий модуль, экспортирующий процедуру.
fn common_module(export: &ExportedProc) -> Option<&str> {
    match &export.owner {
        Some(owner) if export.kind == "common" => Some(owner.as_str()),
        _ => None,
    }
}

/// Процедуры BSL, в телах которых слова `text` стоят подряд, в порядке файлов.
pub fn bodies_with(index: &Index, text: &str) -> Vec<Ref> {
    let mut out = Vec::new();
    for found in index.matches(Texts::Functions, &tokenize(text), false) {
        if found.counts[FUNCTION_BODY] > 0 && index.files[found.at.file].language == "bsl" {
            out.push(found.at);
        }
    }
    out
}

// ── Подсказка ─────────────────────────────────────────────────────────────

/// Подсказка для процедуры `name`: `Метод` или `Модуль.Метод`.
pub fn literal_hint(repo: &BslRepo, name: &str) -> Option<String> {
    let (owner, method) = match name.split_once('.') {
        Some((owner, method)) => (Some(name_key(owner)), method),
        None => (None, name),
    };
    match literal_reference(repo, owner, method) {
        Ok(Some(full)) => Some(format!(
            "В коде BSL есть строка \"{full}\". Вызовы по строке в список не входят. Проверьте grep_code по полному имени."
        )),
        Ok(None) => None,
        Err(Limit) => Some(
            "Проверка строковых ссылок неполна. Для вызовов по имени проверьте grep_code по строке \"Модуль.Метод\".".to_string(),
        ),
    }
}

/// Просмотрено слишком много.
struct Limit;

/// Слова текста подряд, через любые знаки.
fn phrase(text: &str) -> Option<Regex> {
    let mut pattern = String::from(r"(?i)(?:^|[^\p{L}\p{N}])");
    let mut is_first = true;
    for word in text.split(|c: char| !c.is_alphanumeric()) {
        if word.is_empty() {
            continue;
        }
        if !is_first {
            pattern.push_str(r"[^\p{L}\p{N}]+");
        }
        is_first = false;
        pattern.push_str(escape(word).as_str());
    }
    pattern.push_str(r"(?:[^\p{L}\p{N}]|$)");
    match Regex::new(pattern.as_str()) {
        Ok(regex) if !is_first => Some(regex),
        _ => None,
    }
}

fn literal_reference(
    repo: &BslRepo,
    owner: Option<String>,
    method: &str,
) -> Result<Option<String>, Limit> {
    let mut steps = LITERAL_STEPS;
    let mut bytes = LITERAL_BYTES;
    for spelling in exported_spellings(repo, method) {
        for export in exports_named(repo, spelling.as_str()) {
            let module = match common_module(&export) {
                Some(module) => module,
                None => continue,
            };
            if steps == 0 {
                return Err(Limit);
            }
            steps -= 1;
            if let Some(owner) = &owner {
                if *owner != name_key(module) {
                    continue;
                }
            }
            let full = format!("{module}.{spelling}");
            let key = name_key(full.as_str());
            let bodies = bodies_with(repo.index, full.as_str());
            if bodies.is_empty() {
                continue;
            }
            let mut searcher = match phrase(full.as_str()) {
                Some(regex) => regex.searcher(),
                None => continue,
            };
            for at in bodies {
                let body = match repo.index.function(at) {
                    Some(function) => repo.index.body(at.file, &function.body),
                    None => continue,
                };
                if !searcher.is_match(body.as_str()) {
                    continue;
                }
                if steps == 0 || body.len() > bytes {
                    return Err(Limit);
                }
                steps -= 1;
                bytes -= body.len();
                if contains_literal(body.as_str(), key.as_str()) {
                    return Ok(Some(full));
                }
            }
        }
    }
    Ok(None)
}

/// Есть ли в тексте литерал, равный `key` целиком. Литерал из нескольких строк не
/// считается.
pub fn contains_literal(body: &str, key: &str) -> bool {
    let mut is_open = false;
    for line in body.lines() {
        if !line.contains('"') {
            continue;
        }
        let scanned = scan_line(line, is_open);
        let first = if is_open { 1 } else { 0 };
        let last = scanned.strings.len() - if scanned.in_string { 1 } else { 0 };
        let mut at = first;
        while at < last {
            if name_key(scanned.strings[at].as_str()) == key {
                return true;
            }
            at += 1;
        }
        is_open = scanned.in_string;
    }
    false
}
