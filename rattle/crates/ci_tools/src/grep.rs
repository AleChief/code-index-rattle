//! Построчный поиск по содержимому файлов: `grep_code` и `grep_text`.

use crate::derived::Notes;
use crate::files::{in_code, without_mark};
use crate::hints;
use crate::json::{count, failed, object, set, wrap};
use crate::page::{PageInfo, Window};
use crate::paths::{SqlGlob, passes};
use crate::scope::{Budget, Scope, Stop, Usage, is_past};
use crate::source::{Source, add_binding_hint};
use crate::store::language_fits;
use ci_base::index::{self, Index};
use ci_base::info::{FileInfo, MARK};
use ci_json::Json;
use ci_match::{Regex, needed};
use ci_words::pieces::Pieces;
use std::time::Instant;

/// Предел текста совпадений в одном ответе.
pub const RESPONSE_CAP: usize = 1024 * 1024;
/// Находок без отбора по пути и языку.
const DEFAULT_LIMIT: usize = 30;
/// Находок `grep_text` с отбором.
const FILTERED_LIMIT: usize = 100;
/// Порция файлов: первая и наибольшая; байтов в ней не больше `BATCH_BYTES`.
const BATCH_FIRST: usize = 64;
const BATCH_MAX: usize = 4096;
const BATCH_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Code,
    Text,
}

impl Category {
    fn as_str(self) -> &'static str {
        match self {
            Category::Code => "code",
            Category::Text => "text",
        }
    }

    fn tool(self) -> &'static str {
        match self {
            Category::Code => "grep_code",
            Category::Text => "grep_text",
        }
    }

    fn other(self) -> Category {
        match self {
            Category::Code => Category::Text,
            Category::Text => Category::Code,
        }
    }

    fn holds(self, entry: &FileInfo) -> bool {
        match self {
            Category::Code => in_code(entry),
            Category::Text => entry.is_text(),
        }
    }
}

/// Условия поиска. `regex` уже собран из `regex`, `query` или `pattern`.
#[derive(Debug, Clone, Default)]
pub struct GrepQuery {
    pub regex: String,
    pub path_glob: Option<String>,
    pub language: Option<String>,
    pub window: Window,
    pub context: usize,
    /// Подсказка пустого ответа вместо обычной (поиск шёл по `pattern=`).
    pub empty_hint: Option<String>,
}

/// Совпавшие строки одного файла вместе с контекстом: номер и текст.
struct FileLines {
    path: String,
    lines: Vec<(usize, String)>,
}

/// Итог одного прохода.
struct Found {
    files: Vec<FileLines>,
    shown: usize,
    usage: Usage,
    /// Номера просмотренных файлов.
    seen: Vec<usize>,
    across: Across,
}

/// Файлы, где выражение совпадает только через перевод строки: поиск построчный и таких
/// мест не показывает.
#[derive(Default)]
struct Across {
    total: usize,
    /// Первые из них.
    paths: Vec<String>,
}

/// Столько файлов называет подсказка.
const ACROSS_SHOWN: usize = 3;

impl Across {
    fn check(&mut self, regex: &Regex, content: &str, path: &str) {
        let Some((from, to)) = regex.find_at(content, 0) else {
            return;
        };
        // Одни переводы строк и пустое совпадение о коде ничего не говорят.
        match content.get(from..to) {
            Some(text) if text.contains('\n') && !text.trim().is_empty() => {}
            _ => return,
        }
        self.total += 1;
        if self.paths.len() < ACROSS_SHOWN {
            self.paths.push(path.to_string());
        }
    }

    fn hint(&self, category: Category) -> Option<String> {
        if self.total == 0 {
            return None;
        }
        let more = if self.total > self.paths.len() {
            " и других"
        } else {
            ""
        };
        let body = match category {
            Category::Code => " либо тело функции целиком через grep_body(regex=…)",
            Category::Text => "",
        };
        Some(format!(
            "Выражение совпадает через перевод строки, файлов: {} ({}{more}), а поиск идёт по одной строке. \
             Ищите часть, которая помещается в строку,{body}.",
            self.total,
            self.paths.join(", ")
        ))
    }
}

/// Проход по файлам категории в порядке путей.
struct Pass<'a> {
    index: &'a Index,
    category: Category,
    filter: Option<SqlGlob>,
    language: Option<&'a str>,
    limit: usize,
    /// Совпадения прежних страниц: не отдаются и предел не тратят.
    skip: usize,
    context: usize,
    response_bytes: usize,
    budget: Budget,
    deadline: Option<Instant>,
}

/// Файлы, где есть слова, без которых выражение не совпадёт; `None` — любые. На счёт
/// просмотренных файлов отбор не влияет.
fn likely(index: &Index, category: Category, regex: &str) -> Option<Vec<bool>> {
    let pieces = Pieces::of(&needed(regex, true, false))?;
    let kind = match category {
        Category::Code => index::Category::Code,
        Category::Text => index::Category::Text,
    };
    index.files_with(kind, &pieces)
}

impl Pass<'_> {
    fn takes(&self, entry: &FileInfo) -> bool {
        self.category.holds(entry)
            && language_fits(entry, self.language)
            && passes(&self.filter, entry.path.as_str())
    }

    /// Читает следующую порцию файлов, начиная с `at`, и учитывает расход.
    fn batch(
        &self,
        at: &mut usize,
        cap: usize,
        found: &mut Found,
        stop: &mut Option<Stop>,
    ) -> Vec<usize> {
        let mut out = Vec::new();
        let mut bytes = 0;
        while out.len() < cap && bytes < BATCH_BYTES && *at < self.index.files.len() {
            let entry = &self.index.files[*at];
            if !self.takes(entry) {
                *at += 1;
                continue;
            }
            let usage = &mut found.usage;
            let left = self.budget.bytes.saturating_sub(usage.bytes);
            if usage.files >= self.budget.files {
                *stop = Some(Stop::Files);
                break;
            }
            if found.shown >= self.limit {
                *stop = Some(Stop::Matches);
                break;
            }
            found.seen.push(*at);
            if left == 0 {
                *stop = Some(Stop::UncompressedBytes);
                break;
            }
            usage.files += 1;
            *at += 1;
            // Предел размера — у хранилища кода; текстовая копия файла не урезается.
            if entry.oversize && self.category == Category::Code {
                usage.oversize += 1;
                continue;
            }
            let size = entry.text_len;
            usage.bytes += size.min(left);
            if size >= left {
                *stop = Some(Stop::UncompressedBytes);
                break;
            }
            bytes += size;
            if entry.has_mark {
                bytes -= MARK.len_utf8();
            }
            out.push(*at - 1);
        }
        out
    }

    fn run(&self, regex: &Regex) -> Found {
        let mut found = Found {
            files: Vec::new(),
            shown: 0,
            usage: Usage::default(),
            seen: Vec::new(),
            across: Across::default(),
        };
        let mut searcher = regex.searcher();
        let mut at = 0;
        let mut cap = BATCH_FIRST;
        let mut taken = 0;
        let mut skip = self.skip;
        let mut likely_files: Option<Vec<bool>> = None;
        while at < self.index.files.len() && found.usage.stopped.is_none() {
            let mut stop = None;
            for file in self.batch(&mut at, cap, &mut found, &mut stop) {
                if let Some(likely) = &likely_files
                    && !likely[file]
                {
                    continue;
                }
                if is_past(self.deadline) {
                    found.usage.stopped = Some(Stop::Cancelled);
                    break;
                }
                let entry = &self.index.files[file];
                // Перевод строки `\r\n` мешал бы `$`: он совпадает перед `\n`.
                let text = self.index.text(file);
                let content = without_mark(text.as_str());
                let plain;
                let joined = if content.contains('\r') {
                    plain = content.replace("\r\n", "\n");
                    plain.as_str()
                } else {
                    content
                };
                if !searcher.is_match(joined) {
                    continue;
                }
                let mut lines: Vec<&str> = Vec::new();
                for line in content.lines() {
                    lines.push(line);
                }
                let mut hits = Vec::new();
                let mut is_in_line = false;
                for (number, line) in lines.iter().enumerate() {
                    if !searcher.is_match(line) {
                        continue;
                    }
                    is_in_line = true;
                    if skip > 0 {
                        skip -= 1;
                        continue;
                    }
                    let (from, to) = around(number, self.context, lines.len());
                    let mut size = entry.path.len() + line.len();
                    if self.context > 0 {
                        for near in &lines[from..to] {
                            size += near.len();
                        }
                    }
                    if size > self.response_bytes.saturating_sub(taken) {
                        found.usage.stopped = Some(Stop::ResponseBytes);
                        break;
                    }
                    taken += size;
                    hits.push(number);
                    found.shown += 1;
                    found.usage.matches += 1;
                    if found.shown >= self.limit {
                        found.usage.stopped = Some(Stop::Matches);
                        break;
                    }
                }
                if !is_in_line {
                    found.across.check(regex, joined, entry.path.as_str());
                }
                if !hits.is_empty() {
                    found.files.push(FileLines {
                        path: entry.path.clone(),
                        lines: with_context(&lines, &hits, self.context),
                    });
                }
                if found.usage.stopped.is_some() {
                    break;
                }
            }
            if found.usage.stopped.is_none() {
                found.usage.stopped = stop;
            }
            // Первая порция читается сразу: часто её хватает, а отбор тоже чего-то стоит.
            if cap == BATCH_FIRST && at < self.index.files.len() && found.usage.stopped.is_none() {
                likely_files = likely(self.index, self.category, regex.as_str());
            }
            cap = (cap * 2).min(BATCH_MAX);
        }
        found
    }
}

/// Строки вокруг `at`: начало и конец (не включая) в пределах файла.
fn around(at: usize, context: usize, total: usize) -> (usize, usize) {
    let from = at.saturating_sub(context);
    let to = at.saturating_add(context).saturating_add(1).min(total);
    (from, to)
}

/// Совпавшие строки и соседние с ними, каждая один раз, по порядку.
fn with_context(lines: &[&str], hits: &[usize], context: usize) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut next = 0;
    for hit in hits {
        let (from, to) = around(*hit, context, lines.len());
        let mut at = from.max(next);
        while at < to {
            out.push((at + 1, lines[at].to_string()));
            at += 1;
        }
        next = next.max(to);
    }
    out
}

fn lines_json(found: &Found) -> Json {
    let mut files = Vec::new();
    for file in &found.files {
        let mut lines = Vec::new();
        for (number, text) in &file.lines {
            lines.push(Json::String(format!("{number}: {text}")));
        }
        files.push((file.path.clone(), Json::Array(lines)));
    }
    Json::Object(files)
}

/// Подсказка об отборе, который не взял ни одного файла.
pub fn filter_hint(place: &str) -> String {
    format!(
        "Фильтры path_glob/language не отобрали файлов {place}. \
         Пути считаются от корня индекса. Проверьте их через list_files и используйте * или ** как wildcard; % обозначает буквальный знак."
    )
}

/// Находки другой категории: ноль в своей не значит ноль в индексе.
struct Probe {
    category: Category,
    matched: usize,
    complete: bool,
    usage: Usage,
}

fn probe_other(
    index: &Index,
    category: Category,
    regex: &Regex,
    query: &GrepQuery,
    scope: &mut Scope,
) -> Option<Probe> {
    let wanted = Budget::other_category();
    let other = category.other();
    let pass = Pass {
        index,
        category: other,
        filter: SqlGlob::of(query.path_glob.as_deref()),
        language: query.language.as_deref(),
        limit: wanted.matches,
        skip: 0,
        context: 0,
        response_bytes: wanted.bytes,
        budget: scope.remaining(wanted),
        deadline: scope.deadline,
    };
    let found = pass.run(regex);
    scope.record(&found.usage, &found.seen);
    let complete = found.usage.complete();
    if found.shown == 0 && complete {
        return None;
    }
    Some(Probe {
        category: other,
        matched: found.shown,
        complete,
        usage: found.usage,
    })
}

impl Probe {
    fn to_json(&self) -> Json {
        object(vec![
            ("category", Json::text(self.category.as_str())),
            ("tool", Json::text(self.category.tool())),
            ("matched", count(self.matched)),
            ("lower_bound_only", Json::Bool(!self.complete)),
            ("complete", Json::Bool(self.complete)),
            ("stop_reason", self.usage.reason()),
            ("truncated", Json::Bool(self.usage.stopped.is_some())),
            ("files_unreadable", count(0)),
            ("files_oversize", count(self.usage.oversize)),
        ])
    }

    fn hint(&self) -> String {
        let tool = self.category.tool();
        let matched = self.matched;
        let reason = match self.usage.stopped {
            Some(stop) => stop.as_str(),
            None => "budget",
        };
        if matched == 0 {
            format!(
                "В противоположной категории тоже пусто, но проход по ней остановлен досрочно ({reason}) — эта \
                 область проверена НЕ ДО КОНЦА, и ноль здесь не означает отсутствия совпадений. Сузьте \
                 path_glob/language и повторите вызов с {tool}."
            )
        } else if self.complete {
            format!(
                "В текущей категории совпадений нет, но в ДРУГОЙ категории их {matched} — тот же шаблон ищется \
                 инструментом {tool} (те же regex/path_glob/language). Подробности — в поле other_category."
            )
        } else {
            format!(
                "В текущей категории совпадений нет; в ДРУГОЙ категории найдено не меньше {matched} (проход \
                 остановлен: {reason}), то есть это НИЖНЯЯ ГРАНИЦА. Повторите вызов с {tool}."
            )
        }
    }
}

/// Подсказка пустого ответа своей категории.
fn base_hint(source: &Source, category: Category, query: &GrepQuery, oversize: usize) -> String {
    if category == Category::Text {
        return hints::HINT_GREP_TEXT_EMPTY.to_string();
    }
    let base = match &query.empty_hint {
        Some(hint) => hint.as_str(),
        None if source.is_bsl() => hints::HINT_GREP_CODE_EMPTY_BSL,
        None => hints::HINT_GREP_CODE_EMPTY,
    };
    // О размере файлов — только когда они в области поиска действительно пропущены.
    if oversize == 0 {
        return base.to_string();
    }
    format!(
        "{base} Пропущено по размеру (содержимого в индексе нет): {oversize}. \
         Такие файлы читаются через get_function/grep_body."
    )
}

/// Поля рядом с пустым ответом: подсказка и находки другой категории.
fn empty_extra(
    source: &Source,
    category: Category,
    regex: &Regex,
    query: &GrepQuery,
    found: &Found,
    scope: &mut Scope,
) -> Vec<(String, Json)> {
    let usage = &found.usage;
    let index = source.index;
    let mut out = Vec::new();
    if index.files.is_empty() {
        set(&mut out, "hint", Json::text(hints::HINT_EMPTY_INDEX));
        return out;
    }
    let mut hint = base_hint(source, category, query, usage.oversize);
    if let Some(across) = found.across.hint(category) {
        hint = format!("{across} {hint}");
    }
    if let Some(probe) = probe_other(index, category, regex, query, scope) {
        hint = format!("{hint} {}", probe.hint());
        set(&mut out, "other_category", probe.to_json());
    }
    if query.path_glob.is_some() && usage.files == 0 && usage.complete() {
        let filter = filter_hint(format!("категории {}", category.as_str()).as_str());
        // Искать было негде: совет по самому запросу здесь лишний.
        hint = filter;
    }
    set(&mut out, "hint", Json::String(hint));
    out
}

pub fn grep(source: &Source, category: Category, query: &GrepQuery, scope: &mut Scope) -> Json {
    let index = source.index;
    let regex = match Regex::with_options(query.regex.as_str(), true, false) {
        Ok(regex) => regex,
        Err(message) => {
            let message = format!("grep: невалидный regex: {message}");
            return failed(category.tool(), message.as_str());
        }
    };
    let filtered = query.path_glob.is_some() || query.language.is_some();
    let want = match query.window.limit {
        Some(limit) => limit,
        None if category == Category::Text && filtered => FILTERED_LIMIT,
        None => DEFAULT_LIMIT,
    };
    let pass = Pass {
        index,
        category,
        filter: SqlGlob::of(query.path_glob.as_deref()),
        language: query.language.as_deref(),
        limit: want.max(1),
        skip: query.window.offset,
        context: query.context,
        response_bytes: scope.response_bytes(RESPONSE_CAP),
        budget: scope.remaining(Budget::unlimited()),
        deadline: scope.deadline,
    };
    let found = pass.run(&regex);
    scope.record(&found.usage, &found.seen);
    let truncated = found.usage.stopped.is_some();
    let mut result = Vec::new();
    set(&mut result, "files", lines_json(&found));
    set(&mut result, "shown", count(found.shown));
    set(&mut result, "limit", count(want));
    set(&mut result, "truncated", Json::Bool(truncated));
    set(&mut result, "complete", Json::Bool(found.usage.complete()));
    set(&mut result, "search_usage", found.usage.to_json());
    // Поиск остановила находка больше предела ответа. В наборе репозиториев предел — лишь
    // доля общего, и одиночный вызов ту же находку отдаст.
    let is_oversize = found.usage.stopped == Some(Stop::ResponseBytes) && scope.limit.is_none();
    PageInfo::open(query.window.offset, found.shown, truncated)
        .oversize(is_oversize)
        .put(&mut result);
    let mut paths = Vec::new();
    for file in &found.files {
        paths.push(file.path.clone());
    }
    Notes::of(index, &paths).apply(&mut result);
    let mut extra = Vec::new();
    if found.shown == 0 {
        extra = empty_extra(source, category, &regex, query, &found, scope);
    } else if category == Category::Code {
        add_binding_hint(&mut extra, source, query.regex.as_str(), found.shown);
    }
    wrap(Json::Object(result), extra)
}

/// Подсказка пустого ответа, если `pattern=` похож на регулярное выражение.
pub fn literal_hint(pattern: &str) -> Option<String> {
    let mut found = Vec::new();
    for mark in ["|", "(", "[", "?", "\\", "^", "$", "+", "*", ".", "{", "}"] {
        if pattern.contains(mark) {
            found.push(format!("`{mark}`"));
        }
    }
    if found.is_empty() {
        return None;
    }
    Some(format!(
        "0 совпадений: поиск шёл по pattern= — это БУКВАЛЬНАЯ подстрока, \
         а в значении есть метасимволы regex ({}). Если задумана альтернатива, \
         нужен regex= (синтаксис crate regex).",
        found.join(", ")
    ))
}
