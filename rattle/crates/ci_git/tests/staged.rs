//! Файл `index`: числа о файлах, пометки и разделённый на две части index.

use ci_git::oid::Oid;
use ci_git::sha1::Sha1;
use ci_git::staged::{Entries, load, parse, read};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let folder = std::env::temp_dir().join(format!("ci_git-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        git(&folder, &["init", "-q"]);
        for number in 1..=200 {
            fs::write(folder.join(format!("f{number}")), format!("{number}\n")).unwrap();
        }
        git(&folder, &["add", "."]);
        Scratch(folder)
    }

    fn entries(&self) -> Entries {
        read(self.0.join(".git").to_str().unwrap())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn git(folder: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(folder)
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}");
    String::from_utf8(output.stdout).unwrap()
}

/// То же, что печатает `git ls-files --stage`.
fn printed(entries: &Entries) -> String {
    let mut out = String::new();
    for ((name, stage), entry) in entries {
        out.push_str(&format!(
            "{:06o} {} {stage}\t{}\n",
            entry.mode,
            entry.oid.to_hex(),
            String::from_utf8(name.clone()).unwrap()
        ));
    }
    out
}

#[test]
fn split_index_is_joined_with_removed_and_replaced_entries() {
    let scratch = Scratch::new("split");
    let folder = &scratch.0;
    git(folder, &["update-index", "--split-index"]);
    git(folder, &["config", "splitIndex.maxPercentChange", "100"]);
    for name in ["f3", "f77", "f200"] {
        fs::remove_file(folder.join(name)).unwrap();
    }
    fs::write(folder.join("f5"), "другое\n").unwrap();
    fs::write(folder.join("f150"), "другое\n").unwrap();
    fs::write(folder.join("new"), "новое\n").unwrap();
    git(folder, &["add", "-A"]);
    let raw = fs::read(folder.join(".git/index")).unwrap();
    assert!(raw.windows(4).any(|part| part == b"link"));
    assert!(parse(&raw).unwrap().len() < 50);
    assert_eq!(
        printed(&scratch.entries()),
        git(folder, &["ls-files", "--stage"])
    );
}

#[test]
fn stat_numbers_and_marks_are_read() {
    use std::os::unix::fs::MetadataExt;
    let scratch = Scratch::new("stat");
    let folder = &scratch.0;
    git(folder, &["update-index", "--assume-unchanged", "f1"]);
    git(folder, &["update-index", "--skip-worktree", "f2"]);
    let entries = scratch.entries();
    assert_eq!(printed(&entries), git(folder, &["ls-files", "--stage"]));
    for number in 1..=200 {
        let name = format!("f{number}");
        let entry = entries[&(name.clone().into_bytes(), 0)];
        let meta = fs::symlink_metadata(folder.join(&name)).unwrap();
        assert_eq!(entry.stat.size as u64, meta.size(), "{name}");
        assert_eq!(
            entry.stat.mtime,
            (meta.mtime() as u32, meta.mtime_nsec() as u32)
        );
        assert_eq!(
            entry.stat.ctime,
            (meta.ctime() as u32, meta.ctime_nsec() as u32)
        );
        assert_eq!(entry.stat.ino, meta.ino() as u32);
        assert_eq!((entry.stat.uid, entry.stat.gid), (meta.uid(), meta.gid()));
        assert_eq!(entry.is_assumed, name == "f1");
        assert_eq!(entry.is_skipped, name == "f2");
    }
}

/// Битовая карта EWAH из `index`: число битов и слова.
fn bitmap(bits: u32, words: &[u64]) -> Vec<u8> {
    let mut out = bits.to_be_bytes().to_vec();
    out.extend_from_slice(&(words.len() as u32).to_be_bytes());
    for word in words {
        out.extend_from_slice(&word.to_be_bytes());
    }
    out.extend_from_slice(&[0; 4]);
    out
}

/// Пустой index, который ссылается на общую часть `shared`.
fn linked(shared: &[u8], removed: &[u8], replaced: &[u8]) -> Vec<u8> {
    let body = [shared, removed, replaced].concat();
    let mut raw = b"DIRC\0\0\0\x02\0\0\0\0link".to_vec();
    raw.extend_from_slice(&(body.len() as u32).to_be_bytes());
    raw.extend_from_slice(&body);
    let mut sum = Sha1::new();
    sum.update(&raw);
    let sum = sum.finish();
    raw.extend_from_slice(&sum.bytes);
    raw
}

/// Число битов в карте — выдумка файла. Верить можно только числу записей общей части.
#[test]
fn bitmaps_do_not_choose_how_much_memory_to_take() {
    let scratch = Scratch::new("bombs");
    let folder = &scratch.0;
    git(folder, &["update-index", "--split-index"]);
    let mut shared = Vec::new();
    for entry in fs::read_dir(folder.join(".git")).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if let Some(hex) = name.strip_prefix("sharedindex.") {
            shared = Oid::from_hex(hex.as_bytes()).unwrap().bytes.to_vec();
        }
    }
    let git_dir = folder.join(".git").to_str().unwrap().to_string();
    let (nothing, whole) = (bitmap(0, &[]), (0xffff_ffffu64 << 1) | 1);
    let zeros = 0xffff_ffffu64 << 1;
    let started = Instant::now();

    // Удалены и заменены «все» 2^38 записей.
    for bits in [20_000_000, u32::MAX] {
        let bomb = bitmap(bits, &[whole]);
        for (removed, replaced) in [(&bomb, &nothing), (&nothing, &bomb)] {
            fs::write(
                folder.join(".git/index"),
                linked(&shared, removed, replaced),
            )
            .unwrap();
            assert_eq!(load(&git_dir).unwrap_err(), "fatal: index file corrupt");
            assert!(read(&git_dir).is_empty());
        }
    }
    // Нули за концом ни на что не указывают, и git их принимает.
    let quiet = bitmap(u32::MAX, &[zeros, zeros, zeros]);
    fs::write(folder.join(".git/index"), linked(&shared, &quiet, &quiet)).unwrap();
    let entries = load(&git_dir).unwrap();
    assert_eq!(entries.len(), 200);
    assert_eq!(printed(&entries), git(folder, &["ls-files", "--stage"]));
    assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());

    // Общей части нет вовсе.
    let raw = linked(&[0x11; 20], &nothing, &nothing);
    fs::write(folder.join(".git/index"), raw).unwrap();
    let error = load(&git_dir).unwrap_err();
    assert!(error.contains("sharedindex.1111"), "{error}");
}
