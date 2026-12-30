//! Что остаётся в папке индекса после оборванной записи и что из этого убирается.

use ci_index::remove_leftovers;
use common::Folder;
use std::process::Command;

mod common;

/// PID процесса, которого уже нет.
fn dead() -> u32 {
    let mut child = Command::new("true").spawn().unwrap();
    child.wait().unwrap();
    child.id()
}

#[test]
fn only_abandoned_files_of_the_index_are_removed() {
    let folder = Folder::new();
    let (dead, own) = (dead(), std::process::id());
    let alive = std::os::unix::process::parent_id();
    let mut gone = Vec::new();
    let mut kept = Vec::new();
    for file in [
        "index.rattle",
        "index.rattle.files",
        "index.rattle.changes",
        "bsl.rattle",
        "bsl.rattle.changes",
    ] {
        gone.push(format!("{file}.{dead}-0.tmp"));
        gone.push(format!("{file}.{own}-17.tmp"));
        // Чужая запись без блокировки: копирование папки или `index --out`.
        kept.push(format!("{file}.{alive}-0.tmp"));
        kept.push(file.to_string());
    }
    for name in [
        "config.json",
        "index.rattle.lock",
        "index.rattle.lock.lck",
        "index.rattle.tmp",
        "index.db.{}-0.tmp",
        "index.rattle.other.{}-0.tmp",
        "my.index.rattle.{}-0.tmp",
        "index.rattle.{}-0.tmp.bak",
        "index.rattle.{}-.tmp",
        "index.rattle.{}-0x.tmp",
        "index.rattle.{}-+1.tmp",
        "index.rattle.0{}-0.tmp",
        "index.rattle..{}-0.tmp",
        "index.rattle.{}.tmp",
    ] {
        kept.push(name.replace("{}", &dead.to_string()));
    }
    for name in gone.iter().chain(&kept) {
        folder.write(name, b"part");
    }
    // Папку с таким именем создал не индекс.
    let odd = format!("index.rattle.{dead}-1.tmp");
    std::fs::create_dir(folder.root.join(&odd)).unwrap();
    kept.push(odd);
    remove_leftovers(&folder.root);
    let mut names = Vec::new();
    for entry in std::fs::read_dir(&folder.root).unwrap() {
        names.push(entry.unwrap().file_name().into_string().unwrap());
    }
    names.sort();
    kept.sort();
    assert_eq!(names, kept);
    remove_leftovers(&folder.root.join("нет такой"));
}
