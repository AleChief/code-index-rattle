//! Данные 1С в файле `bsl.rattle` или в таком же участке памяти.
//!
//! В памяти держится только оглавление. Строки графа по адресу процедуры, экспортные
//! процедуры по имени и слова по тройкам символов читаются с диска по одной, таблица
//! целиком — при первом обращении к ней.
//!
//! Файл лежит на страницах `ci_words::pages`: у каждой своя сумма. Порядок: сигнатура и
//! версия, слова от модели, список файлов не из индекса, участки таблиц, строки и их
//! смещения, таблицы, словари, оглавление. Таблица — строки одинаковой ширины, по четыре
//! байта на поле, а вместо текста — номер строки: пути и имена процедур повторяются десятки
//! раз.
//!
//! После правки `bsl.rattle` не переписывается: рядом появляется `bsl.rattle.changes` в том же
//! формате, где лежат только новые строки и участки, из которых складывается каждая таблица.
//! Номера строк снаружи общие, поэтому читатель разницы не видит. См. `Patch`.
//!
//! Слова от модели стоят денег, а таблицы строятся заново за секунды. Поэтому место
//! слов — первое поле оглавления, и вид их раздела от версии к версии не меняется: их читают
//! и из файла, таблицы которого уже не годятся.

mod lists;
mod loader;
mod part;
mod patch;
mod range;
mod rows;
mod tables;
mod writer;

use ci_base::hash::sha256;
use ci_bsl_base::{BslData, ProcedureTerms};
use ci_words::bytes::{Read, Reader, put_number, put_size, put_text};
use ci_words::dictionary::checked;
use ci_words::pages::Pages;
pub use patch::Patch;
use range::Range;
pub use rows::Row;
use std::fs::File;
use std::io;
pub use tables::{Tables, changes_file};
pub use writer::{build, fold};

pub type Hash = [u8; 32];

const SIGNATURE: [u8; 8] = *b"CI-BSLDT";

/// Увеличивать при изменении формата и при изменении любого правила сбора в
/// `ci_bsl_meta`, `ci_bsl_parts` и `ci_bsl_graph`: по файлам репозитория такой
/// перемены не видно, и без новой версии останутся старые данные.
pub const FORMAT_VERSION: u32 = 10;

/// С этой версии слова от модели лежат там, где сейчас.
const FIRST_WITH_TERMS: u32 = 3;

/// Сигнатура и версия.
const HEADER: usize = 12;

/// Файл не из индекса, от которого зависят данные.
#[derive(Debug, Clone, PartialEq)]
pub struct Side {
    pub path: String,
    pub size: u64,
    /// Наносекунды Unix.
    pub mtime: u64,
    /// Когда посчитан `hash`, секунды Unix.
    pub read_at: u64,
    pub hash: Hash,
}

fn put_sides(out: &mut Vec<u8>, sides: &[Side]) {
    put_size(out, sides.len());
    for side in sides {
        put_text(out, side.path.as_str());
        put_number(out, side.size);
        put_number(out, side.mtime);
        put_number(out, side.read_at);
        out.extend_from_slice(&side.hash);
    }
}

fn take_sides(reader: &mut Reader) -> Read<Vec<Side>> {
    let count = reader.count(4 + 32)?;
    let mut sides: Vec<Side> = Vec::with_capacity(count);
    while sides.len() < count {
        let mut side = Side {
            path: reader.string()?,
            size: reader.number()?,
            mtime: reader.number()?,
            read_at: reader.number()?,
            hash: [0; 32],
        };
        side.hash.copy_from_slice(reader.take(32)?);
        // Список ищут двоичным поиском.
        if let Some(last) = sides.last() {
            if last.path >= side.path {
                return Err("пути повторяются или идут не по порядку");
            }
        }
        sides.push(side);
    }
    Ok(sides)
}

fn put_enriched(out: &mut Vec<u8>, enriched: &[ProcedureTerms]) {
    put_size(out, enriched.len());
    for row in enriched {
        put_text(out, row.proc_key.as_str());
        put_text(out, row.terms.as_str());
        put_text(out, row.signature.as_str());
    }
}

fn take_enriched(reader: &mut Reader) -> Read<Vec<ProcedureTerms>> {
    let count = reader.count(3)?;
    let mut enriched = Vec::with_capacity(count);
    while enriched.len() < count {
        enriched.push(ProcedureTerms {
            proc_key: reader.text()?.into(),
            terms: reader.text()?.into(),
            signature: reader.text()?.into(),
        });
    }
    Ok(enriched)
}

/// Слова от модели из файла любой версии, даже если таблицы в нём уже не годятся.
fn read_enriched(file: &str) -> io::Result<Vec<ProcedureTerms>> {
    let pages = Pages::from_file(File::open(file)?)?;
    if version(&pages)? < FIRST_WITH_TERMS {
        return Ok(Vec::new());
    }
    let head = pages.head()?;
    let range = checked(Range::take(&mut Reader::new(&head)))?;
    checked(take_enriched(&mut Reader::new(&range.read(&pages)?)))
}

fn version(pages: &Pages) -> io::Result<u32> {
    let start = pages.read(0, HEADER)?;
    if start[..8] != SIGNATURE {
        return checked(Err("это не файл данных 1С"));
    }
    Ok(u32::from_le_bytes([
        start[8], start[9], start[10], start[11],
    ]))
}

/// То же, что `build`, из готовых таблиц: слова процедур другие, остальное прежнее.
pub fn with_terms(tables: &Tables, sides: &[Side], terms: &[ProcedureTerms]) -> io::Result<Tables> {
    let data: BslData = tables.to_data();
    if let Some(problem) = tables.problem() {
        return Err(io::Error::other(problem));
    }
    build(&data, terms, &tables.digest(), sides)
}

fn print(bytes: &[u8]) -> [u8; 32] {
    sha256(bytes)
}
