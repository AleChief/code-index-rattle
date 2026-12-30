//! Вид файла по расширению и правила отбора. Соответствует `indexer/file_types.rs`.

use ci_base::form_bin::is_form_bin;
use std::fs::File;
use std::io::Read;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Исходный код: имя языка, как в оригинале.
    Code(&'static str),
    Text,
    /// В индекс не идёт.
    Binary,
}

const CODE_EXTENSIONS: [(&str, &str); 26] = [
    ("py", "python"),
    ("js", "javascript"),
    ("jsx", "javascript"),
    ("ts", "typescript"),
    ("tsx", "typescript"),
    ("java", "java"),
    ("rs", "rust"),
    ("go", "go"),
    ("bsl", "bsl"),
    ("os", "bsl"),
    ("php", "php"),
    ("php5", "php"),
    ("phtml", "php"),
    ("c", "c"),
    ("h", "c"),
    ("cpp", "cpp"),
    ("cxx", "cpp"),
    ("cc", "cpp"),
    ("hpp", "cpp"),
    ("hxx", "cpp"),
    ("hh", "cpp"),
    ("cs", "csharp"),
    ("rb", "ruby"),
    ("swift", "swift"),
    ("html", "html"),
    ("htm", "html"),
];

/// `mdo`, `form`, `rights`, `dcs` — выгрузка 1C:EDT, тот же XML.
const TEXT_EXTENSIONS: [&str; 22] = [
    "md", "txt", "rst", "json", "yaml", "yml", "toml", "xml", "css", "kt", "csv", "env", "ini",
    "cfg", "sql", "sh", "bat", "ps1", "mdo", "form", "rights", "dcs",
];

/// Файлы выгрузки 1С, которые индексируются при любом размере.
const SIZE_EXEMPT_FILES: [&str; 7] = [
    "Configuration.xml",
    "Rights.xml",
    "Form.xml",
    "Configuration.mdo",
    "Rights.rights",
    "Form.form",
    "Template.dcs",
];

/// Каталоги, в которые обход не заходит. `.gitignore` оригинал не читает.
const EXCLUDE_DIRS: [&str; 19] = [
    "node_modules",
    ".venv",
    "__pycache__",
    ".git",
    ".code-index",
    "target",
    ".mypy_cache",
    ".pytest_cache",
    ".tox",
    "dist",
    "build",
    "obj",
    "out",
    "publish",
    ".vs",
    ".worktrees",
    "venv",
    "env",
    ".env",
];

fn holds(list: &[&str], wanted: &str) -> bool {
    for item in list {
        if *item == wanted {
            return true;
        }
    }
    false
}

/// Последняя часть пути с разделителем `/`.
pub fn file_name(path: &str) -> &str {
    match path.rfind('/') {
        Some(at) => &path[at + 1..],
        None => path,
    }
}

/// Расширение без изменения регистра. У `.env` и `Makefile` его нет, как у `Path::extension`.
fn raw_extension(path: &str) -> &str {
    let name = file_name(path);
    match name.rfind('.') {
        Some(at) if at > 0 && name != ".." => &name[at + 1..],
        _ => "",
    }
}

pub fn extension(path: &str) -> String {
    raw_extension(path).to_lowercase()
}

/// Регистр важен: `Catalog.XML` оригинал выгрузкой 1С не считает.
pub fn is_xml(path: &str) -> bool {
    raw_extension(path) == "xml"
}

/// `extra_text` делает текстовым только то, что иначе было бы пропущено.
pub fn categorize(path: &str, extra_text: &[String]) -> Kind {
    // Служебная опись выгрузки 1С: искать по хешам версий нечего, а весит десятки мегабайт.
    if file_name(path) == "ConfigDumpInfo.xml" {
        return Kind::Binary;
    }
    // Обычная форма 1С: код лежит внутри контейнера.
    if is_form_bin(path) {
        return Kind::Code("bsl");
    }
    let ext = extension(path);
    for pair in &CODE_EXTENSIONS {
        if pair.0 == ext.as_str() {
            return Kind::Code(pair.1);
        }
    }
    if holds(&TEXT_EXTENSIONS, ext.as_str()) {
        return Kind::Text;
    }
    // Расширения нет вовсе — настройка не действует, даже если в ней пустая строка.
    if raw_extension(path).is_empty() {
        return Kind::Binary;
    }
    for item in extra_text {
        let wanted = item.trim().trim_start_matches('.');
        if wanted.eq_ignore_ascii_case(ext.as_str()) {
            return Kind::Text;
        }
    }
    Kind::Binary
}

/// Языки, чей текст виден и поиску по коду, и построчному поиску.
pub fn is_dual_indexed(language: &str) -> bool {
    match language {
        "html" | "php" | "c" | "cpp" | "csharp" | "ruby" | "swift" => true,
        _ => false,
    }
}

/// Каким парсером разбирать файл. `.h` всегда достаётся C++: он зарегистрирован
/// после C, а язык в записи файла при этом остаётся `c`. `None` — язык выключен
/// настройкой `languages`, и файл в индекс не идёт. HTML выключить нельзя.
pub fn parser_for(path: &str, languages: &[String]) -> Option<&'static str> {
    let ext = if is_form_bin(path) {
        "bsl".to_string()
    } else {
        extension(path)
    };
    if ext == "html" || ext == "htm" {
        return Some("html");
    }
    let mut own = "";
    for pair in &CODE_EXTENSIONS {
        if pair.0 == ext.as_str() {
            own = pair.1;
        }
    }
    let mut found = None;
    for language in languages {
        if own.is_empty() {
            continue;
        }
        if language.as_str() == own {
            found = Some(own);
        } else if ext == "h" && language.as_str() == "cpp" {
            found = Some("cpp");
        }
    }
    found
}

pub fn is_excluded_dir(name: &str, extra: &[String]) -> bool {
    if holds(&EXCLUDE_DIRS, name) {
        return true;
    }
    for item in extra {
        if item.as_str() == name {
            return true;
        }
    }
    false
}

/// Предел размера действует только на текст. `full` — путь на диске: у `Template.xml`
/// сверх предела читается начало файла.
pub fn size_allowed(full: &std::path::Path, path: &str, size: u64, max_text_size: u64) -> bool {
    let name = file_name(path);
    size <= max_text_size
        || holds(&SIZE_EXEMPT_FILES, name)
        || (name == "Template.xml" && starts_with_data_schema(full))
}

/// Схема компоновки данных в выгрузке Конфигуратора: корень `<DataCompositionSchema>`.
/// Имя `Template.xml` у неё общее с макетами печатных форм, решает содержимое.
fn starts_with_data_schema(full: &std::path::Path) -> bool {
    let head = match read_head(full, 1024) {
        Ok(head) => head,
        Err(_) => return false,
    };
    let text = String::from_utf8_lossy(&head).into_owned();
    let mut rest = text.as_str();
    loop {
        match rest.find('<') {
            Some(at) => rest = &rest[at + 1..],
            None => return false,
        }
        if !rest.starts_with('?') && !rest.starts_with('!') {
            break;
        }
    }
    let mut end = rest.len();
    for (at, c) in rest.char_indices() {
        if c.is_whitespace() || c == '>' || c == '<' {
            end = at;
            break;
        }
    }
    let name = &rest[..end];
    let local = match name.rfind(':') {
        Some(at) => &name[at + 1..],
        None => name,
    };
    local == "DataCompositionSchema"
}

fn read_head(full: &std::path::Path, limit: usize) -> std::io::Result<Vec<u8>> {
    let mut file = File::open(full)?;
    let mut head = vec![0u8; limit];
    let mut filled = 0;
    while filled < limit {
        let count = file.read(&mut head[filled..])?;
        if count == 0 {
            break;
        }
        filled += count;
    }
    head.truncate(filled);
    Ok(head)
}
