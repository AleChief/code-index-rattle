//! Сведения о репозитории, которых нет в самом индексе: язык, свежесть файла на
//! диске, причина, по которой файл не индексируется.

use crate::json::set;
use ci_base::index::Index;
use ci_base::info::FileInfo;
use ci_json::Json;
use std::io::{self, ErrorKind};
use std::path::Path;
use std::time::UNIX_EPOCH;

/// Файлов известных расширений для оценки языка больше не смотрим.
const SAMPLE: usize = 4000;

const VOTERS: [&str; 13] = [
    "python",
    "rust",
    "go",
    "java",
    "javascript",
    "typescript",
    "bsl",
    "php",
    "c",
    "cpp",
    "csharp",
    "ruby",
    "swift",
];

/// Расширения, которые индексируются как код или как текст.
const KNOWN_EXTENSIONS: [&str; 48] = [
    "py", "js", "jsx", "ts", "tsx", "java", "rs", "go", "bsl", "os", "php", "php5", "phtml", "c",
    "h", "cpp", "cxx", "cc", "hpp", "hxx", "hh", "cs", "rb", "swift", "html", "htm", "md", "txt",
    "rst", "json", "yaml", "yml", "toml", "xml", "css", "kt", "csv", "env", "ini", "cfg", "sql",
    "sh", "bat", "ps1", "mdo", "form", "rights", "dcs",
];

/// Есть ли файл в корне: на диске или в индексе.
fn at_root(index: &Index, name: &str) -> bool {
    index.find(name).is_some()
        || (!index.root.is_empty() && Path::new(index.root.as_str()).join(name).is_file())
}

/// Язык репозитория: сигнальный файл в корне, иначе преобладающее расширение.
pub fn language(index: &Index) -> Option<&'static str> {
    if at_root(index, "Configuration.xml") {
        return Some("bsl");
    }
    if at_root(index, "Cargo.toml") {
        return Some("rust");
    }
    if at_root(index, "pyproject.toml") || at_root(index, "setup.py") {
        return Some("python");
    }
    if at_root(index, "go.mod") {
        return Some("go");
    }
    if at_root(index, "pom.xml")
        || at_root(index, "build.gradle")
        || at_root(index, "build.gradle.kts")
    {
        return Some("java");
    }
    if at_root(index, "package.json") {
        return Some(if at_root(index, "tsconfig.json") {
            "typescript"
        } else {
            "javascript"
        });
    }
    by_majority(index)
}

/// Самый частый язык. Файлы `.h` не голосуют: они общие для C и C++.
fn by_majority(index: &Index) -> Option<&'static str> {
    let mut counts = [0usize; 13];
    let mut counted = 0;
    for entry in &index.files {
        if counted >= SAMPLE {
            break;
        }
        if entry.path.to_ascii_lowercase().ends_with(".h") {
            continue;
        }
        let mut at = 0;
        while at < VOTERS.len() {
            if VOTERS[at] == entry.language {
                counts[at] += 1;
                counted += 1;
            }
            at += 1;
        }
    }
    let mut best = 0;
    let mut at = 1;
    while at < VOTERS.len() {
        if counts[at] > counts[best] {
            best = at;
        }
        at += 1;
    }
    if counts[best] == 0 {
        None
    } else {
        Some(VOTERS[best])
    }
}

fn digits(text: &[u8], from: usize, to: usize) -> Option<u32> {
    let mut value = 0;
    let mut at = from;
    while at < to {
        let digit = *text.get(at)?;
        if !digit.is_ascii_digit() {
            return None;
        }
        value = value * 10 + (digit - b'0') as u32;
        at += 1;
    }
    Some(value)
}

fn is_utc_time(bytes: &[u8]) -> Option<bool> {
    let year = digits(bytes, 0, 4)?;
    let month = digits(bytes, 5, 7)?;
    let day = digits(bytes, 8, 10)?;
    let hour = digits(bytes, 11, 13)?;
    let minute = digits(bytes, 14, 16)?;
    let second = digits(bytes, 17, 19)?;
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return Some(false),
    };
    Some(day >= 1 && day <= days && hour < 24 && minute < 60 && second <= 60)
}

/// `ГГГГ-ММ-ДД ЧЧ:ММ:СС` из индекса — в вид с `T` и `Z`; другой текст не меняется.
pub fn indexed_at_utc(value: &str) -> String {
    let bytes = value.as_bytes();
    if bytes.len() == 19
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[10] == b' '
        && bytes[13] == b':'
        && bytes[16] == b':'
        && is_utc_time(bytes) == Some(true)
    {
        return format!("{}Z", value.replace(' ', "T"));
    }
    value.to_string()
}

/// Отстал ли индекс от файла на диске. `None` — сравнить не удалось.
fn is_stale(root: &Path, entry: &FileInfo) -> Option<bool> {
    let disk = match std::fs::metadata(root.join(entry.path.as_str())) {
        Ok(disk) => disk,
        Err(error) => {
            return if error.kind() == ErrorKind::NotFound {
                Some(true)
            } else {
                None
            };
        }
    };
    if !disk.is_file() {
        return Some(true);
    }
    if let Ok(size) = u64::try_from(entry.size) {
        if size != disk.len() {
            return Some(true);
        }
    }
    let modified = match disk.modified() {
        Ok(time) => time,
        Err(_) => return None,
    };
    match modified.duration_since(UNIX_EPOCH) {
        Ok(passed) => match i64::try_from(passed.as_secs()) {
            Ok(seconds) => Some(seconds != entry.mtime),
            Err(_) => None,
        },
        Err(_) => None,
    }
}

/// Дописывает в запись время индексации, `mtime` и признак `stale`.
pub fn add_freshness(target: &mut Vec<(String, Json)>, index: &Index, entry: &FileInfo) {
    let time = indexed_at_utc(entry.indexed_at.as_str());
    set(target, "indexed_at", Json::text(time.as_str()));
    set(target, "mtime", Json::Int(entry.mtime));
    if let Some(stale) = is_stale(Path::new(index.root.as_str()), entry) {
        set(target, "stale", Json::Bool(stale));
    }
}

/// Списки строк из `.code-index/config.json`, которые нужны инструментам.
#[derive(Debug, Default)]
struct OwnConfig {
    exclude_dirs: Vec<String>,
    extra_text_extensions: Vec<String>,
}

/// Список строк по ключу; отсутствие ключа — пустой список, иной тип — ошибка.
fn string_list(config: &Json, key: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    match config.get(key) {
        None => {}
        Some(Json::Array(items)) => {
            for item in items {
                out.push(item.as_str()?.to_string());
            }
        }
        Some(_) => return None,
    }
    Some(out)
}

/// Текст обычного файла. Чтение канала на его месте ждало бы вечно.
fn read_regular(path: &Path) -> io::Result<String> {
    if std::fs::metadata(path)?.is_file() {
        std::fs::read_to_string(path)
    } else {
        Err(io::Error::other("это не обычный файл"))
    }
}

/// Настройки репозитория с диска; любая ошибка — пустые списки.
fn own_config(root: &str) -> OwnConfig {
    if root.is_empty() {
        return OwnConfig::default();
    }
    let path = Path::new(root).join(".code-index").join("config.json");
    let text = match read_regular(&path) {
        Ok(text) => text,
        Err(_) => return OwnConfig::default(),
    };
    let body = match text.strip_prefix('\u{feff}') {
        Some(rest) => rest,
        None => text.as_str(),
    };
    let config = match Json::parse(body) {
        Ok(config) => config,
        Err(_) => return OwnConfig::default(),
    };
    let dirs = string_list(&config, "exclude_dirs");
    let extensions = string_list(&config, "extra_text_extensions");
    match (dirs, extensions) {
        (Some(exclude_dirs), Some(extra_text_extensions)) => OwnConfig {
            exclude_dirs,
            extra_text_extensions,
        },
        _ => OwnConfig::default(),
    }
}

/// Каталоги, которые репозиторий исключает сам.
pub fn own_exclude_dirs(root: &str) -> Vec<String> {
    own_config(root).exclude_dirs
}

fn is_indexed_extension(extension: &str, extra: &[String]) -> bool {
    let lower = extension.to_lowercase();
    KNOWN_EXTENSIONS.contains(&lower.as_str()) || is_extra(lower.as_str(), extra)
}

/// Почему файл с таким именем в индекс не попадает; `None` — по имени попадает.
pub fn not_indexed_by_name(index: &Index, path: &str) -> Option<String> {
    let name = Path::new(path);
    let extension = name.extension()?.to_str()?;
    let extra = own_config(index.root.as_str()).extra_text_extensions;
    let dump_info = match name.file_name() {
        Some(file) => file.to_str() == Some("ConfigDumpInfo.xml"),
        None => false,
    };
    let known = is_indexed_extension(extension, &extra);
    if known && !dump_info {
        return None;
    }
    // `xml` в `extra_text_extensions` возвращает в индекс и опись выгрузки.
    if dump_info && is_extra(extension, &extra) {
        return None;
    }
    if known {
        return Some(format!(
            "Файл '{path}' в индекс не входит: он служебный. Переиндексация этого не изменит."
        ));
    }
    Some(format!(
        "Расширение '.{extension}' не индексируется, поэтому файла '{path}' нет в индексе. \
         Переиндексация этого не изменит. Чтобы искать в таких файлах как в тексте, добавьте \
         расширение в extra_text_extensions файла .code-index/config.json и вызовите \
         'code-index daemon reload'."
    ))
}

fn is_extra(extension: &str, extra: &[String]) -> bool {
    for item in extra {
        if item
            .trim()
            .trim_start_matches('.')
            .eq_ignore_ascii_case(extension)
        {
            return true;
        }
    }
    false
}
