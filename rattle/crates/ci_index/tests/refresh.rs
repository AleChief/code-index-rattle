//! Обновление индекса обязано давать то же, что построение заново.

use ci_base::index::{FileEntry, Index};
use ci_base::segment::Names;
use ci_index::{
    Options, Problem, RefreshStats, build_index, changes_with, config, default_options,
    find_changes, load, refresh, save, walk,
};
use common::{Folder, Random, entries, entry, paths};

mod common;

fn stats(added: usize, changed: usize, removed: usize, unchanged: usize) -> RefreshStats {
    RefreshStats {
        added,
        changed,
        removed,
        unchanged,
    }
}

fn refresh_with_problems(index: Index, options: &Options) -> (Index, RefreshStats, Vec<Problem>) {
    let changes = find_changes(&index, options).unwrap();
    let layer = index.changes(changes.files, &changes.removed).unwrap();
    let index = index.with_changes(layer.build("").unwrap(), &layer.removed);
    (index, changes.stats, changes.problems)
}

fn assert_same(left: &Index, right: &Index, about: &str) {
    assert_eq!(left.root, right.root, "{about}");
    assert_eq!(paths(left), paths(right), "{about}");
    for (mut a, b) in entries(left).into_iter().zip(entries(right)) {
        a.indexed_at = b.indexed_at.clone();
        assert_eq!(a, b, "{about}");
    }
    for kind in [
        Names::Functions,
        Names::Classes,
        Names::Callees,
        Names::Callers,
    ] {
        let (left, right) = (
            left.select(kind, "", &|_| true),
            right.select(kind, "", &|_| true),
        );
        assert_eq!(left, right, "{about}");
    }
    assert_eq!(left.problem(), None);
}

#[test]
fn added_changed_removed() {
    let folder = Folder::new();
    for name in ["a.py", "b.py", "c.md", "d/e.md"] {
        folder.write(name, b"x = 1\n");
    }
    let options = default_options();
    let index = build_index(&folder.text(), &options).unwrap();
    let (index, result) = refresh(index, &options).unwrap();
    assert_eq!(result, stats(0, 0, 0, 4));

    // Та же длина и та же секунда: видно только по хешу.
    folder.write("a.py", b"x = 2\n");
    folder.write("new.py", b"x = 1\n");
    std::fs::remove_file(folder.root.join("b.py")).unwrap();
    std::fs::remove_dir_all(folder.root.join("d")).unwrap();
    let (index, result) = refresh(index, &options).unwrap();
    assert_eq!(result, stats(1, 1, 2, 1));
    assert_eq!(paths(&index), ["a.py", "c.md", "new.py"]);
    assert_eq!(entry(&index, "a.py").content, "x = 2\n");
    assert_same(&index, &build_index(&folder.text(), &options).unwrap(), "");
}

/// Быстрый путь: старый файл с прежними размером и временем не читается вовсе.
/// Как и в оригинале, правка с подделанным временем останется незамеченной.
#[test]
fn untouched_file_is_not_read() {
    let folder = Folder::new();
    folder.write("a.md", b"one");
    folder.date("a.md", 1_600_000_000);
    let options = default_options();
    let index = build_index(&folder.text(), &options).unwrap();
    folder.write("a.md", b"two");
    folder.date("a.md", 1_600_000_000);
    let (index, result) = refresh(index, &options).unwrap();
    assert_eq!(result, stats(0, 0, 0, 1));
    assert_eq!(entry(&index, "a.md").content, "one");
    // Сдвинулось время — файл перечитан.
    folder.date("a.md", 1_600_000_001);
    let (index, result) = refresh(index, &options).unwrap();
    assert_eq!(result, stats(0, 1, 0, 0));
    assert_eq!(entry(&index, "a.md").content, "two");
    // Прежнее время, но другой размер — тоже.
    folder.write("a.md", b"three");
    folder.date("a.md", 1_600_000_001);
    let (index, result) = refresh(index, &options).unwrap();
    assert_eq!(result, stats(0, 1, 0, 0));
    assert_eq!(entry(&index, "a.md").content, "three");
    // То же содержимое с новым временем: запись прежняя, время обновлено.
    folder.date("a.md", 1_600_000_009);
    let (index, result) = refresh(index, &options).unwrap();
    assert_eq!(result, stats(0, 0, 0, 1));
    assert_eq!(index.file("a.md").unwrap().mtime, 1_600_000_009);
}

/// Недавно записанный файл перечитывается: размер и время ещё ничего не доказывают. Если он
/// прежний, обновлять индекс незачем.
#[test]
fn file_read_again_and_found_the_same_is_only_confirmed() {
    let folder = Folder::new();
    folder.write("a.md", b"one");
    let options = default_options();
    let index = build_index(&folder.text(), &options).unwrap();
    let changes = find_changes(&index, &options).unwrap();
    assert_eq!(changes.stats, stats(0, 0, 0, 1));
    assert_eq!(changes.confirmed.len(), 1);
    assert_eq!(changes.confirmed[0].0, 0);
    assert!(changes.files.is_empty());
}

/// Размер и секунда прежние, но тот, кто обходил папку, увидел замену по `changed_at`: файл
/// перечитывается. Если содержимое то же, индекс не меняется.
#[test]
fn a_file_marked_by_the_caller_is_read_anyway() {
    let folder = Folder::new();
    for name in ["a.py", "b.py"] {
        folder.write(name, b"x = 1\n");
        folder.date(name, 1_000);
    }
    let options = default_options();
    let index = build_index(&folder.text(), &options).unwrap();
    folder.write("a.py", b"x = 2\n");
    folder.date("a.py", 1_000);
    let settings = config::load(&folder.text(), &options, &mut Vec::new()).unwrap();
    let look = || walk::walk(&folder.text(), &settings).unwrap();
    assert!(look().files[0].changed_at > 1_000);
    let blind = changes_with(&index, &settings, look());
    assert!(blind.files.is_empty() && blind.confirmed.is_empty());

    let mut found = look();
    for file in found.files.iter_mut() {
        file.must_read = true;
    }
    // Настройки уже прочитаны, поэтому испорченный файл обновлению не мешает.
    folder.write(".code-index/config.json", b"{");
    assert!(find_changes(&index, &options).is_err());
    let changes = changes_with(&index, &settings, found);
    assert_eq!(changes.stats, stats(0, 1, 0, 1));
    assert_eq!(changes.files.len(), 1);
    assert_eq!(changes.files[0].content, "x = 2\n");
    assert_eq!(changes.confirmed.len(), 1);
    assert_eq!(changes.confirmed[0].0, 1);
}

#[test]
fn file_that_stops_fitting_disappears() {
    let folder = Folder::new();
    folder.write("a.md", b"x");
    folder.write("b.py", b"x");
    let options = default_options();
    let index = build_index(&folder.text(), &options).unwrap();
    folder.write("a.md", &vec![b'x'; 1_048_577]);
    folder.write("b.py", b"\0");
    let (index, result) = refresh(index, &options).unwrap();
    assert_eq!((result, index.files.len()), (stats(0, 0, 2, 0), 0));
}

#[test]
fn missing_root_is_an_error() {
    let folder = Folder::new();
    folder.write("root/a.py", b"x");
    let index = build_index(&folder.path("root"), &default_options()).unwrap();
    std::fs::remove_dir_all(folder.root.join("root")).unwrap();
    assert!(refresh(index, &default_options()).is_err());
}

const NAMES: [&str; 20] = [
    "a.py",
    "b.md",
    "c.h",
    "d.html",
    "Объект.xml",
    "e.bin",
    "Module.bsl",
    "f.log",
    "g.c",
    "h.cc",
    "sub/a.py",
    "sub/i.h",
    "sub/k.cpp",
    "sub/deep/l.md",
    "sub/deep/m.xml",
    "sub/deep/n.cc",
    "build/o.py",
    "other/p.txt",
    "other/Template.xml",
    "other/ConfigDumpInfo.xml",
];

const DIRS: [&str; 5] = ["sub", "sub/deep", "other", "build", "vendor"];

const CONFIGS: [&str; 6] = [
    "{}",
    "{\"exclude_dirs\":[\"deep\"]}",
    "{\"extra_text_extensions\":[\"log\"],\"max_file_size\":40}",
    "{\"languages\":[\"python\",\"c\"]}",
    "{\"repo_language\":\"cpp\"}",
    "{\"max_files\":4}",
];

fn content(random: &mut Random) -> Vec<u8> {
    let mut bytes = match random.below(9) {
        0 => Vec::new(),
        1 => b"a\0b".to_vec(),
        2 => vec![0xFF, 0xFE, 0x41, 0, 0x0A, 0],
        3 => b"\xff\xfebroken\x80".to_vec(),
        4 => b"\xFF\xFF\xFF\x7F".to_vec(),
        5 => vec![b'x'; 30 + random.below(50)],
        6 => format!(
            "<MetaDataObject><Role><Properties><Name>Р{}</Name></Properties></Role></MetaDataObject>",
            random.below(3)
        )
        .into_bytes(),
        _ => b"x = 1\n".to_vec(),
    };
    if random.below(3) == 0 && !bytes.is_empty() {
        let at = random.below(bytes.len());
        bytes[at] = b'0' + random.below(3) as u8;
    }
    bytes
}

/// Одна случайная правка. Старые времена не повторяются: одинаковые размер и
/// время при разном содержимом не различает и оригинал.
fn edit(folder: &Folder, random: &mut Random, date: &mut u64) {
    let name = NAMES[random.below(NAMES.len())];
    let path = folder.root.join(name);
    match random.below(12) {
        0..=5 => {
            if path.is_dir() || path.is_symlink() {
                return;
            }
            folder.write(name, &content(random));
            if random.below(2) == 0 {
                *date += 1;
                folder.date(name, *date);
            }
        }
        6 => {
            let _ = std::fs::remove_file(&path);
        }
        7 => {
            let _ = std::fs::remove_dir_all(folder.root.join(DIRS[random.below(DIRS.len())]));
        }
        8 => {
            let from = folder.root.join(DIRS[random.below(DIRS.len())]);
            let _ = std::fs::rename(from, folder.root.join(DIRS[random.below(DIRS.len())]));
        }
        9 => {
            if path.is_file() {
                *date += 1;
                folder.date(name, *date);
            }
        }
        10 => {
            let config = CONFIGS[random.below(CONFIGS.len())];
            folder.write(".code-index/config.json", config.as_bytes());
        }
        _ => {
            if !path.exists() && !path.is_symlink() && path.parent().unwrap().is_dir() {
                if random.below(2) == 0 {
                    std::os::unix::fs::symlink("a.py", &path).unwrap();
                } else {
                    std::fs::create_dir(&path).unwrap();
                }
            } else if path.is_dir() {
                let _ = std::fs::remove_dir(&path);
            }
        }
    }
}

/// Счётчики по определению: сравнение старого и нового индексов.
fn expected_stats(old: &[FileEntry], new: &[FileEntry]) -> RefreshStats {
    let mut result = RefreshStats::default();
    for file in new {
        match old.iter().find(|before| before.path == file.path) {
            None => result.added += 1,
            Some(before) => {
                let mut before = before.clone();
                before.size = file.size;
                before.mtime = file.mtime;
                before.indexed_at = file.indexed_at.clone();
                if &before == file {
                    result.unchanged += 1
                } else {
                    result.changed += 1
                }
            }
        }
    }
    result.removed = old.len() - result.changed - result.unchanged;
    result
}

#[test]
fn random_edits_give_the_same_as_a_rebuild() {
    let mut total = RefreshStats::default();
    for seed in 1..=150 {
        let mut random = Random(seed * 7919);
        let folder = Folder::new();
        let mut date = 1_000_000_000;
        let mut index = build_index(&folder.text(), &default_options()).unwrap();
        for step in 0..12 {
            for _ in 0..1 + random.below(8) {
                edit(&folder, &mut random, &mut date);
            }
            let options = Options {
                max_code_file_size: [5 << 20, 45, 8][random.below(3)],
                exclude: Vec::new(),
            };
            if random.below(3) == 0 {
                let file = folder.path(".code-index/index");
                save(&index, &file).unwrap();
                let loaded = load(&file).unwrap();
                assert_eq!(entries(&loaded), entries(&index));
                index = loaded;
            }
            let old = entries(&index);
            let (new, result) = refresh(index, &options).unwrap();
            let about = format!("семя {seed}, шаг {step}");
            assert_same(
                &new,
                &build_index(&folder.text(), &options).unwrap(),
                &about,
            );
            // Та же пара «хеш + запись» не считается правкой, даже если файл
            // удалили и создали заново.
            assert_eq!(result, expected_stats(&old, &entries(&new)), "{about}");
            total.added += result.added;
            total.changed += result.changed;
            total.removed += result.removed;
            total.unchanged += result.unchanged;
            index = new;
        }
    }
    // Последовательности действительно задевают все случаи.
    println!("{total:?}");
    assert!(
        total.added > 500 && total.changed > 500 && total.removed > 500 && total.unchanged > 500
    );
}

/// Файлы и каталоги исчезают и меняются прямо во время обхода.
#[test]
fn edits_during_the_walk_are_not_errors() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let folder = Folder::new();
    for number in 0..200 {
        folder.write(&format!("stable/{number}.py"), b"x = 1\n");
    }
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = stop.clone();
    let root = folder.root.clone();
    let editor = std::thread::spawn(move || {
        let mut random = Random(3);
        while !stopped.load(Ordering::Relaxed) {
            let dir = root.join(format!("d{}", random.below(8)));
            let path = dir.join(format!("{}.py", random.below(8)));
            match random.below(5) {
                0 => drop(std::fs::remove_dir_all(&dir)),
                1 => drop(std::fs::remove_file(&path)),
                2 => drop(std::fs::create_dir_all(&path)),
                3 => drop(std::fs::write(&dir, "файл на месте каталога")),
                _ => {
                    let _ = std::fs::create_dir_all(&dir);
                    let _ = std::fs::write(&path, vec![b'x'; random.below(5000)]);
                }
            }
        }
    });
    let options = default_options();
    let mut index = build_index(&folder.text(), &options).unwrap();
    for _ in 0..200 {
        let (next, _, problems) = refresh_with_problems(index, &options);
        assert_eq!(problems, []);
        assert!(next.files.len() >= 200);
        index = next;
    }
    stop.store(true, Ordering::Relaxed);
    editor.join().unwrap();
    let (index, _) = refresh(index, &options).unwrap();
    assert_same(
        &index,
        &build_index(&folder.text(), &options).unwrap(),
        "после гонки",
    );
}

/// От обхода до чтения проходят и минуты: на месте файла мог появиться канал, а чтение
/// канала ждало бы вечно.
#[test]
fn a_pipe_in_place_of_a_file_is_not_read() {
    let folder = Folder::new();
    folder.write("a.py", b"x = 1\n");
    folder.write("b.py", b"x = 1\n");
    let options = default_options();
    let index = build_index(&folder.text(), &options).unwrap();
    folder.write("a.py", b"x = 22\n");
    folder.write("c.py", b"x = 1\n");
    let settings = config::load(&folder.text(), &options, &mut Vec::new()).unwrap();
    let found = walk::walk(&folder.text(), &settings).unwrap();
    for name in ["a.py", "c.py"] {
        std::fs::remove_file(folder.root.join(name)).unwrap();
        let mut make = std::process::Command::new("mkfifo");
        assert!(make.arg(folder.root.join(name)).status().unwrap().success());
    }
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = send.send(changes_with(&index, &settings, found));
    });
    let changes = receive.recv_timeout(std::time::Duration::from_secs(20));
    let changes = changes.expect("чтение канала не кончилось");
    assert_eq!(changes.removed, ["a.py"]);
    assert_eq!((changes.files.len(), changes.problems), (0, vec![]));
}

/// Недоступный каталог — не удалённый: его записи остаются, а настоящее
/// удаление рядом видно. Под root права не действуют, и проверить это нельзя.
#[test]
fn unreadable_is_not_removed() {
    use std::os::unix::fs::PermissionsExt;
    let folder = Folder::new();
    for name in [
        "Sub/a.py",
        "Sub/Deep/d.py",
        "Sub2/s.py",
        "b.py",
        "closed.py",
    ] {
        folder.write(name, b"x\n");
    }
    let mode = |name: &str, mode: u32| {
        let path = folder.root.join(name);
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    let options = default_options();
    let index = build_index(&folder.text(), &options).unwrap();
    std::fs::remove_file(folder.root.join("b.py")).unwrap();
    std::fs::remove_file(folder.root.join("Sub2/s.py")).unwrap();
    // Время сдвигается, чтобы файл понадобилось прочитать.
    folder.date("closed.py", 1_600_000_000);
    mode("Sub", 0);
    mode("closed.py", 0);
    if std::fs::read_dir(folder.root.join("Sub")).is_ok() {
        let reason =
            "ПРОПУЩЕНО: unreadable_is_not_removed: запущено от root, права файлов не действуют\n";
        // В обход `println!`: вывод прошедших тестов cargo не показывает.
        let _ = std::io::Write::write_all(&mut std::io::stderr(), reason.as_bytes());
        mode("Sub", 0o755);
        return;
    }
    let (index, result, problems) = refresh_with_problems(index, &options);
    mode("Sub", 0o755);
    mode("closed.py", 0o644);
    assert_eq!(paths(&index), ["Sub/Deep/d.py", "Sub/a.py", "closed.py"]);
    assert_eq!(result, stats(0, 0, 2, 3));
    assert_eq!(problems.len(), 2, "{problems:?}");
    std::fs::remove_file(folder.root.join("Sub/Deep/d.py")).unwrap();
    let (index, result, problems) = refresh_with_problems(index, &options);
    assert_eq!((result, problems.len()), (stats(0, 0, 1, 2), 0));
    assert_eq!(paths(&index), ["Sub/a.py", "closed.py"]);
}
