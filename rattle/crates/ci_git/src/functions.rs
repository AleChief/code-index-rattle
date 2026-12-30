//! `git_changed_functions`: какие процедуры изменились между снимками.
//!
//! Строки diff сопоставляются с объявлениями обеих сторон, разобранными из самих
//! снимков, поэтому индекс нужен только обходу к точкам входа.

use std::collections::BTreeMap;

use ci_base::form_bin::{form_module, is_form_bin};
use ci_base::types::looks_binary;
use ci_index::kinds::parser_for;
use ci_json::Json;
use ci_tools::page::{PageInfo, block, slice};

use crate::GitRepo;
use crate::answer::{Fields, finish, number, pinned_range, put};
use crate::args::Args;
use crate::changes::{ChangedFile, changed_files, head, path_filter, tree};
use crate::clock::{Clock, Meter};
use crate::entry_points::{self, Limits};
use crate::failure::{GitError, LATE};
use crate::form_diff::{Lines, changed_ranges};
use crate::oid::Oid;
use crate::patch::{Differ, Renames};
use crate::pathspec::Pathspec;
use crate::place::{Place, Revision};
use crate::snapshot::{read_file, size_of};

/// Больше файлов за один вызов не разбирается.
const MAX_FILES: usize = 300;
/// Файл больше этого не разбирается: разбор занимает в десятки раз больше текста.
const MAX_SOURCE: u64 = 64 * 1024 * 1024;
pub const EXAMPLES_SHOWN: usize = 20;

const LANGUAGES: [&str; 14] = [
    "python",
    "javascript",
    "typescript",
    "java",
    "rust",
    "go",
    "bsl",
    "php",
    "c",
    "cpp",
    "csharp",
    "ruby",
    "swift",
    "html",
];

/// Строки одной стороны, с первой по последнюю.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

/// Одно место правки. У стороны без строк отрезка нет.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hunk {
    pub old: Option<Span>,
    pub new: Option<Span>,
}

fn parse_span(text: &str) -> Option<Option<Span>> {
    let (start, count) = match text.split_once(',') {
        Some((start, count)) => (start.parse::<usize>().ok()?, count.parse::<usize>().ok()?),
        None => (text.parse::<usize>().ok()?, 1),
    };
    if count == 0 {
        return Some(None);
    }
    Some(Some(Span {
        start,
        end: start + count - 1,
    }))
}

fn parse_hunk(line: &str) -> Option<Hunk> {
    let (ranges, _) = line.strip_prefix("@@ -")?.split_once(" @@")?;
    let (old, new) = ranges.split_once(" +")?;
    Some(Hunk {
        old: parse_span(old)?,
        new: parse_span(new)?,
    })
}

/// Места правок из текста `diff -U0`.
pub fn parse_hunks(patch: &str) -> Vec<Hunk> {
    let mut out = Vec::new();
    for line in patch.lines() {
        if let Some(hunk) = parse_hunk(line) {
            out.push(hunk);
        }
    }
    out
}

#[derive(Debug, Clone)]
pub struct Declaration {
    pub name: String,
    pub qualified_name: Option<String>,
    pub line_start: usize,
    pub line_end: usize,
}

impl Declaration {
    /// Сколько строк объявления попало в отрезок.
    fn overlap(&self, span: Option<Span>) -> usize {
        let span = match span {
            Some(span) => span,
            None => return 0,
        };
        let first = span.start.max(self.line_start);
        let last = span.end.min(self.line_end);
        if first > last { 0 } else { last - first + 1 }
    }

    fn touches(&self, span: Option<Span>) -> bool {
        match span {
            Some(span) => span.start <= self.line_end && self.line_start <= span.end,
            None => false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ChangedFunction {
    pub path: String,
    pub old_path: Option<String>,
    pub name: String,
    pub qualified_name: Option<String>,
    /// `added`, `deleted` или `modified`.
    pub change: &'static str,
    pub changed_lines: usize,
    /// Строки в снимке `to`.
    pub lines: Option<Span>,
    /// Строки в снимке `from`.
    pub old_lines: Option<Span>,
}

impl ChangedFunction {
    fn to_json(&self) -> Json {
        let mut out: Fields = Vec::new();
        put(&mut out, "path", Json::text(self.path.as_str()));
        if let Some(old_path) = &self.old_path {
            put(&mut out, "old_path", Json::text(old_path.as_str()));
        }
        put(&mut out, "name", Json::text(self.name.as_str()));
        if let Some(qualified) = &self.qualified_name {
            put(&mut out, "qualified_name", Json::text(qualified.as_str()));
        }
        put(&mut out, "change", Json::text(self.change));
        put(&mut out, "changed_lines", number(self.changed_lines));
        if let Some(lines) = &self.lines {
            put(&mut out, "line_start", number(lines.start));
            put(&mut out, "line_end", number(lines.end));
        }
        if let Some(lines) = &self.old_lines {
            put(&mut out, "old_line_start", number(lines.start));
            put(&mut out, "old_line_end", number(lines.end));
        }
        Json::Object(out)
    }

    fn first_line(&self) -> usize {
        match self.lines.or(self.old_lines) {
            Some(lines) => lines.start,
            None => 0,
        }
    }
}

/// Объявления двух сторон с одним именем.
#[derive(Default)]
struct Namesakes<'a> {
    old: Vec<&'a Declaration>,
    new: Vec<&'a Declaration>,
}

/// Изменённые процедуры файла и число правок вне объявлений. Одноимённые
/// сопоставляются по порядку, поэтому переименование — это удаление и добавление.
pub fn map_changes(
    path: &str,
    old_path: Option<&str>,
    old: &[Declaration],
    new: &[Declaration],
    hunks: &[Hunk],
    ignore_case: bool,
) -> (Vec<ChangedFunction>, usize) {
    map_until(
        path,
        old_path,
        old,
        new,
        hunks,
        ignore_case,
        Clock::default(),
    )
}

/// То же, но не дольше срока: одноимённых процедур и правок бывают сотни тысяч.
fn map_until(
    path: &str,
    old_path: Option<&str>,
    old: &[Declaration],
    new: &[Declaration],
    hunks: &[Hunk],
    ignore_case: bool,
    clock: Clock,
) -> (Vec<ChangedFunction>, usize) {
    let mut meter = Meter::new(clock);
    let key = |name: &str| {
        if ignore_case {
            name.to_lowercase()
        } else {
            name.to_string()
        }
    };
    let mut names: BTreeMap<String, Namesakes> = BTreeMap::new();
    for item in old {
        names
            .entry(key(item.name.as_str()))
            .or_default()
            .old
            .push(item);
    }
    for item in new {
        names
            .entry(key(item.name.as_str()))
            .or_default()
            .new
            .push(item);
    }
    let mut out = Vec::new();
    for sides in names.values() {
        for index in 0..sides.old.len().max(sides.new.len()) {
            let was = sides.old.get(index).copied();
            let now = sides.new.get(index).copied();
            let shown = match now.or(was) {
                Some(shown) => shown,
                None => continue,
            };
            let mut touched = false;
            let mut changed_lines = 0;
            if meter.spend(hunks.len()) {
                return (out, 0);
            }
            for hunk in hunks {
                if let Some(item) = was {
                    touched |= item.touches(hunk.old);
                    changed_lines += item.overlap(hunk.old);
                }
                if let Some(item) = now {
                    touched |= item.touches(hunk.new);
                    changed_lines += item.overlap(hunk.new);
                }
            }
            let change = match (was, now) {
                (Some(_), Some(_)) if !touched => continue,
                (Some(_), Some(_)) => "modified",
                (None, _) => "added",
                (_, None) => "deleted",
            };
            let lines = |item: Option<&Declaration>| {
                item.map(|item: &Declaration| Span {
                    start: item.line_start,
                    end: item.line_end,
                })
            };
            out.push(ChangedFunction {
                path: path.to_string(),
                old_path: old_path.map(|path: &str| path.to_string()),
                name: shown.name.clone(),
                qualified_name: shown.qualified_name.clone(),
                change,
                changed_lines,
                lines: lines(now),
                old_lines: lines(was),
            });
        }
    }
    let mut outside = 0;
    for hunk in hunks {
        if meter.spend(old.len() + new.len()) {
            break;
        }
        let inside = old.iter().any(|item: &Declaration| item.touches(hunk.old))
            || new.iter().any(|item: &Declaration| item.touches(hunk.new));
        if !inside {
            outside += 1;
        }
    }
    out.sort_by(|a: &ChangedFunction, b: &ChangedFunction| {
        a.first_line()
            .cmp(&b.first_line())
            .then_with(|| a.name.cmp(&b.name))
    });
    (out, outside)
}

/// Процедуры файла в том виде, в каком их видит разборщик языка.
pub fn declarations(language: &str, text: &str, path: &str) -> Vec<Declaration> {
    let mut out = Vec::new();
    if looks_binary(text.as_bytes()) {
        return out;
    }
    let parsed = ci_lang_a::parse(language, text, path)
        .or_else(|| ci_lang_b::parse(language, text, path))
        .or_else(|| ci_lang_c::parse(language, text, path));
    if let Some(parsed) = parsed {
        for function in parsed.functions {
            out.push(Declaration {
                name: function.name,
                qualified_name: function.qualified_name,
                line_start: function.line_start as usize,
                line_end: function.line_end as usize,
            });
        }
    }
    out
}

/// Итог по одному файлу.
enum Outcome {
    /// Почему файл пропущен.
    Skipped(&'static str),
    Mapped(Vec<ChangedFunction>, usize),
}

/// Содержимое файла, у обычной формы — её модуль; `None` — двоичное или не UTF-8.
pub fn text_at(place: &mut Place, rev: &Revision, path: &str) -> Result<Option<String>, GitError> {
    let bytes = match read_file(place, rev, path)? {
        Some(bytes) => bytes,
        // Имя не в UTF-8: его замена в списке изменений уже не находит файл.
        None => {
            let path = place.repo_path(path);
            let stderr = format!(
                "fatal: path '{path}' does not exist in '{}'",
                rev.hash.to_hex()
            );
            return Err(place.failed(stderr.as_str()));
        }
    };
    if is_form_bin(path) {
        return Ok(form_module(&bytes));
    }
    if bytes[..bytes.len().min(8000)].contains(&0) {
        return Ok(None);
    }
    Ok(std::str::from_utf8(&bytes)
        .ok()
        .map(|text: &str| text.to_string()))
}

fn examine(
    place: &mut Place,
    from: &Revision,
    to: &Revision,
    file: &ChangedFile,
    languages: &[String],
) -> Result<Outcome, GitError> {
    let path = file.path.as_str();
    let language = match parser_for(path, languages) {
        Some(language) => language,
        None => return Ok(Outcome::Skipped("нет разборщика процедур")),
    };
    if let Some(reason) = file.obstacle {
        return Ok(Outcome::Skipped(reason));
    }
    let is_form = is_form_bin(path);
    if file.binary && !is_form {
        return Ok(Outcome::Skipped("двоичное содержимое"));
    }
    // Копия появилась в диапазоне целиком, с её источником не сравниваем.
    let is_added = file.status == 'A' || file.status == 'C';
    let old_path = if file.status == 'R' {
        file.old_path.as_deref()
    } else {
        None
    };
    let source = old_path.unwrap_or(path);
    for (rev, path, is_read) in [(from, source, !is_added), (to, path, file.status != 'D')] {
        if is_read && size_of(place, rev, path).is_some_and(|size: u64| size > MAX_SOURCE) {
            return Ok(Outcome::Skipped("файл слишком велик для разбора"));
        }
    }
    let old_text = if is_added {
        Some(String::new())
    } else {
        text_at(place, from, source)?
    };
    let new_text = if file.status == 'D' {
        Some(String::new())
    } else {
        text_at(place, to, path)?
    };
    let (old_text, new_text) = match (old_text, new_text) {
        (Some(old_text), Some(new_text)) => (old_text, new_text),
        _ => return Ok(Outcome::Skipped("двоичное или недекодируемое содержимое")),
    };
    let hunks = if is_added {
        let end = new_text.lines().count();
        vec![Hunk {
            old: None,
            new: if end > 0 {
                Some(Span { start: 1, end })
            } else {
                None
            },
        }]
    } else if is_form {
        let old: Vec<&str> = old_text.lines().collect();
        let new: Vec<&str> = new_text.lines().collect();
        let mut out = Vec::new();
        for (old, new) in changed_ranges(&old, &new, place.repo.clock) {
            out.push(Hunk {
                old: span_of(old),
                new: span_of(new),
            });
        }
        out
    } else {
        hunks_of(place, &from.hash, &to.hash, path, old_path)?
    };
    let old = declarations(language, old_text.as_str(), source);
    let new = declarations(language, new_text.as_str(), path);
    let (changed, outside) = map_until(
        path,
        old_path,
        &old,
        &new,
        &hunks,
        language == "bsl",
        place.repo.clock,
    );
    Ok(Outcome::Mapped(changed, outside))
}

fn span_of(lines: Lines) -> Option<Span> {
    if lines.is_empty() {
        return None;
    }
    Some(Span {
        start: lines.start + 1,
        end: lines.end,
    })
}

fn hunks_of(
    place: &mut Place,
    from: &Oid,
    to: &Oid,
    path: &str,
    old_path: Option<&str>,
) -> Result<Vec<Hunk>, GitError> {
    let old = tree(place, from)?;
    let new = tree(place, to)?;
    match raw_hunks(place, &old, &new, path, old_path) {
        Ok(patch) => Ok(parse_hunks(&String::from_utf8_lossy(&patch))),
        Err(stderr) => Err(place.failed(stderr.as_str())),
    }
}

fn raw_hunks(
    place: &mut Place,
    old: &Oid,
    new: &Oid,
    path: &str,
    old_path: Option<&str>,
) -> Result<Vec<u8>, String> {
    let repo = &mut place.repo;
    let prefix = repo.prefix.clone();
    let mut paths = vec![format!("{prefix}{path}").into_bytes()];
    if let Some(old_path) = old_path {
        paths.push(format!("{prefix}{old_path}").into_bytes());
    }
    let spec = Pathspec::literal(paths);
    let mut differ = Differ::new(repo)?;
    let mut out = Vec::new();
    for change in differ
        .changes(repo, old, new, &spec, prefix.as_str(), Renames::Always)?
        .iter()
    {
        out.extend_from_slice(&differ.patch(repo, change, 0, prefix.as_str())?);
    }
    Ok(out)
}

/// Итоги по всем файлам.
#[derive(Default)]
struct Summary {
    functions: Vec<ChangedFunction>,
    outside: Vec<Json>,
    skipped: Vec<Json>,
    files_total: usize,
    files_examined: usize,
}

fn note(path: &str, name: &str, value: Json) -> Json {
    let mut out: Fields = Vec::new();
    put(&mut out, "path", Json::text(path));
    put(&mut out, name, value);
    Json::Object(out)
}

fn summarize(
    place: &mut Place,
    from: &Revision,
    to: &Revision,
    pattern: Option<&str>,
    files_offset: usize,
) -> Result<Summary, GitError> {
    let mut out = Summary::default();
    if from.hash == to.hash {
        return Ok(out);
    }
    let mut files = changed_files(place, &from.hash, &to.hash)?;
    if let Some(glob) = path_filter(place, pattern)? {
        let passed: Vec<bool> = files
            .iter()
            .map(|file| glob.is_match(file.path.as_str()))
            .collect();
        files = ci_tools::keep_passed(files, &passed);
    }
    let mut languages = Vec::new();
    for language in LANGUAGES {
        languages.push(language.to_string());
    }
    out.files_total = files.len();
    slice(&mut files, files_offset, MAX_FILES);
    out.files_examined = files.len();
    for file in files.iter() {
        // Разбор одного файла не прервать, поэтому срок сверяется перед каждым.
        if place.repo.clock.is_over() {
            return Err(place.error(LATE));
        }
        let path = file.path.as_str();
        match examine(place, from, to, file, &languages)? {
            Outcome::Skipped(reason) => {
                out.skipped.push(note(path, "reason", Json::text(reason)));
            }
            Outcome::Mapped(changed, outside) => {
                out.functions.extend(changed);
                if outside > 0 {
                    out.outside.push(note(path, "hunks", number(outside)));
                }
            }
        }
    }
    Ok(out)
}

/// Блок `page`. `files` — с какого файла начали, до какого дошли и остались ли файлы: когда
/// процедуры разобранных файлов кончились, продолжение переходит к следующим файлам.
fn put_page(
    out: &mut Fields,
    page: PageInfo,
    total: usize,
    from: &Revision,
    to: &Revision,
    files: (usize, usize, bool),
) {
    let (files_offset, files_seen, files_truncated) = files;
    let mut pin = pinned_range(from, to);
    if files_truncated && !page.has_more {
        if let Json::Object(fields) = &mut pin {
            put(fields, "files_offset", number(files_seen));
        }
        // Смещение за концом переходит к следующим файлам остатком.
        let rest = page.offset.saturating_sub(total);
        let page = block(page.offset, page.shown, None, Some(rest), pin);
        put(out, "page", page);
        return;
    }
    if files_offset > 0 && !page.has_more && page.offset == 0 {
        let empty = Json::Object(Vec::new());
        put(out, "page", block(0, page.shown, None, None, empty));
        return;
    }
    page.put_pinned(out, pin);
}

pub fn git_changed_functions(
    target: &GitRepo,
    place: &mut Place,
    args: &Args,
) -> Result<String, GitError> {
    let limit = place.positive(args.count("limit"), 100, "limit")?;
    let max_depth = place.positive(args.count("max_depth"), 3, "max_depth")?;
    let max_nodes = place.positive(args.count("max_nodes"), entry_points::NODE_CAP, "max_nodes")?;
    let (from, to) = place.range(args.text("from"), args.text("to"), args.text("tz"))?;
    let files_offset = args.count("files_offset").unwrap_or(0);
    let pattern = args.text("path_glob");
    let mut found = summarize(place, &from, &to, pattern, files_offset)?;
    let mut by_change: BTreeMap<&str, usize> = BTreeMap::new();
    let mut starts = Vec::new();
    for function in found.functions.iter() {
        *by_change.entry(function.change).or_default() += 1;
        if function.change != "deleted" {
            starts.push((function.path.clone(), function.name.clone()));
        }
    }
    let total = found.functions.len();
    let offset = args.count("offset").unwrap_or(0);
    let mut page = slice(&mut found.functions, offset, limit);
    let mut shown = Vec::new();
    for function in found.functions.iter() {
        shown.push(function.to_json());
    }
    let mut counts: Fields = Vec::new();
    for (change, count) in by_change {
        put(&mut counts, change, number(count));
    }
    let files_seen = files_offset.saturating_add(found.files_examined);
    let files_truncated = found.files_total > files_seen;
    let truncated = page.has_more;
    if files_offset > 0 || files_truncated {
        // Счёт процедур относится только к файлам этого вызова.
        page.total = None;
    }
    let mut out = head(place, &from, &to);
    put(&mut out, "empty_range", Json::Bool(from.hash == to.hash));
    put(&mut out, "limit", number(limit));
    put(&mut out, "files_total", number(found.files_total));
    put(&mut out, "files_examined", number(found.files_examined));
    put(&mut out, "files_truncated", Json::Bool(files_truncated));
    put(&mut out, "functions_total", number(total));
    put(&mut out, "by_change", Json::Object(counts));
    put(&mut out, "shown", number(shown.len()));
    put(&mut out, "truncated", Json::Bool(truncated));
    put_page(
        &mut out,
        page,
        total,
        &from,
        &to,
        (files_offset, files_seen, files_truncated),
    );
    put(&mut out, "functions", Json::Array(shown));
    put(
        &mut out,
        "changes_outside_functions",
        Json::Array(found.outside),
    );
    put(&mut out, "files_skipped_total", number(found.skipped.len()));
    found.skipped.truncate(EXAMPLES_SHOWN);
    put(&mut out, "files_skipped", Json::Array(found.skipped));
    if files_truncated {
        let hint = format!(
            "разобрано {} изменённых файлов из {}: functions_total и by_change относятся \
             только к ним; остальные — по page.next_call, либо сузьте path_glob или диапазон",
            found.files_examined, found.files_total
        );
        put(&mut out, "hint", Json::String(hint));
    } else if truncated {
        let hint = "список обрезан по limit: увеличьте limit или сузьте path_glob/диапазон";
        put(&mut out, "hint", Json::text(hint));
    }
    if args.flag("include_entry_points") {
        let limits = Limits {
            depth: max_depth,
            nodes: max_nodes,
            clock: place.repo.clock,
        };
        let section = entry_points::section(target, &starts, &limits, files_truncated);
        put(&mut out, "entry_points", section);
    }
    Ok(finish(out))
}
