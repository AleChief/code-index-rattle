//! Файл индекса. Тот же вид у файла изменений и у индекса, который целиком живёт в памяти.
//!
//! Сначала данные: по файлам — текст, записи (`rows`) и вызовы, потом словари имён
//! (`ci_words::names`) и обратные индексы (`ci_words::fulltext`). В конце оглавление: пометка
//! хозяина, таблица файлов, начала словарей. В памяти держится только оглавление, остальное
//! читается по требованию. Как устроены страницы и отпечаток, описано в `ci_words::pages`.

use crate::hash::sha256;
use crate::index::{Category, FileEntry};
use crate::info::{FileInfo, Parts};
use crate::rows::{Calls, Rows, parsed_of, put_calls, put_rows, take_calls, take_rows};
use ci_words::bytes::{Read, Reader, put_size, put_text};
use ci_words::dictionary::{Dictionary, checked, invalid};
use ci_words::fulltext::{Fulltext, FulltextWriter};
use ci_words::names::{NamesWriter, Place};
use ci_words::pages::{PRINT, PageWriter, Pages};
use ci_words::unicode::is_token_char;
use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;
use std::sync::{Arc, OnceLock};

const SIGNATURE: [u8; 8] = *b"CI-RATTL";

/// Увеличивать при изменении формата, разбора и деления на слова: обновление не перечитывает
/// нетронутые файлы и само старый разбор не заменит.
pub const FORMAT_VERSION: u32 = 8;

const START: usize = 12;

/// По какому имени искать записи.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Names {
    /// Функции по имени.
    Functions,
    /// Функции по полному имени.
    Qualified,
    Classes,
    Variables,
    /// Импорты по имени или псевдониму.
    Imports,
    /// Импорты по модулю.
    Modules,
    /// Вызовы по вызываемой.
    Callees,
    /// Вызовы по вызывающей.
    Callers,
    /// Перехватчики расширений по имени перехваченной функции.
    Overriders,
}

const NAMES: usize = 9;

impl Names {
    fn number(self) -> usize {
        match self {
            Names::Functions => 0,
            Names::Qualified => 1,
            Names::Classes => 2,
            Names::Variables => 3,
            Names::Imports => 4,
            Names::Modules => 5,
            Names::Callees => 6,
            Names::Callers => 7,
            Names::Overriders => 8,
        }
    }
}

/// По каким текстам искать слова.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Texts {
    /// Функции: имя, полное имя, описание, тело.
    Functions,
    /// Классы: имя, описание, тело.
    Classes,
    /// Файлы, видимые текстовому поиску.
    Files,
}

const TEXTS: usize = 3;

/// Столбец тела у функций.
pub const FUNCTION_BODY: usize = 3;

impl Texts {
    fn number(self) -> usize {
        match self {
            Texts::Functions => 0,
            Texts::Classes => 1,
            Texts::Files => 2,
        }
    }
}

fn is_inside_word(text: &str, at: usize) -> bool {
    match (text.get(..at), text.get(at..)) {
        (Some(left), Some(right)) => match (left.chars().next_back(), right.chars().next()) {
            (Some(left), Some(right)) => is_token_char(left) && is_token_char(right),
            _ => false,
        },
        _ => true,
    }
}

/// Текст без тел `bodies`: их слова уже есть в списках функций и классов. Ни одно слово
/// текста не разрезано.
fn outside(content: &str, mut bodies: Vec<(usize, usize)>) -> String {
    bodies.sort_by(|a, b| a.cmp(b));
    let mut out = String::new();
    let mut at = 0;
    for (start, end) in bodies {
        if end <= at || is_inside_word(content, start) || is_inside_word(content, end) {
            continue;
        }
        if start > at {
            out.push_str(content.get(at..start).unwrap_or_default());
            out.push(' ');
        }
        at = end;
    }
    out.push_str(content.get(at..).unwrap_or_default());
    out
}

/// Собирает индекс. Файлы подаются по возрастанию пути.
pub struct SegmentWriter {
    pages: PageWriter,
    /// Таблица файлов.
    files: Vec<u8>,
    count: usize,
    last: String,
    names: Vec<NamesWriter>,
    texts: Vec<FulltextWriter>,
    /// Слова файлов с кодом вне тел функций и классов; документ — файл.
    rest: FulltextWriter,
}

fn text_or_empty(value: &Option<String>) -> &str {
    match value {
        Some(text) => text.as_str(),
        None => "",
    }
}

impl SegmentWriter {
    pub fn to_file(file: File) -> io::Result<SegmentWriter> {
        SegmentWriter::new(PageWriter::to_file(file))
    }

    pub fn to_memory() -> io::Result<SegmentWriter> {
        SegmentWriter::new(PageWriter::to_memory())
    }

    fn new(mut pages: PageWriter) -> io::Result<SegmentWriter> {
        pages.put(&SIGNATURE)?;
        pages.put(&FORMAT_VERSION.to_le_bytes())?;
        let mut names = Vec::new();
        while names.len() < NAMES {
            names.push(NamesWriter::default());
        }
        Ok(SegmentWriter {
            pages,
            files: Vec::new(),
            count: 0,
            last: String::new(),
            names,
            texts: vec![
                FulltextWriter::new(4),
                FulltextWriter::new(3),
                FulltextWriter::new(1),
            ],
            rest: FulltextWriter::new(1),
        })
    }

    pub fn add(&mut self, entry: &FileEntry) -> io::Result<()> {
        if entry.path <= self.last {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("файлы индекса не упорядочены по пути: `{}`", entry.path),
            ));
        }
        self.last.clear();
        self.last.push_str(entry.path.as_str());
        let mut info = FileInfo::of(entry);
        info.parts = self.add_data(entry)?;
        self.add_names(entry);
        self.add_texts(entry, info.is_text(), &mut info.parts);
        info.put(&mut self.files);
        self.count += 1;
        Ok(())
    }

    fn add_data(&mut self, entry: &FileEntry) -> io::Result<Parts> {
        let start = self.pages.position();
        self.pages.put(entry.content.as_bytes())?;
        let mut rows = Vec::new();
        let bodies = put_rows(&mut rows, entry.content.as_str(), &entry.parsed);
        self.pages.put(&rows)?;
        if entry.category == Category::Code {
            self.rest
                .add(&[outside(entry.content.as_str(), bodies).as_str()]);
        } else {
            self.rest.add(&[]);
        }
        let mut calls = Vec::new();
        put_calls(&mut calls, &entry.parsed.calls);
        self.pages.put(&calls)?;
        Ok(Parts {
            start,
            rows_len: rows.len(),
            calls_len: calls.len(),
            ..Parts::default()
        })
    }

    fn add_texts(&mut self, entry: &FileEntry, is_text: bool, parts: &mut Parts) {
        for row in &entry.parsed.functions {
            parts.function_tokens += self.texts[Texts::Functions.number()].add(&[
                row.name.as_str(),
                text_or_empty(&row.qualified_name),
                text_or_empty(&row.docstring),
                row.body.as_str(),
            ]);
        }
        for row in &entry.parsed.classes {
            parts.class_tokens += self.texts[Texts::Classes.number()].add(&[
                row.name.as_str(),
                text_or_empty(&row.docstring),
                row.body.as_str(),
            ]);
        }
        if is_text {
            parts.text_tokens = self.texts[Texts::Files.number()].add(&[entry.content.as_str()]);
        }
    }

    fn name(&mut self, kind: Names, name: &str, item: u32) {
        let file = self.count as u32;
        self.names[kind.number()].add(name, Place { file, item });
    }

    fn add_names(&mut self, entry: &FileEntry) {
        let mut item = 0;
        for row in &entry.parsed.functions {
            self.name(Names::Functions, row.name.as_str(), item);
            if let Some(name) = &row.qualified_name {
                self.name(Names::Qualified, name.as_str(), item);
            }
            if let (Some(_), Some(name)) = (&row.override_type, &row.override_target) {
                self.name(Names::Overriders, name.as_str(), item);
            }
            item += 1;
        }
        item = 0;
        for row in &entry.parsed.classes {
            self.name(Names::Classes, row.name.as_str(), item);
            item += 1;
        }
        item = 0;
        for row in &entry.parsed.variables {
            self.name(Names::Variables, row.name.as_str(), item);
            item += 1;
        }
        item = 0;
        for row in &entry.parsed.imports {
            if let Some(name) = &row.name {
                self.name(Names::Imports, name.as_str(), item);
            }
            if let Some(alias) = &row.alias {
                if row.alias != row.name {
                    self.name(Names::Imports, alias.as_str(), item);
                }
            }
            if let Some(module) = &row.module {
                self.name(Names::Modules, module.as_str(), item);
            }
            item += 1;
        }
        item = 0;
        for row in &entry.parsed.calls {
            self.name(Names::Callees, row.callee.as_str(), item);
            self.name(Names::Callers, row.caller.as_str(), item);
            item += 1;
        }
    }

    /// Дописывает словари и оглавление. `note` — пометка хозяина. Возвращает файл, если
    /// индекс писался в него, а иначе сам индекс.
    pub fn finish(mut self, note: &str) -> io::Result<(Option<File>, Vec<u8>)> {
        let mut head = Vec::new();
        put_text(&mut head, note);
        put_size(&mut head, self.count);
        head.extend_from_slice(&self.files);
        for names in self.names {
            names.finish(&mut self.pages)?.put(&mut head);
        }
        for texts in self.texts {
            texts.finish(&mut self.pages)?.put(&mut head);
        }
        self.rest.finish(&mut self.pages)?.put(&mut head);
        self.pages.finish(&head, sha256)
    }
}

/// Открытый файл индекса.
pub struct Segment {
    pages: Pages,
    note: String,
    files: Vec<Arc<FileInfo>>,
    names: Vec<Dictionary>,
    texts: Vec<Fulltext>,
    rest: Fulltext,
    /// Для каждого вида текстов: файл и его первый документ, по возрастанию.
    docs: Vec<Vec<Place>>,
    /// Длины документов: читаются при первом поиске.
    sizes: Vec<OnceLock<Vec<u32>>>,
}

fn check_start(start: &[u8]) -> io::Result<()> {
    if start.len() < SIGNATURE.len() || start[..SIGNATURE.len()] != SIGNATURE {
        return Err(invalid("это не файл индекса"));
    }
    if start.len() < START {
        return Err(invalid("файл индекса оборван"));
    }
    let version = u32::from_le_bytes([start[8], start[9], start[10], start[11]]);
    if version != FORMAT_VERSION {
        let text = format!("версия индекса {version}, а нужна {FORMAT_VERSION}");
        return Err(invalid(text.as_str()));
    }
    Ok(())
}

impl Segment {
    /// Открывает файл: читает и сверяет только оглавление.
    pub fn from_file(file: File) -> io::Result<Segment> {
        let size = file.metadata()?.len();
        let mut start = vec![0; size.min(START as u64) as usize];
        file.read_exact_at(&mut start, 0)?;
        check_start(&start)?;
        Segment::open(Pages::from_file(file)?)
    }

    pub fn from_memory(bytes: Vec<u8>) -> io::Result<Segment> {
        check_start(&bytes[..bytes.len().min(START)])?;
        Segment::open(Pages::from_memory(bytes)?)
    }

    fn open(pages: Pages) -> io::Result<Segment> {
        let head = pages.head()?;
        let mut reader = Reader::new(&head);
        let note = checked(reader.string())?;
        let files = checked(take_files(&mut reader, pages.len()))?;
        let mut names = Vec::new();
        while names.len() < NAMES {
            names.push(checked(Dictionary::take(&mut reader, pages.len()))?);
        }
        let mut texts = Vec::new();
        while texts.len() < TEXTS {
            texts.push(checked(Fulltext::take(&mut reader, pages.len()))?);
        }
        let rest = checked(Fulltext::take(&mut reader, pages.len()))?;
        if !reader.is_done() {
            return Err(invalid("после оглавления есть лишнее"));
        }
        if rest.docs() as usize != files.len() {
            return Err(invalid("число документов не сходится"));
        }
        let mut docs = Vec::new();
        for kind in [Texts::Functions, Texts::Classes, Texts::Files] {
            let first = first_docs(&files, kind);
            let count = match first.last() {
                Some(end) => end.item,
                None => 0,
            };
            if count != texts[kind.number()].docs() {
                return Err(invalid("число документов не сходится"));
            }
            docs.push(first);
        }
        Ok(Segment {
            pages,
            note,
            files,
            names,
            texts,
            rest,
            docs,
            sizes: vec![OnceLock::new(), OnceLock::new(), OnceLock::new()],
        })
    }

    /// Пометка хозяина.
    pub fn note(&self) -> &str {
        self.note.as_str()
    }

    /// Отпечаток: одинаков только у одинаковых индексов.
    pub fn print(&self) -> [u8; PRINT] {
        self.pages.print()
    }

    pub fn files(&self) -> &[Arc<FileInfo>] {
        &self.files
    }

    /// Читает файл целиком и сверяет его суммы.
    pub fn verify(&self) -> io::Result<()> {
        self.pages.verify()
    }

    pub(crate) fn pages(&self) -> &Pages {
        &self.pages
    }

    pub(crate) fn names(&self, kind: Names) -> &Dictionary {
        &self.names[kind.number()]
    }

    pub(crate) fn texts(&self, kind: Texts) -> &Fulltext {
        &self.texts[kind.number()]
    }

    /// Слова файлов с кодом вне тел функций и классов.
    pub(crate) fn rest(&self) -> &Fulltext {
        &self.rest
    }

    /// Длины документов в токенах.
    pub(crate) fn sizes(&self, kind: Texts) -> io::Result<&[u32]> {
        let sizes = &self.sizes[kind.number()];
        if let Some(known) = sizes.get() {
            return Ok(known);
        }
        let read = self.texts(kind).sizes(&self.pages)?;
        Ok(sizes.get_or_init(|| read))
    }

    /// Файл и номер записи в нём по номеру документа. `at` — где искать: документы идут по
    /// возрастанию, и поиск продолжается с прежнего места.
    pub(crate) fn place_of(&self, kind: Texts, doc: u32, at: &mut usize) -> Place {
        let docs = &self.docs[kind.number()];
        while *at + 1 < docs.len() && docs[*at + 1].item <= doc {
            *at += 1;
        }
        match docs.get(*at) {
            Some(first) => Place {
                file: first.file,
                item: doc.saturating_sub(first.item),
            },
            None => Place::default(),
        }
    }

    pub fn text(&self, file: usize) -> io::Result<String> {
        let info = &self.files[file];
        let bytes = self.pages.read(info.parts.start, info.text_len)?;
        match String::from_utf8(bytes) {
            Ok(text) => Ok(text),
            Err(_) => Err(invalid("текст файла не в UTF-8")),
        }
    }

    pub fn rows(&self, file: usize) -> io::Result<Rows> {
        let info = &self.files[file];
        let bytes = self.pages.read(info.rows_start(), info.parts.rows_len)?;
        let rows = checked(take_rows(&bytes))?;
        if rows.functions.len() != info.functions
            || rows.classes.len() != info.classes
            || rows.imports.len() != info.imports
            || rows.variables.len() != info.variables
            || rows.incomplete.is_some() != info.is_incomplete
        {
            return Err(invalid("число записей файла не сходится"));
        }
        if !has_bodies(&rows, info.text_len) {
            return Err(invalid("тело функции за пределами текста"));
        }
        Ok(rows)
    }

    pub fn calls(&self, file: usize) -> io::Result<Calls> {
        let info = &self.files[file];
        let bytes = self.pages.read(info.calls_start(), info.parts.calls_len)?;
        let calls = checked(take_calls(&bytes))?;
        if calls.len() != info.calls {
            return Err(invalid("число вызовов файла не сходится"));
        }
        Ok(calls)
    }

    /// Файл целиком, каким его дали записать.
    pub fn entry(&self, file: usize) -> io::Result<FileEntry> {
        let info = &self.files[file];
        let content = self.text(file)?;
        let parsed = match parsed_of(&self.rows(file)?, &self.calls(file)?, content.as_str()) {
            Some(parsed) => parsed,
            None => return Err(invalid("тело функции за пределами текста")),
        };
        Ok(FileEntry {
            path: info.path.clone(),
            language: info.language.clone(),
            category: info.category,
            also_text: info.also_text,
            content_hash: info.content_hash.clone(),
            size: info.size,
            mtime: info.mtime,
            indexed_at: info.indexed_at.clone(),
            lines_total: info.lines_total,
            oversize: info.oversize,
            content,
            marks: info.marks,
            parsed,
        })
    }
}

/// Помещаются ли тела записей в текст длиной `len`.
fn has_bodies(rows: &Rows, len: usize) -> bool {
    for row in &rows.functions {
        if !row.body.is_within(len) {
            return false;
        }
    }
    for row in &rows.classes {
        if !row.body.is_within(len) {
            return false;
        }
    }
    true
}

/// Документы и токены файла среди текстов вида `kind`.
pub(crate) fn weight(info: &FileInfo, kind: Texts) -> (usize, u64) {
    match kind {
        Texts::Functions => (info.functions, info.parts.function_tokens),
        Texts::Classes => (info.classes, info.parts.class_tokens),
        Texts::Files => (info.is_text() as usize, info.parts.text_tokens),
    }
}

/// Файлы с документами: `item` — номер первого из них. В конце — общее число документов.
fn first_docs(files: &[Arc<FileInfo>], kind: Texts) -> Vec<Place> {
    let mut out = Vec::new();
    let mut next = 0u32;
    let mut file = 0;
    for info in files {
        let (count, _) = weight(info, kind);
        if count > 0 {
            out.push(Place { file, item: next });
            next = next.saturating_add(u32::try_from(count).unwrap_or(u32::MAX));
        }
        file += 1;
    }
    out.push(Place { file, item: next });
    out
}

fn take_files(reader: &mut Reader, len: u64) -> Read<Vec<Arc<FileInfo>>> {
    let count = reader.count(20)?;
    let mut files: Vec<Arc<FileInfo>> = Vec::with_capacity(count);
    let mut end = 0;
    while files.len() < count {
        let info = FileInfo::take(reader)?;
        let is_ordered = match files.last() {
            Some(last) => last.path < info.path,
            None => !info.path.is_empty(),
        };
        if !is_ordered {
            return Err("пути повторяются или идут не по порядку");
        }
        // Файлы лежат подряд и не делят байтов. Значит, любое число, сложенное по всем
        // файлам, не больше длины индекса, и дальше они складываются без проверок.
        end = match info.end() {
            Some(next) if info.parts.start >= end && next <= len => next,
            _ => return Err("данные файла не на своём месте"),
        };
        files.push(Arc::new(info));
    }
    Ok(files)
}
