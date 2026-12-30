//! Сохранение и чтение, в том числе испорченного файла.

use ci_base::index::{FileEntry, Index};
use ci_base::segment::{Names, Texts};
use ci_index::{FORMAT_VERSION, load, save};
use common::{Folder, Random, entries};
use sample::{index, put, respoil};
use std::io::ErrorKind;

mod common;
#[path = "common/sample.rs"]
mod sample;

/// Ошибка обязана быть понятной: назван файл и сказано, что делать.
fn assert_rejected(file: &str, bytes: &[u8], about: &str) -> String {
    put(file, bytes);
    let error = match load(file) {
        Ok(_) => panic!("прочитан испорченный файл: {about}"),
        Err(error) => error,
    };
    assert_eq!(error.kind(), ErrorKind::InvalidData, "{about}");
    let message = error.to_string();
    assert!(
        message.starts_with(file) && message.contains("построить заново"),
        "{message}"
    );
    message
}

/// Порча видна либо при открытии, либо при чтении задетого места.
fn assert_noticed(file: &str, bytes: &[u8], about: &str) {
    put(file, bytes);
    if let Ok(index) = load(file) {
        assert!(index.base().unwrap().verify().is_err(), "{about}");
        let mut is_seen = false;
        for at in 0..index.files.len() {
            is_seen = is_seen || index.entry(at).is_err();
        }
        index.select(Names::Functions, "", &|_| true);
        index.matches(Texts::Files, &["текст".to_string()], true);
        assert!(
            is_seen || index.problem().is_some() || index.files.len() == 3,
            "{about}"
        );
    }
}

#[test]
fn round_trip() {
    let folder = Folder::new();
    let file = folder.path("новая папка/index");
    for index in [
        index(),
        Index::default(),
        Index::build("/x".to_string(), Vec::new()),
    ] {
        save(&index, &file).unwrap();
        let loaded = load(&file).unwrap();
        assert_eq!(loaded.root, index.root);
        assert_eq!(entries(&loaded), entries(&index));
        // Один индекс — одни и те же байты.
        let bytes = std::fs::read(&file).unwrap();
        save(&loaded, &file).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), bytes);
    }
}

#[test]
fn every_truncation_is_rejected() {
    let folder = Folder::new();
    let file = folder.path("index");
    save(&index(), &file).unwrap();
    let bytes = std::fs::read(&file).unwrap();
    for len in 0..bytes.len() {
        assert_rejected(&file, &bytes[..len], &format!("длина {len}"));
    }
    let mut longer = bytes.clone();
    longer.push(0);
    assert_rejected(&file, &longer, "лишний байт");
}

#[test]
fn every_flipped_byte_is_noticed() {
    let folder = Folder::new();
    let file = folder.path("index");
    save(&index(), &file).unwrap();
    let bytes = std::fs::read(&file).unwrap();
    let mut random = Random(11);
    for at in 0..bytes.len() {
        let mut broken = bytes.clone();
        broken[at] ^= 1 + random.below(255) as u8;
        assert_noticed(&file, &broken, &format!("байт {at}"));
    }
    for round in 0..2000 {
        let mut broken = bytes.clone();
        for _ in 0..1 + random.below(20) {
            let at = random.below(broken.len());
            broken[at] = random.next() as u8;
        }
        if broken != bytes {
            assert_noticed(&file, &broken, &format!("проход {round}"));
        }
    }
}

/// Верные суммы над негодными данными: проверяется сам разбор.
#[test]
fn damage_under_valid_sums_never_panics() {
    let folder = Folder::new();
    let file = folder.path("index");
    save(&index(), &file).unwrap();
    let bytes = std::fs::read(&file).unwrap();
    let mut random = Random(13);
    let (mut accepted, mut rejected) = (0, 0);
    for _ in 0..30_000 {
        let broken = respoil(&bytes, &mut |data| {
            for _ in 0..1 + random.below(3) {
                let at = 12 + random.below(data.len() - 12);
                match random.below(4) {
                    0 => data[at] = random.next() as u8,
                    1 => data[at] = [0, 1, 0x7F, 0x80, 0xFF][random.below(5)],
                    2 => data.insert(at, random.next() as u8),
                    _ => drop(data.remove(at)),
                }
            }
        });
        put(&file, &broken);
        match load(&file) {
            // Подмена буквы даёт другой, но целый индекс.
            Ok(index) => {
                accepted += 1;
                let mut is_whole = true;
                for at in 0..index.files.len() {
                    is_whole = is_whole && index.entry(at).is_ok();
                }
                // Не каждый раз: `save` ждёт диска.
                if is_whole && accepted % 20 == 0 {
                    let wanted = entries(&index);
                    save(&index, &file).unwrap();
                    assert_eq!(entries(&load(&file).unwrap()), wanted);
                }
            }
            Err(error) => {
                rejected += 1;
                assert_eq!(error.kind(), ErrorKind::InvalidData);
            }
        }
    }
    println!("принято {accepted}, отвергнуто {rejected}");
    assert!(accepted > 1000 && rejected > 1000);
}

#[test]
fn messages_name_the_cause() {
    let folder = Folder::new();
    let file = folder.path("index");
    save(&index(), &file).unwrap();
    let bytes = std::fs::read(&file).unwrap();
    assert!(assert_rejected(&file, b"", "").contains("не файл индекса"));
    assert!(assert_rejected(&file, b"SQLite format 3\0", "").contains("не файл индекса"));
    assert!(assert_rejected(&file, &bytes[..11], "").contains("оборван"));
    // Индекс прежнего вида: такая же сигнатура, версия 1, данные и SHA-256 в конце.
    let mut old = bytes[..200].to_vec();
    old[8..12].copy_from_slice(&1u32.to_le_bytes());
    assert!(assert_rejected(&file, &old, "").contains("версия индекса 1, а нужна"));
    let mut other = bytes.clone();
    other[8..12].copy_from_slice(&(FORMAT_VERSION + 1).to_le_bytes());
    let message = assert_rejected(&file, &other, "");
    assert!(
        message.contains(&format!("версия индекса {}", FORMAT_VERSION + 1)),
        "{message}"
    );
    let missing = load(&folder.path("нет")).err().unwrap();
    assert_eq!(missing.kind(), ErrorKind::NotFound);
}

#[test]
fn failed_save_keeps_the_old_file() {
    let folder = Folder::new();
    let file = folder.path("index");
    save(&index(), &file).unwrap();
    let before = std::fs::read(&file).unwrap();
    // Испорчена страница: переписать такой индекс нельзя, и прежний файл остаётся.
    let mut files = entries(&index());
    files[0].content = "x".repeat(20_000);
    let path = folder.path("broken");
    save(&Index::build(String::new(), files), &path).unwrap();
    let mut broken = std::fs::read(&path).unwrap();
    broken[100] ^= 1;
    put(&path, &broken);
    std::fs::remove_file(folder.path("broken.files")).unwrap();
    let broken = load(&folder.path("broken")).unwrap();
    assert!(save(&broken, &file).is_err());
    assert_eq!(std::fs::read(&file).unwrap(), before);
    std::fs::remove_file(folder.path("broken")).unwrap();

    // Переименовать поверх каталога нельзя: временный файл за собой убран.
    folder.write("dir/index/x", b"");
    assert!(save(&index(), &folder.path("dir/index")).is_err());
    let mut names = Vec::new();
    for item in std::fs::read_dir(folder.root.join("dir")).unwrap() {
        names.push(item.unwrap().file_name());
    }
    assert_eq!(names, ["index"]);
}

/// Файлы с одним путём сливаются: в индексе его место одно.
#[test]
fn a_repeated_path_keeps_the_last_file() {
    let mut twice = Vec::new();
    for text in ["первый", "второй"] {
        twice.push(FileEntry {
            path: "a".to_string(),
            content: text.to_string(),
            ..FileEntry::default()
        });
    }
    let index = Index::build(String::new(), twice);
    assert_eq!(index.files.len(), 1);
    assert_eq!(*index.text(0), "второй");
}

/// Читатель видит только целые индексы, пока несколько потоков пишут. Открытый индекс
/// дочитывается и после того, как его файл заменили.
#[test]
fn readers_never_see_a_partial_file() {
    let folder = Folder::new();
    let file = folder.path("index");
    let sample = |size: usize| {
        let mut files = entries(&index());
        files[0].content = "x".repeat(size);
        Index::build(String::new(), files)
    };
    save(&sample(0), &file).unwrap();
    let mut writers = Vec::new();
    for number in 0..3 {
        let file = file.clone();
        writers.push(std::thread::spawn(move || {
            for round in 0..60 {
                save(&sample(number * 40_000 + round), &file).unwrap();
            }
        }));
    }
    for _ in 0..300 {
        let index = load(&file).unwrap();
        assert_eq!(index.files.len(), 3);
        std::thread::yield_now();
        let text = index.text(0);
        assert_eq!(text.len(), index.files[0].text_len);
        index.base().unwrap().verify().unwrap();
        assert_eq!(index.problem(), None);
    }
    for writer in writers {
        writer.join().unwrap();
    }
    let mut names = Vec::new();
    for item in std::fs::read_dir(&folder.root).unwrap() {
        names.push(item.unwrap().file_name());
    }
    names.sort();
    assert_eq!(names, ["index", "index.files"]);
}

/// Репозиторий удалили, а индекс остался в памяти: сохранение не возвращает папку на место.
#[test]
fn a_removed_repository_is_not_created_again() {
    let folder = Folder::new();
    folder.write("repo/.code-index/index", b"");
    let file = folder.path("repo/.code-index/index");
    save(&index(), &file).unwrap();
    // Папка индекса внутри живого репозитория создаётся.
    std::fs::remove_dir_all(folder.root.join("repo/.code-index")).unwrap();
    save(&index(), &file).unwrap();
    std::fs::remove_dir_all(folder.root.join("repo")).unwrap();
    assert!(save(&index(), &file).is_err());
    assert!(!folder.root.join("repo").exists());
}
