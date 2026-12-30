//! Индекс порта для сверки хука.
//!
//! `guard-index convert index.db index.rattle ПАПКА` — из базы оригинала: состав, предел размера
//!   и mtime у обеих программ заведомо одинаковы;
//! `guard-index build ПАПКА index.rattle` — самим `ci_index`.

use ci_base::index::{Category, FileEntry, Index};
use rusqlite::{Connection, OpenFlags};

const QUERY: &str = "SELECT f.path, f.language, f.content_hash, f.file_size, f.mtime, f.indexed_at, \
     f.lines_total, t.content_blob, t.file_id IS NOT NULL, c.content_blob, c.oversize FROM files f \
     LEFT JOIN text_contents t ON t.file_id = f.id LEFT JOIN file_contents c ON c.file_id = f.id";

fn convert(base: &str, root: &str) -> Index {
    let base = Connection::open_with_flags(base, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let mut query = base.prepare(QUERY).unwrap();
    let mut rows = query.query([]).unwrap();
    let mut files = Vec::new();
    while let Some(row) = rows.next().unwrap() {
        let text: Option<Vec<u8>> = row.get(7).unwrap();
        let code: Option<Vec<u8>> = row.get(9).unwrap();
        let is_text: bool = row.get(8).unwrap();
        let oversize: Option<i64> = row.get(10).unwrap();
        let content = match text.or(code) {
            Some(packed) => String::from_utf8(zstd::decode_all(&packed[..]).unwrap()).unwrap(),
            None => String::new(),
        };
        files.push(FileEntry {
            path: row.get(0).unwrap(),
            language: row.get(1).unwrap(),
            category: if oversize.is_some() { Category::Code } else { Category::Text },
            also_text: is_text && oversize.is_some(),
            content_hash: row.get(2).unwrap(),
            size: row.get::<_, Option<i64>>(3).unwrap().unwrap_or(0),
            mtime: row.get::<_, Option<i64>>(4).unwrap().unwrap_or(0),
            indexed_at: row.get(5).unwrap(),
            lines_total: row.get::<_, i64>(6).unwrap() as usize,
            oversize: oversize.is_some_and(|value| value != 0),
            content,
            ..FileEntry::default()
        });
    }
    Index::build(root.to_string(), files)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (index, file) = match args[1].as_str() {
        "convert" => (convert(&args[2], &args[4]), &args[3]),
        "build" => {
            let options = ci_index::default_options();
            (ci_index::build_index(&args[2], &options).unwrap(), &args[3])
        }
        other => panic!("неизвестная команда {other}"),
    };
    ci_index::save(&index, file).unwrap();
}
