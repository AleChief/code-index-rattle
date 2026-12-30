//! Репозиторий, собранный в тесте побайтно: отдельные объекты и pack без сжатия.
#![allow(dead_code)]

use super::Folder;
use ci_git::inflate::adler32;
use ci_git::oid::Oid;
use ci_git::sha1::{Sha1, object_id};

/// Поток zlib из несжатых блоков.
pub fn stored(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let count = data.len().div_ceil(65_535).max(1);
    for number in 0..count {
        let from = number * 65_535;
        let part = &data[from..data.len().min(from + 65_535)];
        out.push(u8::from(number + 1 == count));
        out.extend_from_slice(&(part.len() as u16).to_le_bytes());
        out.extend_from_slice(&(!(part.len() as u16)).to_le_bytes());
        out.extend_from_slice(part);
    }
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

pub fn loose_name(oid: &Oid) -> String {
    let hex = oid.to_hex();
    format!("objects/{}/{}", &hex[..2], &hex[2..])
}

/// Пустой репозиторий с веткой main в папке `name`.
pub fn init(folder: &Folder, name: &str) {
    folder.write(&format!("{name}/HEAD"), b"ref: refs/heads/main\n");
    let config = "[core]\n\trepositoryformatversion = 0\n\tbare = false\n";
    folder.write(&format!("{name}/config"), config.as_bytes());
    for part in ["objects/info", "objects/pack", "refs/heads", "refs/tags"] {
        std::fs::create_dir_all(folder.path.join(name).join(part)).unwrap();
    }
}

/// Записывает отдельный объект; имя вычисляется по настоящему содержимому.
pub fn loose(folder: &Folder, git: &str, kind: &str, data: &[u8]) -> Oid {
    let oid = object_id(kind, data);
    let mut whole = format!("{kind} {}\0", data.len()).into_bytes();
    whole.extend_from_slice(data);
    folder.write(&format!("{git}/{}", loose_name(&oid)), &stored(&whole));
    oid
}

pub fn tree_data(entries: &[(&str, &str, Oid)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (mode, name, oid) in entries {
        out.extend_from_slice(format!("{mode} {name}\0").as_bytes());
        out.extend_from_slice(&oid.bytes);
    }
    out
}

pub fn commit_data(tree: &Oid, parents: &[Oid], time: u64, subject: &str) -> Vec<u8> {
    let mut out = format!("tree {}\n", tree.to_hex());
    for parent in parents {
        out.push_str(&format!("parent {}\n", parent.to_hex()));
    }
    out.push_str(&format!("author А <a@b> {time} +0300\n"));
    out.push_str(&format!("committer К <a@b> {time} +0300\n\n{subject}\n"));
    out.into_bytes()
}

pub fn branch(folder: &Folder, git: &str, name: &str, oid: &Oid) {
    let line = format!("{}\n", oid.to_hex());
    folder.write(&format!("{git}/refs/heads/{name}"), line.as_bytes());
}

/// Запись pack до сжатых данных: вид, размер и, у дельты, ссылка на основу.
pub enum Link {
    None,
    Offset(u64),
    Named(Oid),
}

pub fn entry(kind: u8, size: usize, link: Link, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = size >> 4;
    let mut byte = kind << 4 | (size & 15) as u8;
    while rest > 0 {
        out.push(byte | 0x80);
        byte = (rest & 0x7f) as u8;
        rest >>= 7;
    }
    out.push(byte);
    match link {
        Link::None => {}
        Link::Offset(back) => {
            let mut bytes = vec![(back & 0x7f) as u8];
            let mut rest = back >> 7;
            while rest > 0 {
                rest -= 1;
                bytes.push((rest & 0x7f) as u8 | 0x80);
                rest >>= 7;
            }
            bytes.reverse();
            out.extend_from_slice(&bytes);
        }
        Link::Named(base) => out.extend_from_slice(&base.bytes),
    }
    out.extend_from_slice(&stored(data));
    out
}

/// Дельта: длины основы и результата, затем команды.
pub fn delta(base: usize, result: usize, commands: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for size in [base, result] {
        let mut rest = size;
        while rest > 127 {
            out.push((rest & 0x7f) as u8 | 0x80);
            rest >>= 7;
        }
        out.push(rest as u8);
    }
    out.extend_from_slice(commands);
    out
}

fn trailer(data: &mut Vec<u8>) -> Oid {
    let mut sum = Sha1::new();
    sum.update(data);
    let sum = sum.finish();
    data.extend_from_slice(&sum.bytes);
    sum
}

/// Пишет pack и его индекс. Имена объектов задаёт вызывающий: они могут не совпадать с
/// содержимым.
pub fn pack(folder: &Folder, git: &str, name: &str, entries: &[(Oid, Vec<u8>)]) {
    let mut data = b"PACK\0\0\0\x02".to_vec();
    data.extend_from_slice(&(entries.len() as u32).to_be_bytes());
    let mut places = Vec::new();
    for (oid, body) in entries {
        places.push((*oid, data.len() as u32));
        data.extend_from_slice(body);
    }
    let sum = trailer(&mut data);
    places.sort_by(|a, b| a.cmp(b));
    let mut index = b"\xfftOc\0\0\0\x02".to_vec();
    for first in 0..256usize {
        let count = places
            .iter()
            .filter(|p| p.0.bytes[0] as usize <= first)
            .count();
        index.extend_from_slice(&(count as u32).to_be_bytes());
    }
    for (oid, _) in &places {
        index.extend_from_slice(&oid.bytes);
    }
    index.extend_from_slice(&vec![0; places.len() * 4]);
    for (_, offset) in &places {
        index.extend_from_slice(&offset.to_be_bytes());
    }
    index.extend_from_slice(&sum.bytes);
    trailer(&mut index);
    folder.write(&format!("{git}/objects/pack/pack-{name}.pack"), &data);
    folder.write(&format!("{git}/objects/pack/pack-{name}.idx"), &index);
}

/// Репозиторий с двумя коммитами из заданных файлов: старая и новая версия.
pub fn two_versions(folder: &Folder, git: &str, old: &[(&str, &[u8])], new: &[(&str, &[u8])]) {
    init(folder, git);
    let mut parents = Vec::new();
    let versions = [
        ("первый", 1_577_862_000, old),
        ("второй", 1_577_948_400, new),
    ];
    for (subject, time, files) in versions {
        let mut entries = Vec::new();
        for (name, data) in files {
            entries.push(("100644", *name, loose(folder, git, "blob", data)));
        }
        entries.sort_by(|a, b| a.1.cmp(b.1));
        let tree = loose(folder, git, "tree", &tree_data(&entries));
        let commit = commit_data(&tree, &parents, time, subject);
        parents = vec![loose(folder, git, "commit", &commit)];
    }
    branch(folder, git, "main", &parents[0]);
}
