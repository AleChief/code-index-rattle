//! Выборки из индекса в порядке и с пределами запросов SQL оригинала.
//!
//! `id` строки таблицы соответствует паре «номер файла, номер записи в файле»: файлы
//! отсортированы по пути, поэтому порядок по `id` — это порядок обхода.

use crate::fts::{Query, Ranking, any_phrase, name_phrase, or_query, phrase_count, tokenize};
use crate::paths::{PathMatcher, SqlGlob, passes, sqlite_like, without_current_dir};
use crate::scope::{Scope, Stop};
use crate::unicode::{nfc, nfd};
use ci_base::index::{Found, Index, Ref};
use ci_base::info::FileInfo;
use ci_base::rows::{Class, Function};
use ci_base::segment::{Names, Texts};
use ci_base::types::{ParsedCall, ParsedImport, ParsedVariable};
use std::collections::{BTreeMap, BTreeSet};

pub fn function(index: &Index, at: Ref) -> Option<Function> {
    index.rows(at.file).functions.get(at.item).cloned()
}

pub fn class(index: &Index, at: Ref) -> Option<Class> {
    index.rows(at.file).classes.get(at.item).cloned()
}

pub fn call(index: &Index, at: Ref) -> Option<ParsedCall> {
    let calls = index.calls(at.file);
    let call = calls.get(at.item)?;
    Some(ParsedCall {
        caller: call.caller.to_string(),
        callee: call.callee.to_string(),
        line: call.line,
    })
}

pub fn import(index: &Index, at: Ref) -> Option<ParsedImport> {
    index.rows(at.file).imports.get(at.item).cloned()
}

pub fn variable(index: &Index, at: Ref) -> Option<ParsedVariable> {
    index.rows(at.file).variables.get(at.item).cloned()
}

/// Путь файла по его номеру; неизвестный номер — пустая строка.
pub fn path_of(index: &Index, file: usize) -> &str {
    match index.files.get(file) {
        Some(entry) => entry.path.as_str(),
        None => "",
    }
}

/// Проходит ли язык файла необязательный отбор.
pub fn language_fits(entry: &FileInfo, language: Option<&str>) -> bool {
    match language {
        Some(wanted) => entry.language == wanted,
        None => true,
    }
}

fn file_language_fits(index: &Index, file: usize, language: Option<&str>) -> bool {
    match index.files.get(file) {
        Some(entry) => language_fits(entry, language),
        None => false,
    }
}

/// Равно ли имя уже нормализованному `wanted` после приведения к NFC.
fn same_nfc(name: &str, wanted: &str) -> bool {
    name == wanted || (!name.is_ascii() && nfc(name) == wanted)
}

/// Путь файла в индексе по пути из запроса: точный, NFC, с `/` вместо `\`.
pub fn resolve_path(index: &Index, path: &str) -> Result<Option<usize>, String> {
    let path = without_current_dir(path);
    let found = resolve_indexed(index, path)?;
    if found.is_some() || !path.contains('\\') {
        return Ok(found);
    }
    resolve_indexed(index, path.replace('\\', "/").as_str())
}

fn resolve_indexed(index: &Index, path: &str) -> Result<Option<usize>, String> {
    if let Some(at) = index.find(path) {
        return Ok(Some(at));
    }
    let wanted = nfc(path);
    let mut found = None;
    let mut at = 0;
    while at < index.files.len() {
        if same_nfc(index.files[at].path.as_str(), wanted.as_str()) {
            if found.is_some() {
                return Err(
                    "Unicode-эквивалентному пути соответствуют несколько файлов; \
                            укажите точное имя"
                        .to_string(),
                );
            }
            found = Some(at);
        }
        at += 1;
    }
    Ok(found)
}

/// Что ищем по имени: функции или классы.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Function,
    Class,
}

impl Kind {
    fn names(self) -> Names {
        match self {
            Kind::Function => Names::Functions,
            Kind::Class => Names::Classes,
        }
    }

    fn texts(self) -> Texts {
        match self {
            Kind::Function => Texts::Functions,
            Kind::Class => Texts::Classes,
        }
    }
}

/// Имя функции или класса.
pub fn name_of(index: &Index, kind: Kind, at: Ref) -> String {
    let rows = index.rows(at.file);
    let name = match kind {
        Kind::Function => match rows.functions.get(at.item) {
            Some(item) => item.name.as_str(),
            None => "",
        },
        Kind::Class => match rows.classes.get(at.item) {
            Some(item) => item.name.as_str(),
            None => "",
        },
    };
    name.to_string()
}

/// Определения с точным именем; если их нет — с тем же именем в NFC.
pub fn by_name(index: &Index, kind: Kind, name: &str) -> Vec<Ref> {
    let exact = index.places(kind.names(), name);
    if !exact.is_empty() {
        return exact;
    }
    let wanted = nfc(name);
    let mut out = Vec::new();
    for (have, mut refs) in index.spellings(kind.names(), name) {
        if same_nfc(have.as_str(), wanted.as_str()) {
            out.append(&mut refs);
        }
    }
    out.sort();
    out
}

/// Определения с тем же именем в любом регистре.
pub fn by_name_any_case(index: &Index, kind: Kind, name: &str) -> Vec<Ref> {
    let mut out = Vec::new();
    let phrase = match name_phrase(name) {
        Some(phrase) => phrase,
        None => return out,
    };
    let wanted = name.to_lowercase();
    for (have, mut refs) in index.spellings(kind.names(), name) {
        if have.to_lowercase() == wanted && phrase_count(&tokenize(have.as_str()), &phrase) > 0 {
            out.append(&mut refs);
        }
    }
    out.sort();
    out
}

/// Запрос из одного имени: такое имя в выдаче идёт первым.
#[derive(Debug, Clone)]
struct ExactName {
    key: String,
    shortest: usize,
    longest: usize,
}

fn exact_name(query: &str) -> Option<ExactName> {
    let query = query.trim();
    let composed = nfc(query);
    if composed.is_empty() {
        return None;
    }
    for c in composed.chars() {
        if !(c.is_alphanumeric() || c == '_') {
            return None;
        }
    }
    let key = composed.to_lowercase();
    let shortest = composed.chars().count().min(key.chars().count());
    let longest = nfd(query)
        .chars()
        .count()
        .max(nfd(key.as_str()).chars().count());
    Some(ExactName {
        key,
        shortest,
        longest,
    })
}

fn is_exact(name: &str, exact: &ExactName) -> bool {
    let size = name.chars().count();
    size >= exact.shortest && size <= exact.longest && nfc(name).to_lowercase() == exact.key
}

/// Записи, чьё имя — ровно имя из запроса, по возрастанию.
fn exact_places(index: &Index, kind: Kind, exact: &ExactName) -> BTreeSet<Ref> {
    let mut out = BTreeSet::new();
    for (name, refs) in index.spellings(kind.names(), exact.key.as_str()) {
        if is_exact(name.as_str(), exact) {
            for at in refs {
                out.insert(at);
            }
        }
    }
    out
}

/// Веса столбцов: у функций — имя, полное имя, описание, тело, у классов — имя, описание, тело.
const FUNCTION_WEIGHTS: [f64; 4] = [10.0, 5.0, 2.0, 1.0];
const CLASS_WEIGHTS: [f64; 4] = [10.0, 2.0, 1.0, 0.0];
const TEXT_WEIGHTS: [f64; 4] = [1.0, 0.0, 0.0, 0.0];

/// Столько документов повторяющихся слов запроса хранится, чтобы не искать их заново.
const MOST_KEPT: usize = 1_000_000;

/// Документы, где есть хоть одна фраза запроса, и их bm25, по возрастанию места.
fn rank(index: &Index, kind: Texts, query: &Query, scope: &mut Scope) -> Vec<(Ref, f64)> {
    let weights = match kind {
        Texts::Functions => FUNCTION_WEIGHTS,
        Texts::Classes => CLASS_WEIGHTS,
        Texts::Files => TEXT_WEIGHTS,
    };
    let mut ranking = Ranking::new(weights, index.totals(kind));
    // Сколько раз слово ещё встретится: повторы в запросе тоже прибавляют вес.
    let mut left: BTreeMap<String, usize> = BTreeMap::new();
    for phrase in &query.phrases {
        *left.entry(phrase.tokens.join(" ")).or_insert(0) += 1;
    }
    let mut kept: BTreeMap<String, Vec<Found>> = BTreeMap::new();
    let mut size = 0;
    for phrase in &query.phrases {
        if scope.is_late() {
            scope.usage.stopped = Some(Stop::Cancelled);
            break;
        }
        let key = phrase.tokens.join(" ");
        if let Some(list) = kept.get(&key) {
            ranking.add(list);
            continue;
        }
        let list = index.matches(kind, &phrase.tokens, phrase.prefix);
        ranking.add(&list);
        if left.get(&key).copied().unwrap_or(0) > 1 && size + list.len() <= MOST_KEPT {
            size += list.len();
            kept.insert(key, list);
        }
    }
    ranking.finish()
}

/// Найденная строка: точное имя впереди, дальше по bm25, при равенстве по `id`.
#[derive(Debug, Clone)]
struct Scored {
    at: Ref,
    exact: bool,
    score: f64,
}

/// Меньший bm25 раньше; равные остаются в прежнем порядке.
fn score_order(a: f64, b: f64) -> std::cmp::Ordering {
    if a < b {
        std::cmp::Ordering::Less
    } else if a > b {
        std::cmp::Ordering::Greater
    } else {
        std::cmp::Ordering::Equal
    }
}

fn search_order(a: &Scored, b: &Scored) -> std::cmp::Ordering {
    if a.exact != b.exact {
        return b.exact.cmp(&a.exact);
    }
    score_order(a.score, b.score)
}

/// Нечёткий поиск функций или классов: `limit` записей, имя из запроса впереди.
pub fn search(
    index: &Index,
    kind: Kind,
    text: &str,
    limit: usize,
    language: Option<&str>,
    scope: &mut Scope,
) -> Result<Vec<Ref>, String> {
    // Если строк заведомо нет, SQLite запрос не разбирает и ошибок в нём не видит: с фильтром
    // по языку она начинает с таблицы файлов.
    if limit == 0 || (language.is_some() && index.files.is_empty()) {
        return Ok(Vec::new());
    }
    let query = or_query(text)?;
    let exact = match exact_name(text) {
        Some(exact) => exact_places(index, kind, &exact),
        None => BTreeSet::new(),
    };
    let mut rows = Vec::new();
    for (at, score) in rank(index, kind.texts(), &query, scope) {
        if file_language_fits(index, at.file, language) {
            let exact = exact.contains(&at);
            rows.push(Scored { at, exact, score });
        }
    }
    rows.sort_by(|a, b| search_order(a, b));
    rows.truncate(limit);
    let mut out = Vec::new();
    for row in &rows {
        out.push(row.at);
    }
    Ok(out)
}

/// То же в файлах под образцом: сначала точные имена по `id`, потом остальные по bm25.
pub fn search_in_path(
    index: &Index,
    kind: Kind,
    text: &str,
    limit: usize,
    language: Option<&str>,
    paths: &PathMatcher,
    scope: &mut Scope,
) -> Result<Vec<Ref>, String> {
    if limit == 0 || (language.is_some() && index.files.is_empty()) {
        return Ok(Vec::new());
    }
    let mut out = search_named(index, kind, text, language, limit, paths)?;
    let query = or_query(text)?;
    let mut rows = Vec::new();
    for (at, score) in rank(index, kind.texts(), &query, scope) {
        rows.push(Scored {
            at,
            exact: false,
            score,
        });
    }
    rows.sort_by(|a, b| search_order(a, b));
    let named: BTreeSet<Ref> = out.iter().copied().collect();
    for row in &rows {
        if out.len() >= limit {
            break;
        }
        let entry = &index.files[row.at.file];
        let fits = language_fits(entry, language) && paths.is_match(entry.path.as_str());
        if fits && !named.contains(&row.at) {
            out.push(row.at);
        }
    }
    Ok(out)
}

/// Определения с точным именем из запроса в файлах под образцом, не больше `want`.
pub fn search_named(
    index: &Index,
    kind: Kind,
    text: &str,
    language: Option<&str>,
    want: usize,
    paths: &PathMatcher,
) -> Result<Vec<Ref>, String> {
    let mut out = Vec::new();
    let exact = match exact_name(text) {
        Some(exact) => exact,
        None => return Ok(out),
    };
    let query = or_query(text)?;
    let mut found = Vec::new();
    for (name, mut refs) in index.spellings(kind.names(), exact.key.as_str()) {
        if is_exact(name.as_str(), &exact) && any_phrase(name.as_str(), &query) {
            found.append(&mut refs);
        }
    }
    found.sort();
    for at in found {
        if out.len() >= want {
            break;
        }
        let entry = &index.files[at.file];
        if language_fits(entry, language) && paths.is_match(entry.path.as_str()) {
            out.push(at);
        }
    }
    Ok(out)
}

/// Находки по текстовым файлам, прошедшим отбор: номера файлов по bm25.
pub fn search_text(
    index: &Index,
    text: &str,
    limit: usize,
    language: Option<&str>,
    paths: &Option<PathMatcher>,
    scope: &mut Scope,
) -> Result<Vec<usize>, String> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let query = or_query(text)?;
    let mut rows = Vec::new();
    for (at, score) in rank(index, Texts::Files, &query, scope) {
        if file_language_fits(index, at.file, language) {
            rows.push(Scored {
                at,
                exact: false,
                score,
            });
        }
    }
    rows.sort_by(|a, b| search_order(a, b));
    let mut out = Vec::new();
    for row in &rows {
        if out.len() >= limit {
            break;
        }
        let fits = match paths {
            Some(paths) => paths.is_match(path_of(index, row.at.file)),
            None => true,
        };
        if fits {
            out.push(row.at.file);
        }
    }
    Ok(out)
}

/// Образцы `LIKE` по началу запроса: 12, 9 и 6 символов в трёх написаниях регистра.
fn prefix_patterns(name: &str) -> Vec<Vec<String>> {
    let chars: Vec<char> = name.chars().collect();
    let mut out = Vec::new();
    let mut probed: Vec<String> = Vec::new();
    for size in [12usize, 9, 6] {
        if chars.len() < size && size != 6 {
            continue;
        }
        let mut prefix = String::new();
        for c in chars.iter().take(size) {
            prefix.push(*c);
        }
        if prefix.is_empty() {
            break;
        }
        let lower = prefix.to_lowercase();
        let mut capital = String::new();
        for c in lower.chars() {
            if capital.is_empty() {
                for upper in c.to_uppercase() {
                    capital.push(upper);
                }
            } else {
                capital.push(c);
            }
        }
        let mut patterns = Vec::new();
        for variant in [prefix, lower, capital] {
            if !probed.contains(&variant) {
                patterns.push(format!("{variant}%"));
                probed.push(variant);
            }
        }
        out.push(patterns);
    }
    out
}

/// Начало ключа, общее у всех имён, которые подходят под образцы имени `name`. Пусто, если
/// буквы имени могут сложиться с соседними: тогда просматриваются все имена.
fn common_start(name: &str) -> String {
    let mut start = String::new();
    let mut last = String::new();
    for c in name.chars().take(6) {
        match c {
            // Для `LIKE` это любые знаки: общее начало на них кончается.
            '_' | '%' => break,
            'а'..='я' | 'А'..='Я' | 'ё' | 'Ё' => {}
            _ if c.is_ascii() => {}
            _ => return String::new(),
        }
        // Последний символ не берётся: за ним в имени может стоять знак, меняющий букву.
        start.push_str(last.as_str());
        last.clear();
        last.push(c);
    }
    start.to_lowercase()
}

/// Имена по началу запроса: не больше 50 на образец, а набрав 60, короче не ищем.
fn names_by_prefix(index: &Index, kind: Kind, name: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let steps = prefix_patterns(name);
    if steps.is_empty() {
        return out;
    }
    // Имена просматриваются один раз, порядок — по байтам.
    let start = common_start(name);
    let names = index.select(kind.names(), start.as_str(), &|have| {
        for patterns in &steps {
            for pattern in patterns {
                if sqlite_like(pattern.as_str(), have, None) {
                    return true;
                }
            }
        }
        false
    });
    for patterns in &steps {
        for pattern in patterns {
            let mut found = 0;
            for (have, _) in &names {
                if found == 50 {
                    break;
                }
                if sqlite_like(pattern.as_str(), have.as_str(), None) {
                    out.push(have.clone());
                    found += 1;
                }
            }
        }
        if out.len() >= 60 {
            break;
        }
    }
    out
}

/// Расстояние Левенштейна по символам.
fn distance(a: &[char], b: &[char]) -> usize {
    let mut previous: Vec<usize> = Vec::new();
    let mut column = 0;
    while column <= b.len() {
        previous.push(column);
        column += 1;
    }
    let mut row = 1;
    while row <= a.len() {
        let mut current = vec![row];
        let mut column = 1;
        while column <= b.len() {
            let cost = if a[row - 1] == b[column - 1] { 0 } else { 1 };
            let best = (previous[column] + 1)
                .min(current[column - 1] + 1)
                .min(previous[column - 1] + cost);
            current.push(best);
            column += 1;
        }
        previous = current;
        row += 1;
    }
    previous[b.len()]
}

/// Имя длиннее этого в подсказках не сравнивается: счёт квадратичный.
const SUGGEST_NAME_CHARS: usize = 2_000;

/// Похожие имена для `did_you_mean`.
pub fn suggest(
    index: &Index,
    kind: Kind,
    name: &str,
    limit: usize,
    scope: &mut Scope,
) -> Vec<String> {
    let mut names = names_by_prefix(index, kind, name);
    match search(index, kind, name, 50, None, scope) {
        Ok(rows) => {
            for at in rows {
                names.push(name_of(index, kind, at));
            }
        }
        Err(_) => return Vec::new(),
    }
    let wanted: Vec<char> = name.to_lowercase().chars().collect();
    if wanted.len() > SUGGEST_NAME_CHARS {
        return Vec::new();
    }
    let farthest = (wanted.len() / 3).max(3);
    let mut unique: Vec<String> = Vec::new();
    let mut scored: Vec<(usize, String)> = Vec::new();
    for candidate in names {
        if unique.contains(&candidate) {
            continue;
        }
        unique.push(candidate.clone());
        let lower: Vec<char> = candidate.to_lowercase().chars().collect();
        // Дальше порога расстояние заведомо не меньше разницы длин.
        let mut best = if lower.len() > wanted.len() + farthest {
            farthest + 1
        } else {
            distance(&lower, &wanted)
        };
        if lower.len() > wanted.len() {
            best = best.min(distance(&lower[..wanted.len()], &wanted) + 1);
        }
        if best <= farthest {
            scored.push((best, candidate));
        }
    }
    scored.sort_by(|a, b| {
        if a.0 != b.0 {
            a.0.cmp(&b.0)
        } else {
            a.1.as_bytes().cmp(b.1.as_bytes())
        }
    });
    let mut out = Vec::new();
    for (_, candidate) in scored {
        if out.len() >= limit {
            break;
        }
        out.push(candidate);
    }
    out
}

/// Написания имени в любом регистре и их места; точное — первым.
pub fn spellings(index: &Index, names: Names, name: &str) -> Vec<(String, Vec<Ref>)> {
    let mut out: Vec<(String, Vec<Ref>)> = Vec::new();
    if name.is_empty() {
        return out;
    }
    let wanted = name.to_lowercase();
    for (have, refs) in index.spellings(names, name) {
        if have == name {
            out.insert(0, (have, refs));
        } else if have.to_lowercase() == wanted {
            out.push((have, refs));
        }
    }
    out
}

/// Рёбра графа вызовов по вызывающей (`by_caller`) или вызываемой функции. Файлы BSL
/// сравниваются без учёта регистра.
pub fn calls(
    index: &Index,
    by_caller: bool,
    name: &str,
    language: Option<&str>,
    path_glob: Option<&str>,
) -> Vec<Ref> {
    let names = if by_caller {
        Names::Callers
    } else {
        Names::Callees
    };
    let glob = match path_glob {
        Some(text) if !text.trim().is_empty() => SqlGlob::of(Some(text)),
        _ => None,
    };
    let has_other_case = language.is_none() || language == Some("bsl");
    let found = if name.is_empty() || !has_other_case {
        vec![(name.to_string(), index.places(names, name))]
    } else {
        spellings(index, names, name)
    };
    let mut out = Vec::new();
    for (have, refs) in found {
        let language = if have == name { language } else { Some("bsl") };
        for at in refs {
            let entry = &index.files[at.file];
            if language_fits(entry, language) && passes(&glob, entry.path.as_str()) {
                out.push(at);
            }
        }
    }
    out
}

/// Объявлена ли функция или встречается ли имя в графе вызовов.
pub fn symbol_known(index: &Index, name: &str, language: Option<&str>) -> bool {
    for names in [Names::Functions, Names::Callers, Names::Callees] {
        for at in index.places(names, name) {
            if file_language_fits(index, at.file, language) {
                return true;
            }
        }
    }
    false
}

/// Функции с точно таким именем.
pub fn exact_functions(index: &Index, name: &str) -> Vec<Ref> {
    index.places(Names::Functions, name)
}

/// Все места одноимённых функций: точное имя (иначе NFC), за ним другие написания, но
/// только из файлов BSL — встроенный язык 1С регистр не различает.
pub fn definition_places(index: &Index, name: &str) -> Vec<Ref> {
    let mut out = by_name(index, Kind::Function, name);
    let exact = out.len();
    for (have, refs) in spellings(index, Names::Functions, name) {
        if have == name {
            continue;
        }
        for at in refs {
            if is_bsl(index, at.file) && !out[..exact].contains(&at) {
                out.push(at);
            }
        }
    }
    out
}

fn is_bsl(index: &Index, file: usize) -> bool {
    file_language_fits(index, file, Some("bsl"))
}

/// Имя процедуры 1С так, как оно объявлено, а без объявления — как записано в вызовах:
/// язык регистр не различает. Точное имя, в том числе из кода на другом языке, не меняется.
pub fn declared_name(index: &Index, name: &str) -> String {
    if !index.places(Names::Functions, name).is_empty() {
        return name.to_string();
    }
    for (have, refs) in spellings(index, Names::Functions, name) {
        if !refs.iter().any(|at| is_bsl(index, at.file)) {
            continue;
        }
        let calls = index.places(Names::Callees, name);
        let elsewhere = calls.iter().any(|at| !is_bsl(index, at.file));
        return if elsewhere { name.to_string() } else { have };
    }
    for names in [Names::Callees, Names::Callers] {
        // Точное написание, если оно есть, идёт первым.
        if let Some((have, _)) = spellings(index, names, name).into_iter().next() {
            return have;
        }
    }
    name.to_string()
}

/// Имя процедуры файла так, как оно в нём объявлено; в файлах BSL — из любого регистра.
pub fn declared_in_file(index: &Index, file: usize, name: &str) -> Option<String> {
    let rows = index.rows(file);
    let bsl = is_bsl(index, file);
    let mut found: Option<&Function> = None;
    for row in &rows.functions {
        if row.name == name {
            return Some(name.to_string());
        }
        let is_first = match found {
            Some(first) => row.line_start < first.line_start,
            None => true,
        };
        if bsl && is_first && same_name(row.name.as_str(), name) {
            found = Some(row);
        }
    }
    Some(found?.name.clone())
}

/// Одно ли это имя для встроенного языка 1С.
pub fn same_name(a: &str, b: &str) -> bool {
    a == b || (a.chars().count() == b.chars().count() && a.to_lowercase() == b.to_lowercase())
}

/// Находки `find_symbol` по видам.
#[derive(Debug, Clone, Default)]
pub struct Symbols {
    pub functions: Vec<Ref>,
    pub classes: Vec<Ref>,
    pub variables: Vec<Ref>,
    pub imports: Vec<Ref>,
}

/// Оставляет записи файлов, которые проходят отбор.
fn fitting(
    index: &Index,
    refs: Vec<Ref>,
    language: Option<&str>,
    glob: &Option<SqlGlob>,
) -> Vec<Ref> {
    let mut out = Vec::new();
    for at in refs {
        let entry = &index.files[at.file];
        if language_fits(entry, language) && passes(glob, entry.path.as_str()) {
            out.push(at);
        }
    }
    out
}

/// Точное имя среди функций, классов, переменных и импортов, у каждого вида — по `id`.
/// Функция подходит и по полному имени.
fn symbols_named(
    index: &Index,
    name: &str,
    language: Option<&str>,
    glob: &Option<SqlGlob>,
) -> Symbols {
    let find = |names: Names| fitting(index, index.places(names, name), language, glob);
    let mut functions = find(Names::Functions);
    let named = functions.len();
    for at in find(Names::Qualified) {
        if functions[..named].binary_search(&at).is_err() {
            functions.push(at);
        }
    }
    functions.sort();
    Symbols {
        functions,
        classes: find(Names::Classes),
        variables: find(Names::Variables),
        imports: find(Names::Imports),
    }
}

/// Точное имя среди функций, классов, переменных и импортов.
pub fn find_symbol(index: &Index, name: &str, language: Option<&str>) -> Symbols {
    symbols_named(index, name, language, &None)
}

/// То же с общим пределом: функции, затем классы, переменные, импорты — по пути и `id`.
pub fn find_symbol_limited(
    index: &Index,
    name: &str,
    language: Option<&str>,
    path_glob: Option<&str>,
    limit: usize,
) -> Symbols {
    let mut found = symbols_named(index, name, language, &SqlGlob::of(path_glob));
    let mut left = limit;
    found.functions.truncate(left);
    left -= found.functions.len();
    found.classes.truncate(left);
    left -= found.classes.len();
    found.variables.truncate(left);
    left -= found.variables.len();
    found.imports.truncate(left);
    found
}

/// Переменные 1С с тем же именем в другом регистре, не больше `limit`. Порядок — по байтам
/// написания, внутри — по `id`.
pub fn variables_any_case(
    index: &Index,
    name: &str,
    metadata: bool,
    paths: &Option<PathMatcher>,
    limit: usize,
) -> Vec<Ref> {
    let mut found: Vec<Ref> = Vec::new();
    let wanted = name.to_lowercase();
    if wanted.is_empty() {
        return found;
    }
    for (have, refs) in index.spellings(Names::Variables, name) {
        if have == name || have.to_lowercase() != wanted {
            continue;
        }
        for at in refs {
            let entry = &index.files[at.file];
            let known = entry.language == "bsl" || (metadata && entry.language == "xml_1c");
            let fits = match paths {
                Some(matcher) if known => matcher.is_match(entry.path.as_str()),
                Some(_) => false,
                None => known,
            };
            if fits {
                found.push(at);
            }
        }
    }
    found.truncate(limit);
    found
}

/// Импорты файла по возрастанию строки.
pub fn imports_of_file(index: &Index, file: usize) -> Vec<Ref> {
    let mut out = Vec::new();
    if file >= index.files.len() {
        return out;
    }
    let rows = index.rows(file);
    let mut item = 0;
    while item < rows.imports.len() {
        out.push(Ref { file, item });
        item += 1;
    }
    out.sort_by(|a, b| rows.imports[a.item].line.cmp(&rows.imports[b.item].line));
    out
}

/// Импорты модуля, как его имя написано в коде.
pub fn imports_of_module(index: &Index, module: &str, language: Option<&str>) -> Vec<Ref> {
    let mut found = BTreeSet::new();
    for at in index.places(Names::Modules, module) {
        found.insert(at);
    }
    // В C и C++ имя хранится вместе со скобками или кавычками.
    for written in [format!("<{module}>"), format!("\"{module}\"")] {
        for at in index.places(Names::Modules, written.as_str()) {
            if is_of(index, at, &["c", "cpp"]) {
                found.insert(at);
            }
        }
    }
    // В Go, Java и Rust последняя часть пути хранится отдельно в `name`.
    for (mark, language) in [("/", "go"), (".", "java"), ("::", "rust")] {
        if let Some((owner, name)) = module.rsplit_once(mark) {
            for at in index.places(Names::Modules, owner) {
                if is_of(index, at, &[language]) && import_name(index, at).as_deref() == Some(name)
                {
                    found.insert(at);
                }
            }
        }
    }
    for at in index.places(Names::Imports, module) {
        if !is_of(index, at, &["go", "java", "rust"]) {
            continue;
        }
        if let Some(row) = import(index, at) {
            if row.module.is_none() && row.name.as_deref() == Some(module) {
                found.insert(at);
            }
        }
    }
    let mut out = Vec::new();
    for at in found {
        if file_language_fits(index, at.file, language) {
            out.push(at);
        }
    }
    out
}

fn is_of(index: &Index, at: Ref, languages: &[&str]) -> bool {
    match index.files.get(at.file) {
        Some(entry) => languages.contains(&entry.language.as_str()),
        None => false,
    }
}

fn import_name(index: &Index, at: Ref) -> Option<String> {
    import(index, at)?.name
}
