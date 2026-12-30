//! `grep_body`: поиск в телах функций и классов.

use crate::args::Args;
use crate::derived::Notes;
use crate::grep::{RESPONSE_CAP, filter_hint};
use crate::hints;
use crate::json::{count, failed, set, wrap};
use crate::page::{PageInfo, Window};
use crate::paths::{SqlGlob, passes};
use crate::scope::{Scope, Stop};
use crate::source::{Source, add_binding_hint};
use crate::store::language_fits;
use ci_base::index::{Index, Ref};
use ci_base::info::FileInfo;
use ci_base::rows::Rows;
use ci_base::segment::Texts;
use ci_json::Json;
use ci_match::{Regex, Searcher, needed};
use ci_words::pieces::Pieces;

const DEFAULT_LIMIT: usize = 30;
/// Столько файлов читается без отбора: часто их хватает, а отбор тоже чего-то стоит.
const READ_FIRST: usize = 64;
/// Столько совпавших строк называет ответ; остальные считаются.
const LINES_SHOWN: usize = 3;

/// Условия `grep_body`. Из `pattern` и `regex` заполнено одно, см. [`criterion`]: и тела,
/// и строки внутри тела ищет оно.
#[derive(Debug, Clone, Default)]
pub struct BodyQuery {
    pub pattern: Option<String>,
    pub regex: Option<String>,
    pub language: Option<String>,
    pub path_glob: Option<String>,
    pub window: Window,
    pub context: usize,
}

/// Чем искать: `(pattern, regex)`, заполнено одно из двух. Порядок: `pattern`, `regex`,
/// `query` (второе имя для `regex`); пустая строка уступает заполненному ключу.
pub fn criterion(args: &Args) -> (Option<String>, Option<String>) {
    let pattern = args.maybe("pattern");
    if args.first_filled(&["pattern"]).is_some() {
        return (pattern, None);
    }
    let filled = args.first_filled(&["regex", "query"]);
    if filled.is_some() || pattern.is_none() {
        return (None, filled.or(args.first(&["regex", "query"])));
    }
    (pattern, None)
}

impl BodyQuery {
    /// В оригинале у запроса с этими условиями свой путь и предел размера.
    fn extended(&self) -> bool {
        self.path_glob.is_some() || self.context > 0 || self.window.offset > 0
    }
}

/// Тело функции или класса, прошедшее отбор.
struct Hit<'a> {
    path: &'a str,
    name: &'a str,
    kind: &'static str,
    /// Номер среди функций или классов файла.
    item: usize,
    line_start: usize,
    line_end: usize,
    body: &'a str,
}

/// Функции и классы, в которых может быть совпадение.
struct Likely {
    functions: Vec<Ref>,
    classes: Vec<Ref>,
}

/// Записи файла.
fn of_file(places: &[Ref], file: usize) -> &[Ref] {
    let start = places.partition_point(|at| at.file < file);
    let end = places.partition_point(|at| at.file <= file);
    &places[start..end]
}

fn has_item(places: &[Ref], item: usize) -> bool {
    places.binary_search_by(|at| at.item.cmp(&item)).is_ok()
}

impl Likely {
    /// `None` — совпадение может быть где угодно.
    fn of(index: &Index, regex: &str) -> Option<Likely> {
        let pieces = Pieces::of(&needed(regex, true, false))?;
        Some(Likely {
            functions: index.refs_with(Texts::Functions, &pieces)?,
            classes: index.refs_with(Texts::Classes, &pieces)?,
        })
    }

    fn has_file(&self, file: usize) -> bool {
        !of_file(&self.functions, file).is_empty() || !of_file(&self.classes, file).is_empty()
    }

    fn has(&self, file: usize, hit: &Hit<'_>) -> bool {
        let places = if hit.kind == FUNCTION {
            &self.functions
        } else {
            &self.classes
        };
        has_item(of_file(places, file), hit.item)
    }
}

const FUNCTION: &str = "function";

/// Функции и классы файла по номеру строки, при равном — по виду, имени и концу.
fn bodies<'a>(index: &Index, path: &'a str, rows: &'a Rows, content: &'a str) -> Vec<Hit<'a>> {
    let mut out = Vec::new();
    for (item, row) in rows.functions.iter().enumerate() {
        out.push(Hit {
            path,
            name: row.name.as_str(),
            kind: FUNCTION,
            item,
            line_start: row.line_start,
            line_end: row.line_end,
            body: index.body_in(&row.body, content),
        });
    }
    for (item, row) in rows.classes.iter().enumerate() {
        out.push(Hit {
            path,
            name: row.name.as_str(),
            kind: "class",
            item,
            line_start: row.line_start,
            line_end: row.line_end,
            body: index.body_in(&row.body, content),
        });
    }
    out.sort_by(|a, b| place_order(a, b));
    out
}

fn place_order(a: &Hit<'_>, b: &Hit<'_>) -> std::cmp::Ordering {
    a.line_start
        .cmp(&b.line_start)
        .then(a.kind.cmp(b.kind))
        .then(a.name.as_bytes().cmp(b.name.as_bytes()))
        .then(a.line_end.cmp(&b.line_end))
}

fn has_bodies(entry: &FileInfo) -> bool {
    entry.functions > 0 || entry.classes > 0
}

/// Чем отбираются строки внутри тела: выражением или подстрокой в нижнем регистре.
struct LineTest {
    searcher: Option<Searcher>,
    lowered: String,
}

impl LineTest {
    fn is_match(&mut self, line: &str) -> bool {
        match &mut self.searcher {
            Some(searcher) => searcher.is_match(line),
            None => line.to_lowercase().contains(self.lowered.as_str()),
        }
    }
}

/// Строка тела, с которой начинается совпадение через перевод строки: ни одна строка в
/// отдельности ему не подходит. Совпадение из одних пробелов места не называет.
fn crossing_line(body: &str, found: Option<(usize, usize)>) -> Option<usize> {
    let (from, to) = found?;
    let text = body.get(from..to)?;
    let rest = text.trim_start();
    if rest.is_empty() {
        return None;
    }
    let start = to - rest.len();
    Some(body.get(..start)?.matches('\n').count())
}

/// Строка-адрес: `имя (вид) Lначало-конец: строки (+ещё)`, потом контекст. `whole` —
/// выражение отбора: им ищется место, когда совпадение занимает несколько строк.
fn describe(
    hit: &Hit<'_>,
    test: &mut LineTest,
    whole: &mut Searcher,
    context: usize,
) -> (Vec<String>, usize) {
    let mut lines: Vec<&str> = Vec::new();
    let mut matched = Vec::new();
    for (at, line) in hit.body.lines().enumerate() {
        lines.push(line);
        if test.is_match(line) {
            matched.push(at);
        }
    }
    if matched.is_empty() {
        let plain = hit.body.replace("\r\n", "\n");
        if let Some(at) = crossing_line(plain.as_str(), whole.find_at(plain.as_str(), 0)) {
            matched.push(at);
        }
    }
    let mut shown = Vec::new();
    for at in matched.iter().take(LINES_SHOWN) {
        shown.push((hit.line_start + at).to_string());
    }
    let mut size = hit.path.len() + hit.name.len() + hit.kind.len() + shown.len() * 8;
    let mut text = format!(
        "{} ({}) L{}-{}: {}",
        hit.name,
        hit.kind,
        hit.line_start,
        hit.line_end,
        shown.join(",")
    );
    if matched.len() > LINES_SHOWN {
        text.push_str(format!(" (+{})", matched.len() - LINES_SHOWN).as_str());
    }
    let mut out = vec![text];
    if context > 0 {
        let mut next = 0;
        for at in matched.iter().take(LINES_SHOWN) {
            let to = at
                .saturating_add(context)
                .saturating_add(1)
                .min(lines.len());
            let mut near = at.saturating_sub(context).max(next);
            while near < to {
                size += lines[near].len();
                out.push(format!("{}: {}", hit.line_start + near, lines[near]));
                near += 1;
            }
            next = next.max(to);
        }
    }
    (out, size)
}

/// Ошибка выражения. Пока есть тела для отбора, её сообщает сам отбор. Причина названа всегда,
/// у оригинала — только в первом случае.
fn bad_regex(query: &BodyQuery, searched: bool, message: &str) -> Json {
    let message = if searched {
        message.to_string()
    } else if query.extended() {
        format!("grep_body_with_options: невалидный regex: {message}")
    } else {
        format!("grep_body: невалидный regex: {message}")
    };
    failed("grep_body", message.as_str())
}

/// Находки по файлам: путь и строки ответа.
struct Found {
    files: Vec<(String, Json)>,
    shown: usize,
    truncated: bool,
}

fn scan(
    index: &Index,
    query: &BodyQuery,
    picks: &[usize],
    want: usize,
    scope: &mut Scope,
) -> Result<Found, Json> {
    let mut out = Found {
        files: Vec::new(),
        shown: 0,
        truncated: false,
    };
    let pattern = match &query.pattern {
        Some(pattern) => format!("(?i){}", ci_match::escape(pattern.as_str())),
        None => query.regex.clone().unwrap_or_default(),
    };
    // Отбор по языку SQLite делает до выражения, по одному пути — после него.
    let mut searched = false;
    for at in picks {
        searched = searched || has_bodies(&index.files[*at]);
    }
    if query.language.is_none() {
        for entry in &index.files {
            searched = searched || has_bodies(entry);
        }
    }
    let filter = match Regex::with_options(pattern.as_str(), true, false) {
        Ok(regex) => regex,
        Err(message) => return Err(bad_regex(query, searched, message.as_str())),
    };
    let mut test = match (&query.pattern, &query.regex) {
        (Some(pattern), _) => LineTest {
            searcher: None,
            lowered: pattern.to_lowercase(),
        },
        (None, Some(regex)) => match Regex::new(regex.as_str()) {
            Ok(regex) => LineTest {
                searcher: Some(regex.searcher()),
                lowered: String::new(),
            },
            Err(message) => return Err(bad_regex(query, false, message.as_str())),
        },
        (None, None) => return Ok(out),
    };
    let mut likely: Option<Likely> = None;
    let mut read = 0;
    let mut searcher = filter.searcher();
    let mut skip = query.window.offset;
    let mut taken = 0;
    for at in picks {
        let entry = &index.files[*at];
        if !has_bodies(entry) {
            continue;
        }
        if let Some(likely) = &likely
            && !likely.has_file(*at)
        {
            continue;
        }
        if scope.is_late() {
            scope.usage.stopped = Some(Stop::Cancelled);
            break;
        }
        read += 1;
        if read == READ_FIRST {
            likely = Likely::of(index, pattern.as_str());
        }
        let records = index.rows(*at);
        let content = index.text(*at);
        let mut rows = Vec::new();
        for hit in bodies(index, entry.path.as_str(), &records, content.as_str()) {
            if let Some(likely) = &likely
                && !likely.has(*at, &hit)
            {
                continue;
            }
            let matched = if hit.body.contains('\r') {
                searcher.is_match(hit.body.replace("\r\n", "\n").as_str())
            } else {
                searcher.is_match(hit.body)
            };
            if !matched {
                continue;
            }
            if skip > 0 {
                skip -= 1;
                continue;
            }
            if out.shown >= want {
                out.truncated = true;
                break;
            }
            let (lines, size) = describe(&hit, &mut test, &mut searcher, query.context);
            taken += size;
            if query.extended() && taken > RESPONSE_CAP {
                out.truncated = true;
                break;
            }
            out.shown += 1;
            for line in lines {
                rows.push(Json::String(line));
            }
        }
        if !rows.is_empty() {
            out.files.push((entry.path.clone(), Json::Array(rows)));
        }
        if out.truncated {
            break;
        }
    }
    Ok(out)
}

pub fn grep_body(source: &Source, query: &BodyQuery, scope: &mut Scope) -> Json {
    let index = source.index;
    let want = query.window.limit.unwrap_or(DEFAULT_LIMIT);
    let filter = SqlGlob::of(query.path_glob.as_deref());
    let mut picks = Vec::new();
    for (at, entry) in index.files.iter().enumerate() {
        if language_fits(entry, query.language.as_deref()) && passes(&filter, entry.path.as_str()) {
            picks.push(at);
        }
    }
    let nothing = picks.is_empty() && (query.path_glob.is_some() || query.language.is_some());
    let found = match scan(index, query, &picks, want, scope) {
        Ok(found) => found,
        Err(answer) => return answer,
    };
    let mut paths = Vec::new();
    for (path, _) in &found.files {
        paths.push(path.clone());
    }
    let mut result = Vec::new();
    set(&mut result, "files", Json::Object(found.files));
    set(&mut result, "shown", count(found.shown));
    set(&mut result, "limit", count(want));
    set(&mut result, "truncated", Json::Bool(found.truncated));
    PageInfo::open(query.window.offset, found.shown, found.truncated)
        .oversize(want > 0)
        .put(&mut result);
    Notes::of(index, &paths).apply(&mut result);
    let mut extra = Vec::new();
    if found.shown == 0 {
        let mut hint = if index.files.is_empty() {
            hints::HINT_EMPTY_INDEX.to_string()
        } else if nothing {
            filter_hint("в индексе")
        } else if source.is_bsl() {
            hints::HINT_GREP_BODY_EMPTY_BSL.to_string()
        } else {
            hints::HINT_GREP_BODY_EMPTY.to_string()
        };
        let is_composite = match &query.pattern {
            Some(pattern) => pattern.contains('.'),
            None => false,
        };
        if is_composite && !nothing && !index.files.is_empty() {
            hint.push_str(hints::HINT_COMPOSITE_NAME);
        }
        set(&mut extra, "hint", Json::String(hint));
    } else {
        let wanted = query.pattern.as_ref().or(query.regex.as_ref());
        if let Some(wanted) = wanted {
            add_binding_hint(&mut extra, source, wanted.as_str(), found.shown);
        }
    }
    wrap(Json::Object(result), extra)
}
