//! Готовые данные 1С: основа и, если они есть, изменения к ней.

use crate::loader::Loader;
use crate::part::{Lists, Part, Run};
use crate::rows::{Loaded, Row, widths};
use crate::{
    FIRST_WITH_TERMS, Hash, Side, lists, read_enriched, take_enriched, take_sides, version,
};
use ci_bsl_base::{
    BslData, CallGraphEdge, DirectEdgeFile, ExportedProc, MetadataObject, ProcedureTerms,
};
use ci_words::bytes::Reader;
use ci_words::dictionary::{checked, invalid};
use ci_words::pages::Pages;
use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

/// Участок таблицы и номер его первой строки среди всех.
#[derive(Clone, Copy)]
struct Segment {
    at: usize,
    run: Run,
}

pub struct Tables {
    base: Arc<Part>,
    changes: Option<Part>,
    /// Из чего складывается каждая таблица, по порядку строк.
    segments: Vec<Vec<Segment>>,
    counts: Vec<usize>,
    pub(crate) loaded: Loaded,
    direct: OnceLock<Vec<DirectEdgeFile>>,
    terms: OnceLock<Vec<ProcedureTerms>>,
    problem: OnceLock<String>,
}

/// Файл с изменениями лежит рядом с основой.
pub fn changes_file(file: &str) -> String {
    format!("{file}.changes")
}

impl Part {
    /// Строки этого файла: номера в нём и номера среди всех строк совпадают только у основы
    /// без изменений, поэтому годится лишь для таблиц без ссылок на другие строки.
    pub(crate) fn rows<T: Row>(&self, start: usize, len: usize) -> io::Result<Vec<T>> {
        let mut out = Vec::new();
        let mut loader = loader(self, Order::Near);
        let mut row = start;
        while row < start.saturating_add(len) {
            out.push(loader.row::<T>(self.head.tables[T::table()], row, row)?);
            row += 1;
        }
        Ok(out)
    }

    fn sides(&self) -> io::Result<Vec<Side>> {
        checked(take_sides(&mut Reader::new(
            &self.head.sides.read(&self.pages)?,
        )))
    }

    /// Пишет рядом временный файл, сбрасывает его на диск и переименовывает: обрыв
    /// оставляет либо прежний файл, либо новый целиком.
    fn save(&self, file: &str) -> io::Result<()> {
        let folder = match Path::new(file).parent() {
            Some(folder) if !folder.as_os_str().is_empty() => folder.to_path_buf(),
            _ => PathBuf::from("."),
        };
        std::fs::create_dir_all(&folder)?;
        let (mut output, temporary) = create_beside(file)?;
        let written = match self.pages.copy_to(&mut output) {
            Ok(()) => output.sync_all(),
            Err(error) => Err(error),
        };
        drop(output);
        let renamed = match written {
            Ok(()) => std::fs::rename(temporary.as_str(), file),
            Err(error) => Err(error),
        };
        if let Err(error) = renamed {
            let _ = std::fs::remove_file(temporary.as_str());
            return Err(error);
        }
        // Чтобы переименование пережило отключение питания. Не всякая ФС это умеет.
        if let Ok(folder) = File::open(&folder) {
            let _ = folder.sync_all();
        }
        Ok(())
    }
}

/// Отпечаток файла; `None` — файла нет или он испорчен.
fn print_of(file: &str) -> Option<Hash> {
    let pages = Pages::from_file(File::open(file).ok()?).ok()?;
    Some(pages.print())
}

/// Изменения к основе с отпечатком `base`: к чужой основе они не относятся.
fn changes_to(base: &Part, file: &str) -> Option<Part> {
    let part = Part::open(changes_file(file).as_str()).ok()?;
    if part.head.base == base.pages.print() {
        Some(part)
    } else {
        None
    }
}

impl Tables {
    fn new(base: Arc<Part>, changes: Option<Part>, runs: Vec<Vec<Run>>) -> Tables {
        let mut segments = Vec::with_capacity(runs.len());
        let mut counts = Vec::with_capacity(runs.len());
        for table in runs {
            let mut at = 0;
            let mut out = Vec::with_capacity(table.len());
            for run in table {
                out.push(Segment { at, run });
                at += run.len;
            }
            segments.push(out);
            counts.push(at);
        }
        Tables {
            base,
            changes,
            segments,
            counts,
            loaded: Loaded::default(),
            direct: OnceLock::new(),
            terms: OnceLock::new(),
            problem: OnceLock::new(),
        }
    }

    pub(crate) fn from_base(base: Part) -> Tables {
        let runs = base.whole_runs();
        Tables::new(Arc::new(base), None, runs)
    }

    pub(crate) fn with_changes(base: Arc<Part>, changes: Part) -> io::Result<Tables> {
        let runs = changes.runs(&base)?;
        Ok(Tables::new(base, Some(changes), runs))
    }

    pub(crate) fn base(&self) -> &Arc<Part> {
        &self.base
    }

    /// Читает только оглавления: испорченная страница данных обнаружится при обращении к
    /// ней, см. `problem`. Негодные изменения не в счёт: без них данные старее, и это видно
    /// по `digest`.
    ///
    /// # Ошибки
    ///
    /// Почему файл не годится.
    pub fn open(file: &str) -> io::Result<Tables> {
        let tables = Tables::open_once(file)?;
        if tables.changes.is_none() && print_of(file) != Some(tables.base.pages.print()) {
            // Основу записали заново, пока читались изменения.
            return Tables::open_once(file);
        }
        Ok(tables)
    }

    fn open_once(file: &str) -> io::Result<Tables> {
        let base = Part::open(file)?;
        if let Some(changes) = changes_to(&base, file) {
            if let Ok(runs) = changes.runs(&base) {
                return Ok(Tables::new(Arc::new(base), Some(changes), runs));
            }
        }
        Ok(Tables::from_base(base))
    }

    /// Файл, по которому видно последнее состояние: изменения, а без них основа.
    fn last(&self) -> &Part {
        match &self.changes {
            Some(changes) => changes,
            None => &self.base,
        }
    }

    /// Сверяет суммы обоих файлов и разбирает раздел слов от модели: понадобится он нескоро, а
    /// переписать его по строкам таблицы можно только сейчас.
    pub fn verify(&self) -> io::Result<()> {
        self.base.pages.verify()?;
        self.last().pages.verify()?;
        if self.has_enriched() {
            self.enriched_section()?;
        }
        Ok(())
    }

    /// Отпечаток исходных файлов.
    pub fn digest(&self) -> Hash {
        self.last().head.digest
    }

    /// Лежит ли в файлах то же самое, судя по их концовкам.
    pub fn is_same(&self, file: &str) -> bool {
        if print_of(file) != Some(self.base.pages.print()) {
            return false;
        }
        let there = changes_to(&self.base, file);
        match (&self.changes, &there) {
            (Some(own), Some(there)) => own.pages.print() == there.pages.print(),
            (None, None) => true,
            _ => false,
        }
    }

    /// Пишет основу, если на диске не она, и изменения к ней. Собранная заново основа
    /// пишется всегда: у файла с испорченной страницей концовка та же.
    pub fn save(&self, file: &str) -> io::Result<()> {
        if !self.base.is_stored || print_of(file) != Some(self.base.pages.print()) {
            self.base.save(file)?;
        }
        let changes = changes_file(file);
        match &self.changes {
            Some(part) => part.save(changes.as_str()),
            None => match std::fs::remove_file(changes.as_str()) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            },
        }
    }

    pub fn sides(&self) -> io::Result<Vec<Side>> {
        self.last().sides()
    }

    /// Только слова от модели.
    ///
    /// В файле они лежат дважды: своим разделом и строками таблицы. Испорчено одно — годится
    /// другое.
    pub fn enriched(&self) -> io::Result<Vec<ProcedureTerms>> {
        // Новых слов от модели в изменениях не бывает.
        if !self.has_enriched() {
            return Ok(Vec::new());
        }
        if self.changes.is_none() {
            match self.enriched_section() {
                Ok(words) => Ok(words),
                Err(error) => self.enriched_rows().map_err(|_| error),
            }
        } else {
            // Пропавшие процедуры стоят в конце таблицы, а в разделе — на прежних местах.
            match self.enriched_rows() {
                Ok(words) => Ok(words),
                Err(error) => self.enriched_section().map_err(|_| error),
            }
        }
    }

    /// То же из файла любой версии. Файла нет — нет и слов; ошибка — они могут там быть, но не
    /// читаются.
    pub fn enriched_in(file: &str) -> io::Result<Vec<ProcedureTerms>> {
        match Tables::open(file) {
            Ok(tables) => tables.enriched(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(_) => {
                let version = version(&Pages::from_file(File::open(file)?)?)?;
                if version < FIRST_WITH_TERMS {
                    let text = format!("в версии {version} слова от модели лежат иначе");
                    return Err(io::Error::other(text));
                }
                read_enriched(file)
            }
        }
    }

    fn enriched_section(&self) -> io::Result<Vec<ProcedureTerms>> {
        let bytes = self.base.head.enriched.read(&self.base.pages)?;
        checked(take_enriched(&mut Reader::new(&bytes)))
    }

    fn enriched_rows(&self) -> io::Result<Vec<ProcedureTerms>> {
        let mut out = Vec::new();
        // По частям: слов от модели обычно намного меньше, чем строк в таблице.
        let count = self.terms_count();
        let mut start = 0;
        while start < count {
            let rows = self.slice::<ProcedureTerms>(start, PORTION.min(count - start))?;
            for row in rows {
                if row.is_enriched() {
                    out.push(row);
                }
            }
            start += PORTION;
        }
        Ok(out)
    }

    /// Есть ли слова от модели.
    pub fn has_enriched(&self) -> bool {
        // Пустой список занимает один байт.
        self.base.head.enriched.len > 1
    }

    /// Почему данные прочитаны не полностью; ответ по ним неполон.
    pub fn problem(&self) -> Option<&str> {
        self.problem.get().map(|text| text.as_str())
    }

    /// Значение, а при ошибке чтения — пустое; ошибка остаётся в `problem`.
    fn checked<T: Default>(&self, read: io::Result<T>) -> T {
        match read {
            Ok(value) => value,
            Err(error) => {
                let _ = self.problem.set(error.to_string());
                T::default()
            }
        }
    }

    // ── Номера строк ──────────────────────────────────────────────────────

    /// Сколько строк такого вида.
    pub fn count<T: Row>(&self) -> usize {
        self.counts[T::table()]
    }

    /// Участок, где лежит строка `number`, и её место в нём.
    fn place(&self, table: usize, number: usize) -> io::Result<(Run, usize)> {
        let segments = &self.segments[table];
        let after = segments.partition_point(|segment: &Segment| segment.at <= number);
        if after == 0 || number >= self.counts[table] {
            return Err(invalid("номер строки за пределами таблицы"));
        }
        let segment = segments[after - 1];
        Ok((segment.run, number - segment.at))
    }

    /// Строки `start..start + len` по файлам, в которых они лежат.
    pub(crate) fn pieces(&self, table: usize, start: usize, len: usize) -> Vec<Run> {
        let mut out = Vec::new();
        let end = start.saturating_add(len).min(self.counts[table]);
        let mut number = start;
        while number < end {
            let (run, inside) = match self.place(table, number) {
                Ok(place) => place,
                Err(_) => break,
            };
            let len = (run.len - inside).min(end - number);
            out.push(Run {
                is_new: run.is_new,
                start: run.start + inside,
                len,
            });
            number += len;
        }
        out
    }

    /// Номера среди всех строк для возрастающих номеров `rows` одного файла. Строк, которые
    /// заменены, среди них нет.
    fn renumber(&self, table: usize, is_new: bool, rows: &[usize], out: &mut Vec<usize>) {
        let segments = &self.segments[table];
        let mut at = 0;
        for row in rows {
            while at < segments.len() {
                let run = segments[at].run;
                if run.is_new == is_new && *row < run.start + run.len {
                    break;
                }
                at += 1;
            }
            if at == segments.len() {
                return;
            }
            let segment = segments[at];
            if *row >= segment.run.start {
                out.push(segment.at + (*row - segment.run.start));
            }
        }
    }

    /// Номера строк, которые лежат в словаре `lists` под ключом `key`, по возрастанию.
    fn numbers(&self, lists: &Lists, table: usize, key: &str) -> io::Result<Vec<usize>> {
        let base = &self.base;
        let rows = lists::find(base.lists(lists), &base.pages, key, base.counts[table])?;
        let changes = match &self.changes {
            Some(changes) => changes,
            None => return Ok(rows),
        };
        let mut out = Vec::with_capacity(rows.len());
        self.renumber(table, false, &rows, &mut out);
        let count = changes.counts[table];
        let rows = lists::find(changes.lists(lists), &changes.pages, key, count)?;
        self.renumber(table, true, &rows, &mut out);
        out.sort();
        Ok(out)
    }

    // ── Строки ────────────────────────────────────────────────────────────

    fn reader(&self, order: Order) -> RowReader<'_> {
        RowReader {
            tables: self,
            base: loader(&self.base, order),
            changes: match &self.changes {
                Some(changes) => Some(loader(changes, order)),
                None => None,
            },
        }
    }

    /// Прежние строки `start..start + len`.
    pub fn slice<T: Row>(&self, start: usize, len: usize) -> io::Result<Vec<T>> {
        let mut rows = self.reader(if len > MANY {
            Order::Whole
        } else {
            Order::Near
        });
        let mut out = Vec::with_capacity(len.min(self.counts[T::table()]));
        let mut number = start;
        while number < start.saturating_add(len) {
            out.push(rows.row::<T>(number)?);
            number += 1;
        }
        Ok(out)
    }

    /// Непустые синонимы объектов по полному имени. Остальные поля объектов велики, а нужны
    /// не всегда.
    pub fn synonyms(&self) -> io::Result<Vec<(String, String)>> {
        let table = MetadataObject::table();
        let mut rows = self.reader(Order::Whole);
        let mut out = Vec::new();
        let mut number = 0;
        while number < self.counts[table] {
            let name = rows.text(table, number, 0)?;
            let synonym = rows.text(table, number, 3)?;
            if let (Some(name), Some(synonym)) = (name, synonym) {
                if !synonym.is_empty() {
                    out.push((name, synonym));
                }
            }
            number += 1;
        }
        Ok(out)
    }

    pub(crate) fn load<T: Row>(&self) -> Vec<T> {
        self.checked(self.slice::<T>(0, self.counts[T::table()]))
    }

    fn listed<T: Row>(&self, lists: &Lists, key: &str) -> io::Result<Vec<T>> {
        let numbers = self.numbers(lists, T::table(), key)?;
        let mut out = Vec::with_capacity(numbers.len());
        if numbers.is_empty() {
            return Ok(out);
        }
        let mut rows = self.reader(Order::Near);
        for number in numbers {
            out.push(rows.row::<T>(number)?);
        }
        Ok(out)
    }

    /// Прямые рёбра из процедуры `<путь>::<Имя>` в порядке таблицы.
    pub fn edges_from(&self, key: &str) -> Vec<CallGraphEdge> {
        self.checked(self.listed(&Lists::Callers, key))
    }

    /// Прямые рёбра, привязанные к определению `<путь>::<Имя>`, в порядке таблицы.
    pub fn edges_to(&self, key: &str) -> Vec<CallGraphEdge> {
        self.checked(self.listed(&Lists::Callees, key))
    }

    /// Экспортные процедуры с именем `name` без учёта регистра в порядке таблицы.
    pub fn exports(&self, name: &str) -> Vec<ExportedProc> {
        let key = name.to_lowercase();
        self.checked(self.listed(&Lists::Exports, key.as_str()))
    }

    /// `direct_edge_files` по вызывающей и вызываемой процедуре, как в таблице оригинала.
    pub fn sorted_direct_edges(&self) -> &[DirectEdgeFile] {
        self.direct.get_or_init(|| {
            let mut rows = self.load::<DirectEdgeFile>();
            rows.sort_by(|a: &DirectEdgeFile, b: &DirectEdgeFile| {
                a.caller
                    .cmp(&b.caller)
                    .then_with(|| a.callee.cmp(&b.callee))
                    .then_with(|| a.source_file.cmp(&b.source_file))
            });
            rows
        })
    }

    // ── Слова процедур ────────────────────────────────────────────────────

    /// Слова всех процедур.
    pub fn terms(&self) -> &[ProcedureTerms] {
        self.terms.get_or_init(|| self.load())
    }

    /// У скольких процедур есть слова.
    pub fn terms_count(&self) -> usize {
        self.counts[ProcedureTerms::table()]
    }

    /// Троек символов во всех словах.
    pub fn trigrams_count(&self) -> u64 {
        self.last().head.total
    }

    /// Номера процедур, в словах которых есть тройка `trigram` в виде `fold`.
    pub fn with_trigram(&self, trigram: &str) -> Vec<usize> {
        self.checked(self.numbers(&Lists::Trigrams, ProcedureTerms::table(), trigram))
    }

    pub fn terms_reader(&self) -> TermsReader<'_> {
        TermsReader {
            rows: self.reader(Order::Scan),
        }
    }
}

/// Как строки будут читать: несколько соседних, таблицу подряд, подряд без повторов.
#[derive(Clone, Copy)]
enum Order {
    Near,
    Whole,
    Scan,
}

/// Столько строк слов держится в памяти, пока в таблице ищут слова от модели.
const PORTION: usize = 4096;

/// С такого числа строк выгоднее держать в памяти больше прочитанного.
const MANY: usize = 1000;

fn loader(part: &Part, order: Order) -> Loader<'_> {
    let (pages, layout) = (&part.pages, part.head.layout);
    match order {
        Order::Near => Loader::near(pages, layout),
        Order::Whole => Loader::whole(pages, layout),
        Order::Scan => Loader::scan(pages, layout),
    }
}

/// Читает строки по номерам, в каком бы файле они ни лежали.
struct RowReader<'a> {
    tables: &'a Tables,
    base: Loader<'a>,
    changes: Option<Loader<'a>>,
}

impl<'a> RowReader<'a> {
    /// Файл строки `number`, чтение из него и место строки в нём.
    fn find(
        &mut self,
        table: usize,
        number: usize,
    ) -> io::Result<(&'a Part, &mut Loader<'a>, usize)> {
        let (run, inside) = self.tables.place(table, number)?;
        let row = run.start + inside;
        if !run.is_new {
            return Ok((&self.tables.base, &mut self.base, row));
        }
        match (&self.tables.changes, &mut self.changes) {
            (Some(part), Some(loader)) => Ok((part, loader, row)),
            _ => Err(invalid("нет файла изменений")),
        }
    }

    fn row<T: Row>(&mut self, number: usize) -> io::Result<T> {
        let (part, loader, row) = self.find(T::table(), number)?;
        loader.row::<T>(part.head.tables[T::table()], row, number)
    }

    /// Одно текстовое поле строки.
    fn text(&mut self, table: usize, number: usize, column: usize) -> io::Result<Option<String>> {
        let (part, loader, row) = self.find(table, number)?;
        let cells = loader.cells(part.head.tables[table], widths()[table], row)?;
        match cells[column].checked_sub(1) {
            Some(text) => Ok(Some(loader.text(text)?)),
            None => Ok(None),
        }
    }
}

/// Читает слова процедур по номерам.
pub struct TermsReader<'a> {
    rows: RowReader<'a>,
}

impl TermsReader<'_> {
    pub fn row(&mut self, number: usize) -> ProcedureTerms {
        let row = self.rows.row(number);
        self.rows.tables.checked(row)
    }

    /// Только сами слова.
    pub fn terms(&mut self, number: usize) -> String {
        let text = self.rows.text(ProcedureTerms::table(), number, 1);
        self.rows.tables.checked(text).unwrap_or_default()
    }
}

impl PartialEq<BslData> for Tables {
    fn eq(&self, other: &BslData) -> bool {
        self.to_data() == *other
    }
}

/// Новый файл с незанятым именем: одновременные записи друг другу не мешают.
fn create_beside(file: &str) -> io::Result<(File, String)> {
    let mut attempt = 0;
    loop {
        let name = format!("{file}.{}-{attempt}.tmp", std::process::id());
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        match options.open(name.as_str()) {
            Ok(output) => return Ok((output, name)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists && attempt < 1000 => {
                attempt += 1;
            }
            Err(error) => return Err(error),
        }
    }
}
