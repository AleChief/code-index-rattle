//! Распознавание вида объекта по написанию в коде, запросе или пути.

use crate::meta_tables::{ALL_OBJECT_FOLDERS, META_FORMS};
use crate::names::{lower, nfc};
use std::collections::HashMap;

/// Окончания английских типов ссылок. Несуществующие сочетания безвредны.
const EN_REF_SUFFIXES: &[&str] = &[
    "Ref",
    "Object",
    "Manager",
    "List",
    "Selection",
    "RecordSet",
    "RecordKey",
    "Record",
];

/// Окончания, которые бывают не у всех видов: английский тип принимается, только
/// если у вида есть русский. Иначе `EnumValueManager.Color` читался бы как ссылка.
const EN_REF_SUFFIXES_BY_RU: &[(&str, &str)] = &[
    ("МенеджерЗаписи", "RecordManager"),
    ("МенеджерЗначения", "ValueManager"),
    ("ТабличнаяЧасть", "TabularSection"),
    ("ТабличнаяЧастьСтрока", "TabularSectionRow"),
];

/// Библиотеки картинок и элементов стиля: свойство глобального контекста, вид
/// объекта и вид обращения.
const GLOBAL_OBJECTS: &[(&str, &str, &str)] = &[
    ("библиотекакартинок", "CommonPicture", "common_picture"),
    ("picturelibrary", "CommonPicture", "common_picture"),
    ("commonpicture", "CommonPicture", "common_picture"),
    ("цветастиля", "StyleItem", "style_item"),
    ("stylecolors", "StyleItem", "style_item"),
    ("шрифтыстиля", "StyleItem", "style_item"),
    ("stylefonts", "StyleItem", "style_item"),
    ("рамкистиля", "StyleItem", "style_item"),
    ("styleborders", "StyleItem", "style_item"),
];

/// Карты «написание в нижнем регистре → вид объекта» для сплошного разбора кода.
pub struct MetaMaps {
    /// Коллекции: `документы`, `documents`.
    pub managers: HashMap<String, &'static str>,
    /// Единственное число: `документ`, `document`.
    pub singulars: HashMap<String, &'static str>,
    pub ru_refs: HashMap<String, &'static str>,
    pub en_refs: HashMap<String, &'static str>,
    pub globals: HashMap<String, (&'static str, &'static str)>,
}

impl MetaMaps {
    pub fn new() -> MetaMaps {
        let mut maps = MetaMaps {
            managers: HashMap::new(),
            singulars: HashMap::new(),
            ru_refs: HashMap::new(),
            en_refs: HashMap::new(),
            globals: HashMap::new(),
        };
        for form in META_FORMS {
            maps.managers.insert(lower(form.ru_plural), form.canonical);
            maps.managers.insert(lower(form.en_plural), form.canonical);
            maps.singulars
                .insert(lower(form.ru_singular), form.canonical);
            maps.singulars
                .insert(lower(form.en_singular), form.canonical);
            for name in form.ref_types {
                maps.ru_refs.insert(lower(name), form.canonical);
            }
            for suffix in EN_REF_SUFFIXES {
                let name = format!("{}{}", form.en_singular, suffix);
                maps.en_refs.insert(lower(name.as_str()), form.canonical);
            }
            for (ru_suffix, en_suffix) in EN_REF_SUFFIXES_BY_RU {
                let ru = format!("{}{}", form.ru_singular, ru_suffix);
                if contains(form.ref_types, ru.as_str()) {
                    let name = format!("{}{}", form.en_singular, en_suffix);
                    maps.en_refs.insert(lower(name.as_str()), form.canonical);
                }
            }
        }
        for (name, canonical, kind) in GLOBAL_OBJECTS {
            maps.globals.insert(name.to_string(), (*canonical, *kind));
        }
        maps
    }
}

impl Default for MetaMaps {
    fn default() -> MetaMaps {
        MetaMaps::new()
    }
}

pub fn contains(list: &[&str], value: &str) -> bool {
    for item in list {
        if *item == value {
            return true;
        }
    }
    false
}

/// Коллекция в коде (`Справочники`, `Catalogs`) и папка выгрузки. Регистр точный:
/// так же сравнивает оригинал.
pub fn collection_folder_pairs() -> Vec<(&'static str, &'static str)> {
    let mut pairs = Vec::new();
    for form in META_FORMS {
        pairs.push((form.ru_plural, form.en_plural));
        pairs.push((form.en_plural, form.en_plural));
    }
    pairs
}

/// Папка выгрузки → вид объекта: `CommonModules` → `CommonModule`.
pub fn meta_type_by_folder(folder: &str) -> Option<&'static str> {
    for (name, meta_type) in ALL_OBJECT_FOLDERS {
        if name.eq_ignore_ascii_case(folder) {
            return Some(*meta_type);
        }
    }
    None
}

/// Равенство без учёта регистра; `low` уже в нижнем.
fn same(name: &str, low: &str) -> bool {
    // У букв этих таблиц длина в байтах от регистра не зависит.
    name.len() == low.len() && lower(name) == low
}

/// Вид объекта по русскому или английскому слову в любом числе и регистре.
/// `None` — слово неизвестно.
pub fn canonical_meta_type(meta_type: &str) -> Option<&'static str> {
    let low = lower(meta_type);
    let low = low.as_str();
    for form in META_FORMS {
        if same(form.ru_singular, low) || same(form.en_singular, low) {
            return Some(form.canonical);
        }
    }
    for form in META_FORMS {
        if same(form.ru_plural, low) || same(form.en_plural, low) {
            return Some(form.canonical);
        }
    }
    meta_type_by_folder(meta_type)
}

/// `Документ.Заказ`, `Documents.Заказ` → `Document.Заказ`. Имя без точки и
/// незнакомый вид возвращаются как есть (в NFC).
pub fn normalize_object_ref(name: &str) -> String {
    let normalized = nfc(name);
    if let Some((kind, rest)) = normalized.split_once('.') {
        if let Some(canonical) = canonical_meta_type(kind) {
            return format!("{canonical}.{rest}");
        }
    }
    normalized
}

/// Владелец модуля по пути выгрузки: `base/Catalogs/Товары/Ext/ManagerModule.bsl` →
/// `Catalog.Товары`. Берётся ближайшая к файлу пара «папка вида, объект».
pub fn owner_ref_from_path(rel_path: &str) -> Option<String> {
    let parts: Vec<&str> = rel_path.split('/').collect();
    let mut found = None;
    let mut i = 0;
    while i + 1 < parts.len() {
        let low = lower(parts[i]);
        for form in META_FORMS {
            if same(form.ru_plural, low.as_str()) || same(form.en_plural, low.as_str()) {
                found = Some(format!("{}.{}", form.canonical, nfc(parts[i + 1])));
                break;
            }
        }
        i += 1;
    }
    found
}

/// Переводит русский вид в начале литералов SQL: `'Документ.X'` → `'Document.X'`.
/// В индексе виды только английские. Комментарии, имена в `[…]` и обратных
/// кавычках и текст внутри литералов не меняются.
///
/// Второе значение — замены «было, стало»: ответ инструмента их показывает,
/// потому что `callee = 'Документ.Записать'` по виду не отличить от ссылки.
pub fn normalize_sql_object_refs(sql: &str) -> (String, Vec<(String, String)>) {
    let mut out = String::with_capacity(sql.len());
    let mut replaced = Vec::new();
    for part in sql_parts(sql) {
        if let SqlPart::Quoted(token) = part {
            if let Some(text) = normalized_literal(token) {
                out.push_str(text.as_str());
                replaced.push((token.to_string(), text));
                continue;
            }
        }
        out.push_str(part.text());
    }
    (out, replaced)
}

/// Кусок текста запроса.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SqlPart<'a> {
    /// Литерал или имя в `'` или `"`, вместе с кавычками.
    Quoted(&'a str),
    /// Параметр `?` или `?2`.
    Param(&'a str),
    /// Остальное: код, комментарии, имена в `[…]` и обратных кавычках.
    Other(&'a str),
}

impl<'a> SqlPart<'a> {
    pub fn text(self) -> &'a str {
        match self {
            SqlPart::Quoted(text) | SqlPart::Param(text) | SqlPart::Other(text) => text,
        }
    }
}

/// Делит запрос на куски; вместе они дают его текст. Незакрытый литерал — `Other`.
pub fn sql_parts(sql: &str) -> Vec<SqlPart<'_>> {
    let mut out = Vec::new();
    let mut plain = 0;
    let mut at = 0;
    while at < sql.len() {
        let rest = &sql[at..];
        let first = match rest.chars().next() {
            Some(c) => c,
            None => break,
        };
        let is_quote = first == '\'' || first == '"';
        let end = if is_quote {
            quoted_len(rest, first)
        } else if first == '?' {
            Some(1 + digits_len(&rest[1..]))
        } else if rest.starts_with("--") {
            rest.find('\n').map(|i| i + 1)
        } else if rest.starts_with("/*") {
            rest[2..].find("*/").map(|i| i + 4)
        } else if first == '`' {
            quoted_len(rest, '`')
        } else if first == '[' {
            rest.find(']').map(|i| i + 1)
        } else {
            Some(first.len_utf8())
        };
        let next = at + end.unwrap_or(rest.len());
        if (is_quote && end.is_some()) || first == '?' {
            if plain < at {
                out.push(SqlPart::Other(&sql[plain..at]));
            }
            out.push(if is_quote {
                SqlPart::Quoted(&sql[at..next])
            } else {
                SqlPart::Param(&sql[at..next])
            });
            plain = next;
        }
        at = next;
    }
    if plain < sql.len() {
        out.push(SqlPart::Other(&sql[plain..]));
    }
    out
}

fn digits_len(text: &str) -> usize {
    let mut len = 0;
    for byte in text.bytes() {
        if !byte.is_ascii_digit() {
            break;
        }
        len += 1;
    }
    len
}

/// Длина токена в кавычках с начала `text`; удвоенная кавычка его не закрывает.
fn quoted_len(text: &str, quote: char) -> Option<usize> {
    let bytes = text.as_bytes();
    let quote = quote as u8;
    let mut i = 1;
    while i < bytes.len() {
        if bytes[i] == quote {
            if i + 1 < bytes.len() && bytes[i + 1] == quote {
                i += 1;
            } else {
                return Some(i + 1);
            }
        }
        i += 1;
    }
    None
}

fn normalized_literal(token: &str) -> Option<String> {
    let quote = token.chars().next()?;
    let content = token.strip_prefix(quote)?.strip_suffix(quote)?;
    let (kind, suffix) = content.split_once('.')?;
    for form in META_FORMS {
        if form.ru_singular == kind {
            return Some(format!("{quote}{}.{suffix}{quote}", form.en_singular));
        }
        if form.ru_plural == kind {
            return Some(format!("{quote}{}.{suffix}{quote}", form.en_plural));
        }
    }
    None
}
