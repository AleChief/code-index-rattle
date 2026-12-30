//! Сведения о файле, которые держатся в памяти: всё, кроме текста и записей.

use crate::index::{Category, FileEntry};
use crate::marks::{Marks, phrase_of};
use crate::rows::{put_hash, take_hash};
use ci_words::bytes::{Read, Reader, put_flag, put_number, put_signed, put_size, put_text};

/// Метка порядка байтов.
pub const MARK: char = '\u{feff}';

/// Файл без содержимого и записей: они читаются через `Index`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FileInfo {
    /// Путь от корня репозитория, разделитель `/`.
    pub path: String,
    pub language: String,
    pub category: Category,
    pub also_text: bool,
    pub content_hash: String,
    pub size: i64,
    /// Unix-секунды.
    pub mtime: i64,
    /// ISO-время, как в оригинале.
    pub indexed_at: String,
    pub lines_total: usize,
    /// Файл с кодом больше предела: поиск по коду и чтение его не показывают. Текста нет,
    /// кроме файлов с `also_text`: их текст остаётся для построчного поиска.
    pub oversize: bool,
    /// Разбор потерял часть файла: подробности в `Rows::incomplete`.
    pub is_incomplete: bool,
    /// Текст начинается с метки порядка байтов.
    pub has_mark: bool,
    /// Признаки содержимого, посчитанные при индексации.
    pub marks: Marks,
    /// Длина текста в байтах.
    pub text_len: usize,
    /// Число записей каждого вида.
    pub functions: usize,
    pub classes: usize,
    pub imports: usize,
    pub calls: usize,
    pub variables: usize,
    pub(crate) parts: Parts,
}

/// Где лежат данные файла: текст, сразу за ним записи и вызовы. И длины в токенах.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Parts {
    pub start: u64,
    pub rows_len: usize,
    pub calls_len: usize,
    pub function_tokens: u64,
    pub class_tokens: u64,
    pub text_tokens: u64,
}

fn sum(parts: &[usize]) -> Option<u64> {
    let mut out = 0u64;
    for part in parts {
        out = out.checked_add(*part as u64)?;
    }
    Some(out)
}

impl FileInfo {
    /// Сведения о файле без места в индексе.
    pub fn of(entry: &FileEntry) -> FileInfo {
        FileInfo {
            path: entry.path.clone(),
            language: entry.language.clone(),
            category: entry.category,
            also_text: entry.also_text,
            content_hash: entry.content_hash.clone(),
            size: entry.size,
            mtime: entry.mtime,
            indexed_at: entry.indexed_at.clone(),
            lines_total: entry.lines_total,
            oversize: entry.oversize,
            is_incomplete: entry.parsed.incomplete.is_some(),
            has_mark: entry.content.starts_with(MARK),
            marks: if entry.content.is_empty() {
                entry.marks
            } else {
                Marks::of(entry.content.as_str(), entry.language.as_str())
            },
            text_len: entry.content.len(),
            functions: entry.parsed.functions.len(),
            classes: entry.parsed.classes.len(),
            imports: entry.parsed.imports.len(),
            calls: entry.parsed.calls.len(),
            variables: entry.parsed.variables.len(),
            parts: Parts::default(),
        }
    }

    /// Виден ли файл текстовому поиску.
    pub fn is_text(&self) -> bool {
        self.category == Category::Text || self.also_text
    }

    pub(crate) fn rows_start(&self) -> u64 {
        self.parts.start + self.text_len as u64
    }

    pub(crate) fn calls_start(&self) -> u64 {
        self.rows_start() + self.parts.rows_len as u64
    }

    /// Где кончаются данные файла. `None` — такого файла не бывает: числа не складываются
    /// или записей больше, чем байтов под них.
    pub(crate) fn end(&self) -> Option<u64> {
        let rows = sum(&[self.functions, self.classes, self.imports, self.variables])?;
        if rows > self.parts.rows_len as u64 || self.calls > self.parts.calls_len {
            return None;
        }
        let len = sum(&[self.text_len, self.parts.rows_len, self.parts.calls_len])?;
        self.parts.start.checked_add(len)
    }

    pub(crate) fn put(&self, out: &mut Vec<u8>) {
        put_text(out, self.path.as_str());
        put_text(out, self.language.as_str());
        put_flag(out, self.category == Category::Code);
        put_flag(out, self.also_text);
        put_hash(out, self.content_hash.as_str());
        put_signed(out, self.size);
        put_signed(out, self.mtime);
        put_text(out, self.indexed_at.as_str());
        put_size(out, self.lines_total);
        put_flag(out, self.oversize);
        put_flag(out, self.is_incomplete);
        put_flag(out, self.has_mark);
        put_size(out, self.marks.derived_line);
        put_size(out, self.marks.phrase_number());
        put_flag(out, self.marks.is_lossy);
        put_size(out, self.text_len);
        put_size(out, self.functions);
        put_size(out, self.classes);
        put_size(out, self.imports);
        put_size(out, self.calls);
        put_size(out, self.variables);
        put_number(out, self.parts.start);
        put_size(out, self.parts.rows_len);
        put_size(out, self.parts.calls_len);
        put_number(out, self.parts.function_tokens);
        put_number(out, self.parts.class_tokens);
        put_number(out, self.parts.text_tokens);
    }

    pub(crate) fn take(reader: &mut Reader) -> Read<FileInfo> {
        Ok(FileInfo {
            path: reader.string()?,
            language: reader.string()?,
            category: if reader.flag()? {
                Category::Code
            } else {
                Category::Text
            },
            also_text: reader.flag()?,
            content_hash: take_hash(reader)?,
            size: reader.signed()?,
            mtime: reader.signed()?,
            indexed_at: reader.string()?,
            lines_total: reader.small()?,
            oversize: reader.flag()?,
            is_incomplete: reader.flag()?,
            has_mark: reader.flag()?,
            marks: Marks {
                derived_line: reader.small()?,
                derived_phrase: match phrase_of(reader.small()?) {
                    Some(phrase) => phrase,
                    None => return Err("нет фразы с таким номером"),
                },
                is_lossy: reader.flag()?,
            },
            text_len: reader.size()?,
            functions: reader.size()?,
            classes: reader.size()?,
            imports: reader.size()?,
            calls: reader.size()?,
            variables: reader.size()?,
            parts: Parts {
                start: reader.number()?,
                rows_len: reader.size()?,
                calls_len: reader.size()?,
                function_tokens: reader.number()?,
                class_tokens: reader.number()?,
                text_tokens: reader.number()?,
            },
        })
    }
}
