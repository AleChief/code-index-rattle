//! Индекс репозитория. Заменяет таблицы SQLite оригинала.
//!
//! `ci_index` его строит, сохраняет и обновляет, `ci_tools` только читает. В памяти лежит
//! список файлов, а тексты, записи и списки имён читаются с диска по требованию.
//!
//! Слоёв один или два: сам индекс и изменения после него. Файл из изменений заменяет
//! прежний, и запрос складывает ответы слоёв так, будто индекс построен целиком.

use crate::cache::Shelf;
use crate::info::FileInfo;
use crate::marks::Marks;
use crate::rows::{Body, Calls, Class, Function, Rows};
use crate::segment::{Names, Segment, SegmentWriter, Texts, weight};
use crate::types::ParseResult;
use ci_words::fulltext::COLUMNS;
use ci_words::names::{self, Place, Spelling};
use ci_words::pieces::Pieces;
use std::collections::BTreeSet;
use std::io;
use std::sync::{Arc, Mutex, PoisonError};

/// Категория файла: `Text` ищется построчно (`text_files`), `Code` разбирается
/// (`file_contents`). HTML, PHP, C, C++, C#, Ruby и Swift — код, который виден
/// и текстовому поиску: у них `also_text`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Category {
    #[default]
    Text,
    Code,
}

impl Category {
    pub fn as_str(self) -> &'static str {
        match self {
            Category::Text => "text",
            Category::Code => "code",
        }
    }
}

/// Файл целиком: таким его отдаёт разбор и принимает запись индекса.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FileEntry {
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
    /// Файл с кодом больше предела: поиск по коду и чтение его не показывают. `content` пуст,
    /// кроме файлов с `also_text`: их текст остаётся для построчного поиска.
    pub oversize: bool,
    pub content: String,
    /// Признаки текста, который в `content` не попал. Непустой `content` проверяется сам.
    pub marks: Marks,
    pub parsed: ParseResult,
}

/// Ссылка на запись: номер файла в `Index::files` и номер в его списке.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Ref {
    pub file: usize,
    pub item: usize,
}

/// Документ с фразой: его длина в токенах и число вхождений по столбцам.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Found {
    pub at: Ref,
    pub size: usize,
    pub counts: [u32; COLUMNS],
}

/// Слой изменений до записи.
#[derive(Debug, Clone, Default)]
pub struct Changes {
    /// По возрастанию пути.
    pub files: Vec<FileEntry>,
    /// Файлы основного слоя, которых больше нет, по возрастанию.
    pub removed: Vec<String>,
}

impl Changes {
    /// Слой в памяти; `note` — его пометка.
    pub fn build(&self, note: &str) -> io::Result<Arc<Segment>> {
        Ok(Arc::new(built(&self.files, note)?))
    }
}

/// Файл слоя заменён или удалён.
const GONE: u32 = u32::MAX;

#[derive(Clone)]
struct Layer {
    segment: Arc<Segment>,
    /// Номер файла в слое → номер в индексе или `GONE`. Порядок сохраняется.
    numbers: Vec<u32>,
}

pub struct Index {
    pub root: String,
    /// Отсортированы по `path`. Номер файла + 1 служит `file_id`.
    pub files: Vec<Arc<FileInfo>>,
    /// Откуда файл: `item` — слой, `file` — номер в нём.
    homes: Vec<Place>,
    layers: Vec<Layer>,
    texts: Shelf<String>,
    rows: Shelf<Rows>,
    calls: Shelf<Calls>,
    problem: Mutex<Option<String>>,
}

fn is_removed(removed: &BTreeSet<&str>, path: &str) -> bool {
    !removed.is_empty() && removed.contains(path)
}

impl std::fmt::Debug for Index {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Index({}, файлов {})", self.root, self.files.len())
    }
}

/// Содержимое файла общее, кэши и отметка об ошибке у копии свои.
impl Clone for Index {
    fn clone(&self) -> Index {
        let mut copy = Index::empty(self.root.clone());
        copy.files = self.files.clone();
        copy.homes = self.homes.clone();
        copy.layers = self.layers.clone();
        copy
    }
}

impl Default for Index {
    fn default() -> Index {
        Index::empty(String::new())
    }
}

impl Index {
    fn empty(root: String) -> Index {
        Index {
            root,
            files: Vec::new(),
            homes: Vec::new(),
            layers: Vec::new(),
            texts: Shelf::new(32, 8 << 20),
            rows: Shelf::new(64, 8 << 20),
            calls: Shelf::new(64, 8 << 20),
            problem: Mutex::new(None),
        }
    }

    /// Индекс и изменения после него: `removed` — пути удалённых файлов.
    pub fn new(
        root: String,
        base: Arc<Segment>,
        changes: Option<Arc<Segment>>,
        removed: &[String],
    ) -> Index {
        let mut gone: BTreeSet<&str> = BTreeSet::new();
        for path in removed {
            gone.insert(path.as_str());
        }
        let mut index = Index::empty(root);
        let mut old = Layer {
            segment: base,
            numbers: Vec::new(),
        };
        let mut new = Layer {
            segment: old.segment.clone(),
            numbers: Vec::new(),
        };
        let fresh: &[Arc<FileInfo>] = match &changes {
            Some(changes) => changes.files(),
            None => &[],
        };
        for info in old.segment.files() {
            while new.numbers.len() < fresh.len() && fresh[new.numbers.len()].path < info.path {
                let next = index.push(&fresh[new.numbers.len()], 1, new.numbers.len());
                new.numbers.push(next);
            }
            let is_replaced = match fresh.get(new.numbers.len()) {
                Some(other) => other.path == info.path,
                None => false,
            };
            if is_replaced || is_removed(&gone, info.path.as_str()) {
                old.numbers.push(GONE);
            } else {
                let next = index.push(info, 0, old.numbers.len());
                old.numbers.push(next);
            }
        }
        while new.numbers.len() < fresh.len() {
            let next = index.push(&fresh[new.numbers.len()], 1, new.numbers.len());
            new.numbers.push(next);
        }
        index.layers.push(old);
        if let Some(changes) = changes {
            new.segment = changes;
            index.layers.push(new);
        }
        index
    }

    fn push(&mut self, info: &Arc<FileInfo>, layer: u32, file: usize) -> u32 {
        let next = self.files.len() as u32;
        self.files.push(info.clone());
        self.homes.push(Place {
            file: file as u32,
            item: layer,
        });
        next
    }

    /// Всё, чем индекс с новыми изменениями отличается от своего основного слоя: прежние
    /// изменения входят сюда, если их не заменили новые.
    pub fn changes(&self, files: Vec<FileEntry>, removed: &[String]) -> io::Result<Changes> {
        let mut out = Changes::default();
        let mut gone: BTreeSet<String> = BTreeSet::new();
        for path in removed {
            gone.insert(path.clone());
        }
        let mut renewed: BTreeSet<String> = BTreeSet::new();
        for entry in &files {
            renewed.insert(entry.path.clone());
        }
        out.files = files;
        if let Some(changes) = self.layers.get(1) {
            let mut local = 0;
            for info in changes.segment.files() {
                if !renewed.contains(&info.path) && !gone.contains(&info.path) {
                    renewed.insert(info.path.clone());
                    out.files.push(changes.segment.entry(local)?);
                }
                local += 1;
            }
        }
        out.files.sort_by(|a, b| a.path.cmp(&b.path));
        if let Some(base) = self.layers.first() {
            let mut local = 0;
            for info in base.segment.files() {
                let is_gone = base.numbers[local] == GONE || gone.contains(&info.path);
                if is_gone && !renewed.contains(&info.path) {
                    out.removed.push(info.path.clone());
                }
                local += 1;
            }
        }
        Ok(out)
    }

    /// Тот же основной слой с другими изменениями вместо нынешних.
    pub fn with_changes(&self, changes: Arc<Segment>, removed: &[String]) -> Index {
        let root = self.root.clone();
        let mut index = match self.layers.first() {
            Some(base) => Index::new(root, base.segment.clone(), Some(changes), removed),
            None => Index::new(root, changes, None, &[]),
        };
        // Время последней сверки есть только в памяти.
        let mut old = 0;
        for info in &mut index.files {
            while old < self.files.len() && self.files[old].path < info.path {
                old += 1;
            }
            if let Some(known) = self.files.get(old) {
                if known.path == info.path
                    && known.content_hash == info.content_hash
                    && known.indexed_at > info.indexed_at
                    && known.mtime == info.mtime
                {
                    *info = known.clone();
                }
            }
        }
        index
    }

    /// Индекс без файлов `gone`.
    pub fn without(&self, gone: &[String]) -> io::Result<Index> {
        let changes = self.changes(Vec::new(), gone)?;
        Ok(self.with_changes(changes.build("")?, &changes.removed))
    }

    /// Файл прочитан ещё раз и не изменился. Новое время чтения попадёт в индекс при
    /// следующей записи целиком.
    pub fn confirm(&mut self, file: usize, read_at: &str) {
        if let Some(info) = self.files.get_mut(file) {
            let mut fresh = (**info).clone();
            fresh.indexed_at = read_at.to_string();
            *info = Arc::new(fresh);
        }
    }

    /// Читает индекс целиком и сверяет суммы страниц.
    pub fn verify(&self) -> io::Result<()> {
        for layer in &self.layers {
            layer.segment.verify()?;
        }
        Ok(())
    }

    /// Нет ли после основного слоя изменений.
    pub fn is_whole(&self) -> bool {
        self.files.len() == self.base().map_or(0, |base| base.files().len())
            && self.homes.iter().all(|home| home.item == 0)
    }

    /// Основной слой.
    pub fn base(&self) -> Option<Arc<Segment>> {
        Some(self.layers.first()?.segment.clone())
    }

    /// Собирает индекс в памяти. Порядок `files` на входе не важен; из файлов с одним путём
    /// остаётся последний.
    pub fn build(root: String, mut files: Vec<FileEntry>) -> Index {
        files.sort_by(|a, b| a.path.cmp(&b.path));
        let mut index = Index::empty(root);
        match built(&files, "") {
            Ok(segment) => Index::new(index.root, Arc::new(segment), None, &[]),
            Err(error) => {
                index.problem = Mutex::new(Some(error.to_string()));
                index
            }
        }
    }

    /// Что испортилось при чтении индекса. Ответам, данным после этого, верить нельзя.
    pub fn problem(&self) -> Option<String> {
        self.problem
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn note(&self, error: io::Error) {
        let mut problem = self.problem.lock().unwrap_or_else(PoisonError::into_inner);
        if problem.is_none() {
            *problem = Some(error.to_string());
        }
    }

    fn or_default<T: Default>(&self, read: io::Result<T>) -> T {
        match read {
            Ok(value) => value,
            Err(error) => {
                self.note(error);
                T::default()
            }
        }
    }

    /// Номер файла по точному пути.
    pub fn find(&self, path: &str) -> Option<usize> {
        let mut low = 0;
        let mut high = self.files.len();
        while low < high {
            let middle = low + (high - low) / 2;
            let have = self.files[middle].path.as_str();
            if have == path {
                return Some(middle);
            }
            if have < path {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        None
    }

    pub fn file(&self, path: &str) -> Option<&FileInfo> {
        match self.find(path) {
            Some(at) => Some(&self.files[at]),
            None => None,
        }
    }

    fn home(&self, file: usize) -> Option<(&Segment, usize)> {
        let home = self.homes.get(file)?;
        let layer = self.layers.get(home.item as usize)?;
        Some((&layer.segment, home.file as usize))
    }

    /// Текст файла. Неизвестный файл и файл без текста — пустая строка.
    pub fn text(&self, file: usize) -> Arc<String> {
        if let Some(text) = self.texts.get(file) {
            return text;
        }
        let read = match self.home(file) {
            Some((segment, local)) => segment.text(local),
            None => Ok(String::new()),
        };
        let text = Arc::new(self.or_default(read));
        self.texts.put(file, text.clone(), text.len());
        text
    }

    /// Записи файла, кроме вызовов.
    pub fn rows(&self, file: usize) -> Arc<Rows> {
        if let Some(rows) = self.rows.get(file) {
            return rows;
        }
        let (read, weight) = match self.home(file) {
            Some((segment, local)) => {
                let info = &self.files[file];
                let count = info.functions + info.classes + info.imports + info.variables;
                (segment.rows(local), count * 400)
            }
            None => (Ok(Rows::default()), 0),
        };
        let rows = Arc::new(self.or_default(read));
        self.rows.put(file, rows.clone(), weight);
        rows
    }

    /// Вызовы, записанные в файле.
    pub fn calls(&self, file: usize) -> Arc<Calls> {
        if let Some(calls) = self.calls.get(file) {
            return calls;
        }
        let (read, weight) = match self.home(file) {
            Some((segment, local)) => (segment.calls(local), self.files[file].calls * 50),
            None => (Ok(Calls::default()), 0),
        };
        let calls = Arc::new(self.or_default(read));
        self.calls.put(file, calls.clone(), weight);
        calls
    }

    pub fn function(&self, at: Ref) -> Option<Function> {
        self.rows(at.file).functions.get(at.item).cloned()
    }

    pub fn class(&self, at: Ref) -> Option<Class> {
        self.rows(at.file).classes.get(at.item).cloned()
    }

    /// Тело в уже прочитанном тексте его файла.
    pub fn body_in<'a>(&self, body: &'a Body, content: &'a str) -> &'a str {
        match body.of(content) {
            Some(text) => text,
            None => {
                self.note(io::Error::other("тело функции за пределами текста"));
                ""
            }
        }
    }

    /// Текст тела записи из файла `file`.
    pub fn body(&self, file: usize, body: &Body) -> String {
        if let Body::Text(text) = body {
            return text.clone();
        }
        if body.is_empty() {
            return String::new();
        }
        self.body_in(body, self.text(file).as_str()).to_string()
    }

    /// Файл целиком для разбора, которому нужны и записи, и тела. Нечитаемый файл пуст.
    pub fn whole(&self, file: usize) -> FileEntry {
        self.or_default(self.entry(file))
    }

    /// Файл целиком, каким его отдал разбор.
    pub fn entry(&self, file: usize) -> io::Result<FileEntry> {
        match self.home(file) {
            Some((segment, local)) => {
                let mut entry = segment.entry(local)?;
                entry.indexed_at = self.files[file].indexed_at.clone();
                Ok(entry)
            }
            None => Err(io::Error::other("нет файла с таким номером")),
        }
    }

    /// Места слоя в номерах индекса; пропавшие файлы выпадают.
    fn refs(&self, layer: &Layer, places: &[Place], out: &mut Vec<Ref>) {
        for place in places {
            match layer.numbers.get(place.file as usize) {
                Some(file) if *file != GONE => out.push(Ref {
                    file: *file as usize,
                    item: place.item as usize,
                }),
                _ => {}
            }
        }
    }

    /// Записи ровно с этим именем, по возрастанию.
    pub fn places(&self, kind: Names, name: &str) -> Vec<Ref> {
        let mut out = Vec::new();
        for layer in &self.layers {
            let segment = &layer.segment;
            let read = names::places(segment.names(kind), segment.pages(), name);
            self.refs(layer, &self.or_default(read), &mut out);
        }
        if self.layers.len() > 1 {
            out.sort();
        }
        out
    }

    /// Складывает написания слоёв. Порядок — по байтам имени.
    fn joined(&self, found: Vec<(usize, Vec<Spelling>)>) -> Vec<(String, Vec<Ref>)> {
        let mut out: Vec<(String, Vec<Ref>)> = Vec::new();
        for (at, spellings) in found {
            for spelling in spellings {
                let mut refs = Vec::new();
                self.refs(&self.layers[at], &spelling.places, &mut refs);
                if !refs.is_empty() {
                    out.push((spelling.name, refs));
                }
            }
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        let mut joined: Vec<(String, Vec<Ref>)> = Vec::new();
        for (name, mut refs) in out {
            match joined.last_mut() {
                Some(last) if last.0 == name => {
                    last.1.append(&mut refs);
                    last.1.sort();
                }
                _ => joined.push((name, refs)),
            }
        }
        joined
    }

    /// Имена, которые могут быть равны `name` без учёта регистра или формы Unicode, и их
    /// записи. Само равенство сверяет вызывающий: здесь бывают и лишние.
    pub fn spellings(&self, kind: Names, name: &str) -> Vec<(String, Vec<Ref>)> {
        let mut found = Vec::new();
        let mut at = 0;
        for layer in &self.layers {
            let segment = &layer.segment;
            let read = names::spellings(segment.names(kind), segment.pages(), name);
            found.push((at, self.or_default(read)));
            at += 1;
        }
        self.joined(found)
    }

    /// Имена, которые принял `accept`, и их записи, по байтам имени. Просматриваются имена,
    /// чей `name_key` начинается с `start`, а если оно пусто — все.
    pub fn select(
        &self,
        kind: Names,
        start: &str,
        accept: &dyn Fn(&str) -> bool,
    ) -> Vec<(String, Vec<Ref>)> {
        let mut found = Vec::new();
        let mut at = 0;
        for layer in &self.layers {
            let segment = &layer.segment;
            let read = names::select(segment.names(kind), segment.pages(), start, accept);
            found.push((at, self.or_default(read)));
            at += 1;
        }
        self.joined(found)
    }

    /// Число документов и токенов в них.
    pub fn totals(&self, kind: Texts) -> (usize, u64) {
        let mut docs = 0;
        let mut tokens = 0u64;
        for layer in &self.layers {
            let texts = layer.segment.texts(kind);
            docs += texts.docs() as usize;
            tokens = tokens.saturating_add(texts.tokens());
        }
        if self.layers.len() < 2 {
            return (docs, tokens);
        }
        let base = &self.layers[0];
        let mut local = 0;
        for number in &base.numbers {
            if *number == GONE {
                let (count, size) = weight(&base.segment.files()[local], kind);
                docs = docs.saturating_sub(count);
                tokens = tokens.saturating_sub(size);
            }
            local += 1;
        }
        (docs, tokens)
    }

    /// Документы с фразой, по возрастанию: слова подряд в одном столбце, последнее —
    /// начало слова, если `prefix`.
    pub fn matches(&self, kind: Texts, phrase: &[String], prefix: bool) -> Vec<Found> {
        let mut out = Vec::new();
        for layer in &self.layers {
            let read = self.layer_matches(layer, kind, phrase, prefix, &mut out);
            self.or_default(read);
        }
        if self.layers.len() > 1 {
            out.sort_by(|a, b| a.at.cmp(&b.at));
        }
        out
    }

    /// Документы, где есть слово с одной из частей `pieces`, по возрастанию. `None` — таких
    /// мест слишком много, и отбирать по ним незачем.
    pub fn refs_with(&self, kind: Texts, pieces: &Pieces) -> Option<Vec<Ref>> {
        let mut out = Vec::new();
        for layer in &self.layers {
            let segment = &layer.segment;
            let read = segment.texts(kind).with_pieces(segment.pages(), pieces);
            let mut at = 0;
            for doc in self.or_default(read)? {
                let place = segment.place_of(kind, doc, &mut at);
                match layer.numbers.get(place.file as usize) {
                    Some(file) if *file != GONE => out.push(Ref {
                        file: *file as usize,
                        item: place.item as usize,
                    }),
                    _ => {}
                }
            }
        }
        if self.layers.len() > 1 {
            out.sort_by(|a, b| a.cmp(b));
        }
        Some(out)
    }

    /// Файлы категории, в тексте которых может быть слово с одной из частей `pieces`: по
    /// флагу на файл. `None` — отбирать незачем.
    pub fn files_with(&self, category: Category, pieces: &Pieces) -> Option<Vec<bool>> {
        let mut out = vec![false; self.files.len()];
        if category == Category::Text {
            for at in self.refs_with(Texts::Files, pieces)? {
                out[at.file] = true;
            }
            return Some(out);
        }
        for at in self.refs_with(Texts::Functions, pieces)? {
            out[at.file] = true;
        }
        for at in self.refs_with(Texts::Classes, pieces)? {
            out[at.file] = true;
        }
        for layer in &self.layers {
            let segment = &layer.segment;
            let read = segment.rest().with_pieces(segment.pages(), pieces);
            for local in self.or_default(read)? {
                match layer.numbers.get(local as usize) {
                    Some(file) if *file != GONE => out[*file as usize] = true,
                    _ => {}
                }
            }
        }
        Some(out)
    }

    fn layer_matches(
        &self,
        layer: &Layer,
        kind: Texts,
        phrase: &[String],
        prefix: bool,
        out: &mut Vec<Found>,
    ) -> io::Result<()> {
        let segment = &layer.segment;
        let found = segment
            .texts(kind)
            .matches(segment.pages(), phrase, prefix)?;
        if found.is_empty() {
            return Ok(());
        }
        let sizes = segment.sizes(kind)?;
        let mut at = 0;
        for item in &found {
            let place = segment.place_of(kind, item.doc, &mut at);
            match layer.numbers.get(place.file as usize) {
                Some(file) if *file != GONE => out.push(Found {
                    at: Ref {
                        file: *file as usize,
                        item: place.item as usize,
                    },
                    size: match sizes.get(item.doc as usize) {
                        Some(size) => *size as usize,
                        None => 0,
                    },
                    counts: item.counts,
                }),
                _ => {}
            }
        }
        Ok(())
    }
}

fn built(files: &[FileEntry], note: &str) -> io::Result<Segment> {
    let mut writer = SegmentWriter::to_memory()?;
    let mut at = 0;
    for entry in files {
        at += 1;
        let is_repeated = match files.get(at) {
            Some(next) => next.path == entry.path,
            None => false,
        };
        if !is_repeated {
            writer.add(entry)?;
        }
    }
    Segment::from_memory(writer.finish(note)?.1)
}
