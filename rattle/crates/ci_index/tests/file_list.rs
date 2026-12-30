//! Лёгкий список файлов рядом с индексом: им пользуется хук.

use ci_base::index::{FileEntry, Index};
use ci_index::file_list::{FileList, Listed};
use ci_index::{file_list_path, save};
use common::Folder;

mod common;

fn entry(path: &str, mtime: i64, oversize: bool, also_text: bool) -> FileEntry {
    FileEntry {
        path: path.to_string(),
        mtime,
        oversize,
        also_text,
        ..FileEntry::default()
    }
}

fn sample() -> Index {
    let files = vec![
        entry("big.c", 10, true, true),
        entry("big.py", 20, true, false),
        entry("src/main.rs", -5, false, false),
        entry("Документы/Заказ.bsl", 40, false, false),
    ];
    Index::build("/x".to_string(), files)
}

#[test]
fn finds_every_file_and_nothing_else() {
    let folder = Folder::new();
    let file = folder.path("index.rattle");
    let index = sample();
    save(&index, &file).unwrap();
    let list = FileList::open(&file_list_path(&file)).unwrap();
    for (path, is_served, mtime) in [
        ("big.c", true, 10),
        ("big.py", false, 20),
        ("src/main.rs", true, -5),
        ("Документы/Заказ.bsl", true, 40),
    ] {
        assert_eq!(
            list.find(path).unwrap(),
            Some(Listed { is_served, mtime }),
            "{path}"
        );
    }
    for path in ["", "a", "big", "big.c/", "src", "src/main.rs2", "яяя"] {
        assert_eq!(list.find(path).unwrap(), None, "{path}");
    }
}

#[test]
fn empty_index_has_an_empty_list() {
    let folder = Folder::new();
    let file = folder.path("index.rattle");
    save(&Index::default(), &file).unwrap();
    let list = FileList::open(&file_list_path(&file)).unwrap();
    assert_eq!(list.find("a").unwrap(), None);
}

/// После нового сохранения список описывает новый индекс, а временных файлов не остаётся.
#[test]
fn list_follows_the_index() {
    let folder = Folder::new();
    let file = folder.path("index.rattle");
    save(&sample(), &file).unwrap();
    let files = vec![entry("other.rs", 1, false, false)];
    save(&Index::build("/x".to_string(), files), &file).unwrap();
    let list = FileList::open(&file_list_path(&file)).unwrap();
    assert_eq!(list.find("big.c").unwrap(), None);
    assert!(list.find("other.rs").unwrap().is_some());
    let mut names: Vec<String> = std::fs::read_dir(folder.path("."))
        .unwrap()
        .map(|item| item.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["index.rattle", "index.rattle.files"]);
}

/// Индекс не записался — старый список не должен выдавать себя за новый.
#[test]
fn failed_save_leaves_no_list() {
    let folder = Folder::new();
    let file = folder.path("index.rattle");
    save(&sample(), &file).unwrap();
    std::fs::remove_file(&file).unwrap();
    // Папка на месте индекса: переименовать поверх неё нельзя.
    std::fs::create_dir_all(format!("{file}/занято")).unwrap();
    assert!(save(&sample(), &file).is_err());
    assert!(!std::path::Path::new(&file_list_path(&file)).exists());
}

/// Обрезанный или испорченный список даёт ошибку, а не чужой ответ и не панику.
#[test]
fn damaged_list_never_lies() {
    let folder = Folder::new();
    let file = folder.path("index.rattle");
    save(&sample(), &file).unwrap();
    let path = file_list_path(&file);
    let good = std::fs::read(&path).unwrap();
    let names = [
        "big.c",
        "big.py",
        "src/main.rs",
        "Документы/Заказ.bsl",
        "zzz",
    ];
    let list = FileList::open(&path).unwrap();
    let wanted = names.map(|name| list.find(name).unwrap());
    let probe = |bytes: &[u8]| {
        std::fs::write(&path, bytes).unwrap();
        let mut errors = 0;
        match FileList::open(&path) {
            Ok(list) => {
                for (name, wanted) in names.iter().zip(&wanted) {
                    match list.find(name) {
                        Ok(found) => assert_eq!(found, *wanted, "{name}"),
                        Err(_) => errors += 1,
                    }
                }
            }
            Err(_) => errors += 1,
        }
        assert!(errors > 0 || bytes == good.as_slice());
    };
    for length in 0..good.len() {
        probe(&good[..length]);
    }
    for at in 0..good.len() {
        for value in [0, 1, 0x7F, 0x80, 0xFF] {
            let mut bytes = good.clone();
            bytes[at] = value;
            probe(&bytes);
        }
    }
}
