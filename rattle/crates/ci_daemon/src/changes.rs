//! Файл изменений: чем индекс писателя новее файла `index.rattle`.
//!
//! Индекс пишется целиком, и на большой папке это секунды, поэтому после каждой правки
//! пишется только `index.rattle.changes`: файлы, изменившиеся с записи индекса, и имена
//! удалённых. Читатель накладывает их на индекс. Формат — тот же, что у индекса
//! (`ci_base::segment`), а пометка вместо корня папки содержит заголовок JSON:
//!
//! * `base` — отпечаток индекса, к которому относятся изменения;
//! * `from` — отпечатки прежних индекса и файла изменений, вместе равных индексу `base`:
//!   читатель, у которого они уже наложены, знает, что содержимое прежнее;
//! * `removed` — удалённые файлы.
//!
//! Отпечатком заканчивается файл индекса. Если `base` не совпадает с лежащим рядом
//! индексом, файл изменений относится к другому индексу и не действует.

use ci_base::index::{self, Index};
use ci_base::paths::{INDEX_FILE, data_file};
use ci_base::segment::Segment;
use ci_json::Json;
use std::fs::File;
use std::io;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::sync::Arc;
use std::time::Duration;

pub const CHANGES_FILE: &str = "index.rattle.changes";
const PRINT: usize = 32;

/// Сколько раз ждать, пока писатель закончит пару «индекс и файл изменений».
const ATTEMPTS: usize = 5;
const PAUSE: Duration = Duration::from_millis(20);

/// Отпечатки индекса и файла изменений; пустая строка — файла нет.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Version {
    pub index: String,
    pub changes: String,
}

/// Заголовок файла изменений.
#[derive(Debug, Clone, Default)]
pub struct Header {
    pub base: String,
    pub from: Option<Version>,
    pub removed: Vec<String>,
}

/// Признаки, по которым видно, что файл подменили.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stamp {
    inode: u64,
    size: u64,
    seconds: i64,
    nanos: i64,
}

/// Какой была пара файлов, основа и изменения к ней, сразу после записи: по этому писатель
/// видит, что их удалили, урезали или заменили. Номера файлов не сравниваются: у некоторых
/// сетевых ФС они непостоянны.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Placed {
    base: Option<(u64, i64, i64)>,
    changes: Option<(u64, i64, i64)>,
}

fn mark(path: &str) -> Option<(u64, i64, i64)> {
    let stamp = stamp(path)?;
    Some((stamp.size, stamp.seconds, stamp.nanos))
}

impl Placed {
    pub fn of(base: &str, changes: &str) -> Placed {
        Placed {
            base: mark(base),
            changes: mark(changes),
        }
    }
}

pub fn index_file(root: &str) -> String {
    data_file(root, INDEX_FILE)
}

pub fn changes_file(root: &str) -> String {
    data_file(root, CHANGES_FILE)
}

/// `None` — файла нет или он недоступен.
pub fn stamp(path: &str) -> Option<Stamp> {
    match std::fs::metadata(path) {
        Ok(meta) => Some(Stamp {
            inode: meta.ino(),
            size: meta.len(),
            seconds: meta.mtime(),
            nanos: meta.mtime_nsec(),
        }),
        Err(_) => None,
    }
}

/// Отпечаток открытого индекса.
pub fn print_of(segment: &Segment) -> String {
    text_of(&segment.print())
}

fn text_of(print: &[u8; PRINT]) -> String {
    let mut text = String::new();
    for byte in print {
        text.push_str(format!("{byte:02x}").as_str());
    }
    text
}

/// Отпечаток файла, не открывая индекс.
fn fingerprint(path: &str) -> io::Result<String> {
    let file = File::open(path)?;
    let size = file.metadata()?.len();
    let mut print = [0u8; PRINT];
    if size >= PRINT as u64 {
        file.read_exact_at(&mut print, size - PRINT as u64)?;
    }
    Ok(text_of(&print))
}

fn note_of(header: &Header) -> String {
    let from = match &header.from {
        Some(version) => Json::Array(vec![
            Json::text(version.index.as_str()),
            Json::text(version.changes.as_str()),
        ]),
        None => Json::Null,
    };
    let mut removed = Vec::new();
    for path in &header.removed {
        removed.push(Json::text(path.as_str()));
    }
    Json::Object(vec![
        ("base".to_string(), Json::text(header.base.as_str())),
        ("from".to_string(), from),
        ("removed".to_string(), Json::Array(removed)),
    ])
    .to_text()
}

fn header_of(note: &str) -> Option<Header> {
    let json = Json::parse(note).ok()?;
    let mut header = Header {
        base: json.get("base")?.as_str()?.to_string(),
        ..Header::default()
    };
    if let Some(pair) = json.get("from")?.as_array() {
        header.from = Some(Version {
            index: pair.first()?.as_str()?.to_string(),
            changes: pair.get(1)?.as_str()?.to_string(),
        });
    }
    for path in json.get("removed")?.as_array()? {
        header.removed.push(path.as_str()?.to_string());
    }
    Some(header)
}

/// Пишет файл изменений после индекса с отпечатком `base`.
pub fn write(
    root: &str,
    base: &str,
    from: Option<Version>,
    changes: &index::Changes,
) -> io::Result<Arc<Segment>> {
    let header = Header {
        base: base.to_string(),
        from,
        removed: changes.removed.clone(),
    };
    ci_index::write_changes(
        changes,
        note_of(&header).as_str(),
        changes_file(root).as_str(),
    )
}

/// Открывает файл изменений. `None` — его нет.
///
/// # Ошибки
///
/// Файл не читается. Молча забыть о нём нельзя: без него ответы были бы по старому индексу.
fn read(root: &str) -> io::Result<Option<(Header, Segment)>> {
    let path = changes_file(root);
    let segment = match ci_index::open(path.as_str()) {
        Ok(segment) => segment,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    match header_of(segment.note()) {
        Some(header) => Ok(Some((header, segment))),
        None => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{path}: не читается заголовок; индекс нужно построить заново"),
        )),
    }
}

/// Индекс с диска вместе с наложенными изменениями.
pub struct Loaded {
    pub index: Index,
    pub version: Version,
    /// `from` из файла изменений, пока сами изменения пусты.
    pub from: Option<Version>,
}

/// Открывает индекс вместе с его файлом изменений. `known` — уже открытый основной слой:
/// если на диске лежит он же, второй раз его не читают.
///
/// # Ошибки
///
/// Индекса нет или один из файлов не читается.
pub fn open(root: &str, known: Option<Arc<Segment>>) -> io::Result<Loaded> {
    let path = index_file(root);
    let mut known = known;
    let mut attempt = 0;
    loop {
        attempt += 1;
        let base = match known {
            Some(base) if fingerprint(path.as_str())? == print_of(&base) => base,
            _ => Arc::new(ci_index::open(path.as_str())?),
        };
        let print = print_of(&base);
        let (header, changes) = match read(root)? {
            Some((header, changes)) if header.base == print => (header, Some(changes)),
            // Индекс уже новый, а файл изменений ещё прежний: писатель вот-вот допишет.
            // Или наоборот: индекс сменился, пока открывали файл изменений.
            Some(_) if attempt < ATTEMPTS => {
                known = Some(base);
                std::thread::sleep(PAUSE);
                continue;
            }
            _ => (Header::default(), None),
        };
        let mut version = Version {
            index: print,
            changes: String::new(),
        };
        // Корень берётся не из файла: папку могли перенести вместе с индексом.
        let root = root.to_string();
        let changes = match changes {
            Some(changes) => changes,
            None => {
                return Ok(Loaded {
                    index: Index::new(root, base, None, &[]),
                    version,
                    from: None,
                });
            }
        };
        version.changes = print_of(&changes);
        let is_empty = changes.files().is_empty() && header.removed.is_empty();
        return Ok(Loaded {
            index: Index::new(root, base, Some(Arc::new(changes)), &header.removed),
            version,
            from: if is_empty { header.from } else { None },
        });
    }
}

/// Открывает индекс в первый раз.
pub fn load(root: &str) -> io::Result<Loaded> {
    open(root, None)
}
