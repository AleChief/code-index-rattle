//! Построение, сохранение и обновление индекса.
//!
//! Состав индекса задают правила оригинала (`kinds`, `walk`, `config`), настройки
//! папки берутся из `.code-index/config.json`.

pub mod clock;
pub mod config;
pub mod decode;
pub mod file_list;
pub mod kinds;
mod leftovers;
mod repo_language;
mod store;
pub mod walk;
pub mod xml_1c;

pub use ci_base::segment::FORMAT_VERSION;
pub use leftovers::remove_leftovers;
pub use repo_language::detect_language;
use store::Draft;
pub use store::{file_list_path, load, open, save, write_changes};

use ci_base::hash::sha256_hex;
use ci_base::index::{Category, FileEntry, Index};
use ci_base::info::FileInfo;
use ci_base::marks::Marks;
use ci_base::segment::{Segment, SegmentWriter};
use ci_base::types::{ParseResult, empty_parse_result, looks_binary};
use config::Settings;
use kinds::Kind;
use std::io;
use std::sync::Arc;
use walk::{Found, Walk};

#[derive(Debug, Clone)]
pub struct Options {
    /// Предел размера файла с кодом, байт. Больше — `oversize`.
    pub max_code_file_size: u64,
    /// Glob-шаблоны исключений (`exclude_file_patterns`).
    pub exclude: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct RefreshStats {
    pub added: usize,
    pub changed: usize,
    pub removed: usize,
    pub unchanged: usize,
}

/// То, что не удалось прочитать. Индексацию не останавливает.
#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    pub path: String,
    pub message: String,
}

pub fn default_options() -> Options {
    Options {
        max_code_file_size: config::DEFAULT_MAX_CODE_SIZE,
        exclude: Vec::new(),
    }
}

pub fn build_index(root: &str, options: &Options) -> io::Result<Index> {
    let (index, _) = build_with_problems(root, options)?;
    Ok(index)
}

/// Как `build_index`, но вместе со списком непрочитанного.
pub fn build_with_problems(root: &str, options: &Options) -> io::Result<(Index, Vec<Problem>)> {
    let root = absolute(root);
    let mut writer = SegmentWriter::to_memory()?;
    let problems = build_each(root.as_str(), options, &mut writer)?;
    let segment = Segment::from_memory(writer.finish(root.as_str())?.1)?;
    Ok((Index::new(root, Arc::new(segment), None, &[]), problems))
}

/// Строит индекс сразу в файле `file` и открывает его: в памяти индекс целиком не бывает.
/// Обрыв и ошибка оставляют прежний файл.
pub fn build_into(root: &str, options: &Options, file: &str) -> io::Result<(Index, Vec<Problem>)> {
    let root = absolute(root);
    let named = |error: io::Error| io::Error::new(error.kind(), format!("{file}: {error}"));
    let mut draft = Draft::create(file).map_err(named)?;
    let problems = match build_each(root.as_str(), options, &mut draft.writer) {
        Ok(problems) => problems,
        Err(error) => {
            draft.abandon();
            return Err(error);
        }
    };
    let segment = draft.publish(root.as_str()).map_err(named)?;
    store::save_list(&segment, file);
    Ok((Index::new(root, Arc::new(segment), None, &[]), problems))
}

/// Разбирает файлы папки по порядку путей и пишет их в индекс.
fn build_each(
    root: &str,
    options: &Options,
    writer: &mut SegmentWriter,
) -> io::Result<Vec<Problem>> {
    let mut problems = Vec::new();
    let settings = config::load(root, options, &mut problems)?;
    let found = walk::walk(root, &settings)?;
    for place in found.unreadable {
        problems.push(place);
    }
    for file in &found.files {
        match read(file) {
            Reading::Text(source) => {
                if let Some(entry) = entry_of(file, source, &settings) {
                    writer.add(&entry)?;
                }
            }
            Reading::Nothing => {}
            Reading::Failed(message) => problems.push(Problem {
                path: file.path.clone(),
                message,
            }),
        }
    }
    Ok(problems)
}

/// Сколько текстов папки не индексируется из-за размера. Для этого папка обходится ещё раз.
pub fn count_big_texts(root: &str, options: &Options) -> io::Result<usize> {
    let root = absolute(root);
    let settings = config::load(root.as_str(), options, &mut Vec::new())?;
    Ok(walk::walk(root.as_str(), &settings)?.too_big)
}

/// Чем папка отличается от индекса.
#[derive(Debug, Clone, Default)]
pub struct Changes {
    /// Новые и изменившиеся файлы и те, у которых сменились только размер и время,
    /// по возрастанию пути.
    pub files: Vec<FileEntry>,
    /// Прочитанные ещё раз и не изменившиеся: номер файла и новое время чтения.
    pub confirmed: Vec<(usize, String)>,
    /// По возрастанию.
    pub removed: Vec<String>,
    pub stats: RefreshStats,
    pub problems: Vec<Problem>,
}

/// Индекс в памяти с учётом изменений папки.
pub fn refresh(mut index: Index, options: &Options) -> io::Result<(Index, RefreshStats)> {
    let changes = find_changes(&index, options)?;
    for (file, read_at) in &changes.confirmed {
        index.confirm(*file, read_at.as_str());
    }
    if changes.files.is_empty() && changes.removed.is_empty() {
        return Ok((index, changes.stats));
    }
    let layer = index.changes(changes.files, &changes.removed)?;
    let index = index.with_changes(layer.build("")?, &layer.removed);
    Ok((index, changes.stats))
}

/// Перечитывает только файлы, у которых изменились размер, mtime или хеш. То, что сейчас
/// недоступно, остаётся в индексе прежним: недоступное — не удалённое.
pub fn find_changes(index: &Index, options: &Options) -> io::Result<Changes> {
    let settings = config::load(index.root.as_str(), options, &mut Vec::new())?;
    let found = walk::walk(index.root.as_str(), &settings)?;
    changes_in(index, options, found)
}

/// То же для уже обойдённой папки.
pub fn changes_in(index: &Index, options: &Options, found: Walk) -> io::Result<Changes> {
    let mut problems = Vec::new();
    let settings = config::load(index.root.as_str(), options, &mut problems)?;
    let mut out = changes_with(index, &settings, found);
    problems.append(&mut out.problems);
    out.problems = problems;
    Ok(out)
}

/// То же с настройками, которые уже прочитаны: `config.json` мог с тех пор испортиться.
pub fn changes_with(index: &Index, settings: &Settings, found: Walk) -> Changes {
    let mut out = Changes::default();
    let mut is_met = vec![false; index.files.len()];
    for file in &found.files {
        let known = index.find(file.path.as_str());
        if let Some(at) = known {
            if is_untouched(&index.files[at], file, settings) {
                is_met[at] = true;
                out.stats.unchanged += 1;
                continue;
            }
        }
        // С обхода могло пройти время, а размер и время нужны от того, что сейчас прочитано.
        let file = &file.again();
        match read(file) {
            Reading::Text(source) => {
                if let Some(at) = known {
                    let info = &index.files[at];
                    if is_same(info, file, &source, settings) {
                        is_met[at] = true;
                        out.stats.unchanged += 1;
                        if info.size == file.size as i64 && info.mtime == file.mtime {
                            out.confirmed.push((at, source.read_at));
                            continue;
                        }
                        if let Some(entry) = entry_of(file, source, settings) {
                            out.files.push(entry);
                        }
                        continue;
                    }
                }
                if let Some(entry) = entry_of(file, source, settings) {
                    match known {
                        Some(at) => {
                            is_met[at] = true;
                            out.stats.changed += 1;
                        }
                        None => out.stats.added += 1,
                    }
                    out.files.push(entry);
                }
            }
            Reading::Nothing => {}
            Reading::Failed(message) => {
                if let Some(at) = known {
                    is_met[at] = true;
                    out.stats.unchanged += 1;
                }
                out.problems.push(Problem {
                    path: file.path.clone(),
                    message,
                });
            }
        }
    }
    let mut at = 0;
    while at < is_met.len() {
        let path = index.files[at].path.as_str();
        if !is_met[at] {
            if walk::is_under(path, &found.unreadable) {
                out.stats.unchanged += 1;
            } else {
                out.stats.removed += 1;
                out.removed.push(path.to_string());
            }
        }
        at += 1;
    }
    for place in found.unreadable {
        out.problems.push(place);
    }
    out
}

fn absolute(root: &str) -> String {
    if let Ok(path) = std::fs::canonicalize(root) {
        if let Some(text) = path.to_str() {
            return text.to_string();
        }
    }
    root.to_string()
}

struct Source {
    text: String,
    hash: String,
    /// Время до начала чтения: правка в ту же секунду видна по `is_untouched`.
    read_at: String,
}

enum Reading {
    Text(Source),
    /// Двоичный или исчез — в индексе такому файлу делать нечего.
    Nothing,
    Failed(String),
}

fn read(file: &Found) -> Reading {
    let read_at = clock::now();
    // С обхода могли пройти минуты. Чтение канала, который появился на месте файла, ждало бы
    // вечно, а по ссылке обход и сам не пошёл бы.
    match std::fs::symlink_metadata(&file.full) {
        Ok(meta) if !meta.is_file() => return Reading::Nothing,
        _ => {}
    }
    let bytes = match std::fs::read(&file.full) {
        Ok(bytes) => bytes,
        Err(error) if walk::is_gone(&error) => return Reading::Nothing,
        Err(error) => return Reading::Failed(error.to_string()),
    };
    let hash = sha256_hex(&bytes);
    match decode::text_in(file.path.as_str(), bytes) {
        Some(text) => Reading::Text(Source {
            text,
            hash,
            read_at,
        }),
        None => Reading::Nothing,
    }
}

/// Время в индексе — целые секунды, а у FAT — чётные. Файлу, изменённому прямо
/// перед чтением, верить нельзя: следующая правка могла не сдвинуть его время.
const RACY_SECONDS: i64 = 2;

/// Можно ли оставить запись, не читая файл.
fn is_untouched(entry: &FileInfo, file: &Found, settings: &Settings) -> bool {
    if file.must_read || entry.size != file.size as i64 || entry.mtime != file.mtime {
        return false;
    }
    match clock::parse(entry.indexed_at.as_str()) {
        Some(read_at) if file.mtime < read_at - RACY_SECONDS => {}
        _ => return false,
    }
    let limit = settings.max_code_size;
    // Длину текста у `oversize` индекс не хранит; из байтов файла текста выходит
    // не меньше половины (UTF-16).
    let fits_as_before = if entry.oversize {
        file.size / 2 > limit.saturating_add(1)
    } else {
        entry.category == Category::Text || entry.text_len as u64 <= limit
    };
    fits_as_before && has_kind(entry, file, settings)
}

/// Остался ли у файла прежний язык: он зависит и от настроек, и от соседей (`.h`). Каким
/// парсером разобран `.h`, индекс не помнит: если язык прежний, то и разбор, как у оригинала,
/// остаётся прежним до правки файла.
fn has_kind(entry: &FileInfo, file: &Found, settings: &Settings) -> bool {
    match file.kind {
        Kind::Code(language) => {
            entry.language == language
                && kinds::parser_for(file.path.as_str(), &settings.languages).is_some()
        }
        Kind::Text => entry.language == "text" || entry.language == "xml_1c",
        Kind::Binary => false,
    }
}

/// Прочитанный файл дал бы ту же запись.
fn is_same(entry: &FileInfo, file: &Found, source: &Source, settings: &Settings) -> bool {
    let oversize =
        entry.category == Category::Code && source.text.len() as u64 > settings.max_code_size;
    entry.content_hash == source.hash
        && entry.oversize == oversize
        && has_kind(entry, file, settings)
}

fn parse(language: &str, source: &str, path: &str) -> ParseResult {
    if looks_binary(source.as_bytes()) {
        return empty_parse_result(source);
    }
    if let Some(result) = ci_lang_a::parse(language, source, path) {
        return result;
    }
    if let Some(result) = ci_lang_b::parse(language, source, path) {
        return result;
    }
    match ci_lang_c::parse(language, source, path) {
        Some(result) => result,
        None => empty_parse_result(source),
    }
}

/// `None` — язык файла выключен настройкой `languages`.
fn entry_of(file: &Found, source: Source, settings: &Settings) -> Option<FileEntry> {
    let path = file.path.as_str();
    let text = source.text;
    let mut language = "text";
    let mut category = Category::Text;
    let mut parsed = None;
    if let Kind::Code(name) = file.kind {
        let parser = kinds::parser_for(path, &settings.languages)?;
        language = name;
        category = Category::Code;
        parsed = Some(parse(parser, text.as_str(), path));
    } else if kinds::is_xml(path) {
        parsed = xml_1c::parse(text.as_str());
        if parsed.is_some() {
            language = "xml_1c";
            category = Category::Code;
        }
    }
    let oversize = category == Category::Code && text.len() as u64 > settings.max_code_size;
    // Построчный поиск у оригинала берёт текст из отдельной таблицы без предела размера,
    // поэтому у языков с двойной индексацией текст хранится и сверх предела.
    let also_text = kinds::is_dual_indexed(language);
    Some(FileEntry {
        path: path.to_string(),
        language: language.to_string(),
        category,
        also_text,
        content_hash: source.hash,
        size: file.size as i64,
        mtime: file.mtime,
        indexed_at: source.read_at,
        lines_total: text.lines().count(),
        oversize,
        marks: Marks::of(text.as_str(), language),
        parsed: match parsed {
            Some(parsed) => parsed,
            None => empty_parse_result(text.as_str()),
        },
        content: if oversize && !also_text {
            String::new()
        } else {
            text
        },
    })
}
