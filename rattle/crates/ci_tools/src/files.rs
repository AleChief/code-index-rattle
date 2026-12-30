//! Инструменты по файлам: `stat_file`, `list_files`, `read_file`.

use crate::derived::Notes;
use crate::hints;
use crate::json::{count, error, failed, object, set, wrap};
use crate::page::{PageInfo, Window, span};
use crate::paths::{SqlGlob, passes, sqlite_like, without_current_dir};
use crate::scope::{Budget, Scope, Stop, Usage};
use crate::store::{language_fits, resolve_path};
use crate::unicode::nfc;
use crate::view;
use ci_base::index::{Category, Index};
use ci_base::info::{FileInfo, MARK};
use ci_json::Json;

const LIST_LIMIT: usize = 500;
const READ_LINES: usize = 5_000;
const READ_BYTES: usize = 500 * 1024;
const READ_BYTES_WHOLE: usize = 32 * 1024;
const READ_BYTES_HARD: usize = 2 * 1024 * 1024;

/// Виден ли файл поиску по коду.
pub fn in_code(entry: &FileInfo) -> bool {
    entry.category == Category::Code
}

/// Содержимое файла без метки порядка байтов.
pub fn without_mark(content: &str) -> &str {
    match content.strip_prefix(MARK) {
        Some(rest) => rest,
        None => content,
    }
}

/// «Файл не найден»: если дело в имени файла, называет настоящую причину.
pub fn missing_file(index: &Index, path: &str, answer: Json) -> Json {
    match view::not_indexed_by_name(index, path) {
        Some(reason) => object(vec![
            ("error", Json::text(reason.as_str())),
            ("reason", Json::text("not_indexed_by_name")),
        ]),
        None => answer,
    }
}

pub fn stat_file(index: &Index, path: &str) -> Json {
    let at = match resolve_path(index, path) {
        Ok(at) => at,
        Err(message) => {
            return failed("stat_file", message.as_str());
        }
    };
    let entry = match at {
        Some(at) => &index.files[at],
        None => return absent_file(index, path),
    };
    let category = if entry.is_text() { "text" } else { "code" };
    let time = view::indexed_at_utc(entry.indexed_at.as_str());
    let mut out = vec![
        ("exists", Json::Bool(true)),
        ("path", Json::text(entry.path.as_str())),
        ("language", Json::text(entry.language.as_str())),
        ("size", Json::Int(entry.size)),
        ("mtime", Json::Int(entry.mtime)),
        ("lines_total", count(entry.lines_total)),
        ("indexed_at", Json::text(time.as_str())),
        ("category", Json::text(category)),
    ];
    if category == "code" {
        out.push(("oversize", Json::Bool(entry.oversize)));
    }
    object(out)
}

fn absent_file(index: &Index, path: &str) -> Json {
    let hint = match view::not_indexed_by_name(index, path) {
        Some(reason) => reason,
        None if index.files.is_empty() => hints::HINT_EMPTY_INDEX.to_string(),
        None => "Файл не в индексе по этому пути. Путь — относительный от корня репо. \
                 Найдите точный путь: list_files(pattern=\"**/<имя>*\") или \
                 get_file_summary; по содержимому — grep_code(regex=…)."
            .to_string(),
    };
    object(vec![
        ("exists", Json::Bool(false)),
        ("path", Json::text(path)),
        ("hint", Json::text(hint.as_str())),
    ])
}

/// Отбор файлов `list_files`.
#[derive(Debug, Clone, Default)]
pub struct FileFilter {
    pub pattern: Option<String>,
    pub path_prefix: Option<String>,
    pub language: Option<String>,
}

/// Готовый к сравнению отбор.
struct Sieve {
    glob: Option<SqlGlob>,
    prefix: Option<String>,
}

impl FileFilter {
    fn sieve(&self) -> Sieve {
        let prefix = match &self.path_prefix {
            Some(prefix) => {
                let escaped = nfc(without_current_dir(prefix.as_str()))
                    .replace('\\', "\\\\")
                    .replace('%', "\\%")
                    .replace('_', "\\_");
                Some(format!("{escaped}%"))
            }
            None => None,
        };
        Sieve {
            glob: SqlGlob::of(self.pattern.as_deref()),
            prefix,
        }
    }

    fn fits(&self, sieve: &Sieve, entry: &FileInfo) -> bool {
        if !language_fits(entry, self.language.as_deref())
            || !passes(&sieve.glob, entry.path.as_str())
        {
            return false;
        }
        match &sieve.prefix {
            Some(prefix) => sqlite_like(
                prefix.as_str(),
                nfc(entry.path.as_str()).as_str(),
                Some('\\'),
            ),
            None => true,
        }
    }
}

fn listed(index: &Index, found: &[usize]) -> Json {
    let mut out = Vec::new();
    for at in found {
        let entry = &index.files[*at];
        let line = format!(
            "{} | {} | {} lines | {}",
            entry.path, entry.language, entry.lines_total, entry.size
        );
        out.push(Json::String(line));
    }
    Json::Array(out)
}

fn paths_of(index: &Index, found: &[usize]) -> Vec<String> {
    let mut out = Vec::new();
    for at in found {
        out.push(index.files[*at].path.clone());
    }
    out
}

fn list_empty_hint(index: &Index) -> Json {
    if index.files.is_empty() {
        Json::text(hints::HINT_EMPTY_INDEX)
    } else {
        Json::text(hints::HINT_LIST_FILES_EMPTY)
    }
}

const NOT_THE_WHOLE_LIST: &str = "Показаны первые файлы по алфавиту — это НЕ весь список. \
     Поднимите limit= либо сузьте pattern=/path_prefix=/language=. \
     Если считаете количество (сколько объектов какого вида, сколько \
     модулей или форм) — НЕ листайте страницы: в репозитории 1С это \
     один запрос bsl_sql с GROUP BY по metadata_objects / \
     metadata_modules / metadata_forms.";

pub fn list_files(index: &Index, filter: &FileFilter, window: &Window, scope: &mut Scope) -> Json {
    let want = window.limit.unwrap_or(LIST_LIMIT);
    if let Some(outer) = scope.limit {
        return list_in_scope(index, filter, want.min(outer), scope);
    }
    let sieve = filter.sieve();
    let mut fitting = Vec::new();
    for (at, entry) in index.files.iter().enumerate() {
        if filter.fits(&sieve, entry) {
            fitting.push(at);
        }
    }
    let total = fitting.len();
    let cut = span(total, window.offset, want);
    let found = &fitting[cut.from..cut.to];
    // Короче предела — список кончился, и счёт для этого не нужен.
    let page = if found.len() >= want {
        PageInfo::of_total(window.offset, found.len(), total)
    } else {
        PageInfo::open(window.offset, found.len(), false)
    };
    let mut extra = Vec::new();
    if page.has_more {
        set(&mut extra, "truncated", Json::Bool(true));
        set(&mut extra, "total", count(total));
        set(&mut extra, "shown", count(found.len()));
        set(&mut extra, "limit", count(want));
        set(&mut extra, "hint", Json::text(NOT_THE_WHOLE_LIST));
    } else if found.is_empty() && want > 0 {
        set(&mut extra, "hint", list_empty_hint(index));
    }
    page.put(&mut extra);
    Notes::of(index, &paths_of(index, found)).apply(&mut extra);
    wrap(listed(index, found), extra)
}

/// Просматривает файлы, пока не кончатся они, предел находок или общий предел набора.
fn scan_files(
    index: &Index,
    filter: &FileFilter,
    want: usize,
    most: usize,
    usage: &mut Usage,
) -> Vec<usize> {
    let sieve = filter.sieve();
    let mut found = Vec::new();
    for (at, entry) in index.files.iter().enumerate() {
        if usage.files >= most {
            usage.stopped = Some(Stop::Files);
            break;
        }
        usage.files += 1;
        if filter.fits(&sieve, entry) {
            found.push(at);
            usage.matches += 1;
            if found.len() >= want {
                usage.stopped = Some(Stop::Matches);
                break;
            }
        }
    }
    found
}

/// Сколько первых строк списка умещается в `budget` байт.
fn fitting_lines(lines: &Json, budget: usize) -> usize {
    let mut used = 0usize;
    let mut taken = 0;
    if let Json::Array(items) = lines {
        for item in items {
            used = used.saturating_add(item.to_text().len()).saturating_add(1);
            if used > budget {
                break;
            }
            taken += 1;
        }
    }
    taken
}

/// Список файлов внутри набора репозиториев: просмотренные файлы идут в общий предел.
fn list_in_scope(index: &Index, filter: &FileFilter, want: usize, scope: &mut Scope) -> Json {
    let budget = scope.remaining(Budget::multi_repo());
    let mut usage = Usage::default();
    let mut found = Vec::new();
    if scope.is_late() {
        usage.stopped = Some(Stop::Cancelled);
    } else if budget.files == 0 {
        usage.stopped = Some(Stop::Files);
    } else if want == 0 {
        usage.stopped = Some(Stop::Matches);
    } else {
        found = scan_files(index, filter, want, budget.files, &mut usage);
    }
    scope.record(&usage, &found);
    // Список обязан уместиться в предел ответа: соседняя машина отклоняет ответ больше
    // предела целиком.
    let fits = fitting_lines(&listed(index, &found), scope.response_bytes(usize::MAX));
    let is_cut = crate::page::shorten(&mut found, fits);
    let complete = usage.stopped.is_none() && !is_cut;
    let reason = match usage.stopped {
        _ if is_cut => Json::text("response_bytes"),
        Some(Stop::Matches) => Json::text("limit"),
        Some(Stop::Cancelled) => Json::text("timeout"),
        Some(_) => Json::text("scan_budget"),
        None => Json::Null,
    };
    let mut extra = Vec::new();
    set(&mut extra, "complete", Json::Bool(complete));
    set(&mut extra, "truncated", Json::Bool(!complete));
    set(&mut extra, "shown", count(found.len()));
    set(&mut extra, "limit", count(want));
    set(&mut extra, "reason", reason);
    set(&mut extra, "search_usage", usage.to_json());
    PageInfo::open(0, found.len(), !complete).put(&mut extra);
    if complete && found.is_empty() {
        set(&mut extra, "hint", list_empty_hint(index));
    }
    Notes::of(index, &paths_of(index, &found)).apply(&mut extra);
    wrap(listed(index, &found), extra)
}

/// Часть содержимого по диапазону строк.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slice {
    pub content: String,
    pub lines: usize,
    pub truncated: bool,
    /// Единственная строка отдана не целиком: её длина в байтах.
    pub cut_line: Option<usize>,
}

/// Строки `start..=end` (с единицы) с мягким пределом и отказом сверх жёсткого.
pub fn slice_lines(
    content: &str,
    start: Option<usize>,
    end: Option<usize>,
    soft_bytes: usize,
) -> Result<Slice, String> {
    let lines: Vec<&str> = content.lines().collect();
    let total = lines.len();
    let first = match start {
        Some(start) => start.saturating_sub(1).min(total),
        None => 0,
    };
    let last = match end {
        Some(end) => end.min(total),
        None => total,
    };
    if first > last {
        return Ok(Slice {
            content: String::new(),
            lines: 0,
            truncated: false,
            cut_line: None,
        });
    }
    let mut size = 0;
    for line in &lines[first..last] {
        size += line.len() + 1;
    }
    if size > READ_BYTES_HARD {
        return Err(format!(
            "read_file: запрошенный диапазон ~{size} байт превышает hard-cap {READ_BYTES_HARD} байт. \
             Уточните line_start/line_end."
        ));
    }
    let mut out = String::new();
    let mut used = 0;
    let mut taken = 0;
    for line in &lines[first..last] {
        used += line.len() + 1;
        if taken == READ_LINES || used > soft_bytes {
            break;
        }
        if taken > 0 {
            out.push('\n');
        }
        out.push_str(line);
        taken += 1;
    }
    if taken == 0 && last > first {
        // Первая же строка длиннее предела: отдаём её начало.
        return Ok(Slice {
            content: ci_base::marks::head_bytes(lines[first], soft_bytes).to_string(),
            lines: 1,
            truncated: true,
            cut_line: Some(lines[first].len()),
        });
    }
    Ok(Slice {
        content: out,
        lines: taken,
        truncated: taken < last - first,
        cut_line: None,
    })
}

/// Чего не видно из самого содержимого; `None` — сказать нечего.
fn read_hint(
    slice: &Slice,
    start: Option<usize>,
    whole: bool,
    lines_total: usize,
) -> Option<String> {
    if let Some(size) = slice.cut_line {
        let line = start.unwrap_or(1).max(1);
        let shown = slice.content.len();
        let begin = format!(
            "Строка {line} длиннее предела ответа: показано её начало, {shown} из {size} байт."
        );
        let rest = if whole {
            format!("Больше отдаёт вызов с line_start={line}.")
        } else {
            "Остаток строки read_file не отдаёт: нужное место ищите через grep_text или grep_code."
                .to_string()
        };
        return Some(format!("{begin} {rest}"));
    }
    if slice.truncated {
        let text =
            "Содержимое усечено. Укажите line_start и line_end, чтобы прочитать нужные строки.";
        return Some(text.to_string());
    }
    if slice.content.contains('\u{FFFD}') {
        let text = "Файл не в UTF-8: вместо части символов в индексе стоит U+FFFD. Поиск по \
                    русскому тексту такого файла ничего не найдёт.";
        return Some(text.to_string());
    }
    if start.unwrap_or(0) > lines_total.max(1) {
        return Some(format!(
            "Строк с такими номерами нет: всего в файле — {lines_total}."
        ));
    }
    None
}

/// С какой строки читать дальше; `None` — читать нечего. `last` — последняя запрошенная.
/// Строку, которая не вошла в чтение файла без диапазона, вызов с диапазоном отдаёт дальше:
/// предел у него больше. Не вошла и туда — она пропускается, иначе чтение стояло бы на месте.
fn next_line(slice: &Slice, start: Option<usize>, whole: bool, last: usize) -> Option<usize> {
    if !slice.truncated {
        return None;
    }
    let from = start.unwrap_or(1).max(1);
    if whole && slice.cut_line.is_some() {
        return Some(from);
    }
    let next = from.saturating_add(slice.lines.max(1));
    if next > last { None } else { Some(next) }
}

/// Продолжение усечённого чтения.
fn next_lines(slice: &Slice, next: usize, lines_total: usize) -> Json {
    object(vec![
        ("lines_shown", count(slice.lines)),
        ("lines_total", count(lines_total)),
        ("has_more", Json::Bool(true)),
        ("next_line", count(next)),
        ("pin", object(vec![("line_start", count(next))])),
    ])
}

pub fn read_file(index: &Index, path: &str, start: Option<usize>, end: Option<usize>) -> Json {
    let first = start.unwrap_or(1);
    if let Some(end) = end
        && end < first
    {
        let text = format!("line_end ({end}) не может быть меньше line_start ({first})");
        return failed("read_file", text.as_str());
    }
    let at = match resolve_path(index, path) {
        Ok(at) => at,
        Err(message) => return failed("read_file", message.as_str()),
    };
    let (at, entry) = match at {
        Some(at) => (at, &index.files[at]),
        None => {
            let text = format!("Файл '{path}' не найден в индексе");
            return missing_file(index, path, error(text.as_str()));
        }
    };
    let time = view::indexed_at_utc(entry.indexed_at.as_str());
    let mut out = vec![
        ("lines_total", count(entry.lines_total)),
        ("indexed_at", Json::text(time.as_str())),
        ("file_size", Json::Int(entry.size)),
        ("mtime", Json::Int(entry.mtime)),
    ];
    // Сначала оригинал читает текстовую копию: у файла с `also_text` она есть всегда.
    if entry.oversize && !entry.also_text {
        out.push(("content", Json::text("")));
        out.push(("lines_returned", count(0)));
        out.push(("truncated", Json::Bool(false)));
        out.push(("category", Json::text("code")));
        out.push(("oversize", Json::Bool(true)));
        out.push((
            "hint",
            Json::text(
                "Файл oversize: content не сохранён в индексе. \
                 Используйте get_function/get_class/grep_body.",
            ),
        ));
        return wrap(object(out), Vec::new());
    }
    let whole = start.is_none() && end.is_none();
    let soft = if whole { READ_BYTES_WHOLE } else { READ_BYTES };
    let content = index.text(at);
    let slice = match slice_lines(without_mark(content.as_str()), start, end, soft) {
        Ok(slice) => slice,
        Err(message) => return failed("read_file", message.as_str()),
    };
    let category = if entry.is_text() { "text" } else { "code" };
    out.push(("content", Json::text(slice.content.as_str())));
    out.push(("lines_returned", count(slice.lines)));
    out.push(("truncated", Json::Bool(slice.truncated)));
    out.push(("category", Json::text(category)));
    if let Some(hint) = read_hint(&slice, start, whole, entry.lines_total) {
        out.push(("hint", Json::String(hint)));
    }
    let mut extra = Vec::new();
    let last = end.unwrap_or(entry.lines_total).min(entry.lines_total);
    if let Some(next) = next_line(&slice, start, whole, last) {
        set(
            &mut extra,
            "page",
            next_lines(&slice, next, entry.lines_total),
        );
    }
    wrap(object(out), extra)
}
