//! Запись файла `index` нового рабочего дерева.

use crate::checkout::Written;
use crate::tree::{Folder, Tree};
use ci_git::sha1::Sha1;
use std::fs::Metadata;
use std::os::unix::fs::MetadataExt;

/// Есть ли второе слово признаков; оно бывает только в версии 3.
const EXTENDED: u16 = 0x4000;
/// Во втором слове: файла на диске нет, и это не удаление.
const SKIPPED: u16 = 0x4000;
/// Длина имени, которая уже не помещается в запись.
const LONG_NAME: usize = 0xfff;

fn put(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_be_bytes());
}

/// Числа о файле; от каждого остаются младшие 32 бита.
fn put_stat(out: &mut Vec<u8>, meta: Option<&Metadata>, mode: u32) {
    let numbers = match meta {
        Some(meta) => [
            meta.ctime() as u32,
            meta.ctime_nsec() as u32,
            meta.mtime() as u32,
            meta.mtime_nsec() as u32,
            meta.dev() as u32,
            meta.ino() as u32,
            mode,
            meta.uid(),
            meta.gid(),
            meta.size() as u32,
        ],
        None => [0, 0, 0, 0, 0, 0, mode, 0, 0, 0],
    };
    for number in numbers {
        put(out, number);
    }
}

pub fn encode(tree: &Tree, written: &Written) -> Vec<u8> {
    let mut has_skipped = false;
    for meta in &written.meta {
        has_skipped = has_skipped || meta.is_none();
    }
    let mut out: Vec<u8> = Vec::new();
    out.extend_from_slice(b"DIRC");
    put(&mut out, if has_skipped { 3 } else { 2 });
    put(&mut out, tree.files.len() as u32);
    for at in 0..tree.files.len() {
        let file = &tree.files[at];
        let meta = written.meta[at].as_ref();
        let start = out.len();
        put_stat(&mut out, meta, file.mode);
        out.extend_from_slice(&file.oid.bytes);
        let length = file.path.len().min(LONG_NAME) as u16;
        if meta.is_some() {
            out.extend_from_slice(&length.to_be_bytes());
        } else {
            out.extend_from_slice(&(length | EXTENDED).to_be_bytes());
            out.extend_from_slice(&SKIPPED.to_be_bytes());
        }
        out.extend_from_slice(file.path.as_bytes());
        // За именем от одного до восьми нулей: записи выровнены на восемь байт.
        let end = start + ((out.len() - start) / 8 + 1) * 8;
        out.resize(end, 0);
    }
    let mut folders: Vec<u8> = Vec::new();
    put_folder(&mut folders, &tree.root);
    out.extend_from_slice(b"TREE");
    put(&mut out, folders.len() as u32);
    out.extend_from_slice(&folders);
    let mut sha = Sha1::new();
    sha.update(&out);
    out.extend_from_slice(&sha.finish().bytes);
    out
}

fn put_folder(out: &mut Vec<u8>, folder: &Folder) {
    out.extend_from_slice(&folder.name);
    out.push(0);
    out.extend_from_slice(format!("{} {}\n", folder.files, folder.folders.len()).as_bytes());
    out.extend_from_slice(&folder.oid.bytes);
    for inner in &folder.folders {
        put_folder(out, inner);
    }
}
