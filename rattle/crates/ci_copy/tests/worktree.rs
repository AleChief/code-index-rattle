//! Рабочее дерево, которое порт создаёт сам: git должен принять его как своё.

mod common;

use common::{Fixture, failure, flag, git, number, set_mtime, try_git};
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::PathBuf;
use std::time::{Duration, UNIX_EPOCH};

fn is_clean(fixture: &Fixture) -> bool {
    let status = git(&fixture.dest, &["status", "--porcelain"]);
    let lines: Vec<&str> = status
        .lines()
        .filter(|line: &&str| !line.ends_with(".code-index/"))
        .collect();
    assert!(lines.is_empty(), "{status}");
    git(&fixture.src, &["fsck", "--connectivity-only"]);
    true
}

fn refused(fixture: &Fixture, args: &[&str]) -> String {
    let (output, report) = fixture.run(args);
    assert_ne!(output.status.code(), Some(0), "{}", report.to_text());
    assert!(!fixture.dest.exists());
    failure(&report, "message").to_string()
}

/// Файлу, записанному одновременно с index, git по времени не верит и читает его заново.
fn age(fixture: &Fixture, name: &str) {
    let old = UNIX_EPOCH + Duration::from_secs(1_577_836_800);
    set_mtime(&fixture.src.join(name), old);
}

const TREE: [&str; 3] = ["--worktree", "--branch", "copy-test"];

#[test]
fn git_accepts_the_worktree() {
    let fixture = Fixture::new("accepted");
    fixture.put("d/run.sh", b"#!/bin/sh\n");
    let run = fixture.src.join("d/run.sh");
    fs::set_permissions(&run, fs::Permissions::from_mode(0o755)).unwrap();
    symlink("sample.py", fixture.src.join("link")).unwrap();
    fixture.commit("two");
    let report = fixture.worktree();
    assert_eq!(number(&report, "files_copied"), 2);
    assert_eq!(number(&report, "files_skipped"), 1);
    assert!(is_clean(&fixture));
    assert_eq!(
        git(&fixture.dest, &["branch", "--show-current"]).trim(),
        "copy-test"
    );
    assert_eq!(
        fs::read_link(fixture.dest.join("link")).unwrap().to_str(),
        Some("sample.py")
    );
    let mode = fs::metadata(fixture.dest.join("d/run.sh")).unwrap();
    assert_eq!(mode.permissions().mode() & 0o111, 0o111);
    // Дерево живое: в нём можно работать и его можно убрать.
    fs::write(fixture.dest.join("new.py"), "new = 1\n").unwrap();
    git(&fixture.dest, &["add", "new.py"]);
    let who = ["-c", "user.name=E", "-c", "user.email=e@example.invalid"];
    git(
        &fixture.dest,
        &[&who[..], &["commit", "-qm", "three"]].concat(),
    );
    git(
        &fixture.src,
        &["worktree", "remove", fixture.dest.to_str().unwrap()],
    );
    assert!(!fixture.dest.exists());
}

#[test]
fn takes_the_asked_commit() {
    let fixture = Fixture::new("commit");
    fixture.put("late.py", b"late = 1\n");
    fixture.commit("two");
    let (output, report) = fixture.run(&[&TREE[..], &["--commit", "HEAD~1"]].concat());
    assert_eq!(output.status.code(), Some(0));
    assert!(!fixture.dest.join("late.py").exists());
    let commit = git(&fixture.src, &["rev-parse", "HEAD~1"]);
    assert_eq!(report.get("commit").unwrap().as_str(), Some(commit.trim()));
    assert!(is_clean(&fixture));
}

#[test]
fn converts_line_ends_like_git() {
    let fixture = Fixture::new("eol");
    fixture.put(".gitattributes", b"*.txt text eol=crlf\n*.bin -text\n");
    fixture.put("a.txt", b"one\r\ntwo\r\n");
    fixture.put("a.bin", b"one\ntwo\n");
    fixture.commit("two");
    fixture.worktree();
    assert_eq!(fixture.copied("a.txt"), b"one\r\ntwo\r\n");
    assert_eq!(fixture.copied("a.bin"), b"one\ntwo\n");
    assert!(is_clean(&fixture));
}

#[test]
fn expands_ident_like_git() {
    let fixture = Fixture::new("ident-expanded");
    fixture.put("a.c", b"$Id$ $$Id$ $Id: other system $ $Id:own one$\n");
    age(&fixture, "a.c");
    fixture.commit("two");
    fixture.put(".gitattributes", b"*.c ident\n");
    fixture.commit("three");
    fixture.worktree();
    let oid = git(&fixture.src, &["rev-parse", "HEAD:a.c"]);
    let mark = format!("$Id: {} $", oid.trim());
    assert_eq!(
        String::from_utf8(fixture.copied("a.c")).unwrap(),
        format!("{mark} $$Id$ $Id: other system $ {mark}\n")
    );
}

/// Git здесь выбрасывает `$Idx`: в его потоковом фильтре ошибка. Порт текст сохраняет.
#[test]
fn keeps_text_that_git_loses_before_ident() {
    let fixture = Fixture::new("ident");
    fixture.put("a.c", b"x $Idx$Id$\n");
    fixture.commit("two");
    fixture.put(".gitattributes", b"*.c ident\n");
    fixture.commit("three");
    fixture.worktree();
    let text = String::from_utf8(fixture.copied("a.c")).unwrap();
    assert!(text.starts_with("x $Idx$Id: "), "{text}");
}

#[test]
fn writes_working_tree_encoding() {
    let fixture = Fixture::new("encoding");
    fixture.put(
        ".gitattributes",
        "a.txt working-tree-encoding=UTF-16LE\nb.txt working-tree-encoding=cp1251\n".as_bytes(),
    );
    fixture.put("a.txt", b"\x1f\x04\n\x00");
    fixture.put("b.txt", b"\xcf\xf0\xe8\xe2\xe5\xf2\n");
    fixture.commit("two");
    fixture.worktree();
    assert_eq!(fixture.copied("a.txt"), b"\x1f\x04\n\x00");
    assert_eq!(fixture.copied("b.txt"), b"\xcf\xf0\xe8\xe2\xe5\xf2\n");
    assert!(is_clean(&fixture));
}

/// Время файла берётся у источника, только если копия с ним совпала: с меткой порядка байтов
/// и без неё.
#[test]
fn recognizes_its_own_utf16() {
    let fixture = Fixture::new("encoding-mark");
    fixture.put(
        ".gitattributes",
        b"*.txt working-tree-encoding=UTF-16\n*.le working-tree-encoding=UTF-16LE\n",
    );
    fixture.put("big.txt", b"\xfe\xff\x00a\x00\n");
    fixture.put("little.txt", b"\xff\xfea\x00\n\x00");
    fixture.put("plain.le", b"a\x00\n\x00");
    fixture.commit("two");
    for name in ["big.txt", "little.txt", "plain.le"] {
        age(&fixture, name);
    }
    let report = fixture.worktree();
    assert_eq!(number(&report, "mtime_aligned"), 5, "{}", report.to_text());
    assert_eq!(number(&report, "not_aligned_modified"), 0);
    assert!(is_clean(&fixture));
}

#[test]
fn takes_filtered_files_from_clean_source() {
    let fixture = Fixture::new("filter");
    git(
        &fixture.src,
        &["config", "filter.rot.clean", "tr a-z n-za-m"],
    );
    git(
        &fixture.src,
        &["config", "filter.rot.smudge", "tr n-za-m a-z"],
    );
    fixture.put(".gitattributes", b"*.rot filter=rot\n");
    fixture.put("a.rot", b"hello\n");
    age(&fixture, "a.rot");
    fixture.commit("two");
    fixture.worktree();
    assert_eq!(fixture.copied("a.rot"), b"hello\n");
}

#[test]
fn refuses_filter_it_cannot_run() {
    let fixture = Fixture::new("filter-dirty");
    git(
        &fixture.src,
        &["config", "filter.rot.clean", "tr a-z n-za-m"],
    );
    git(
        &fixture.src,
        &["config", "filter.rot.smudge", "tr n-za-m a-z"],
    );
    fixture.put(".gitattributes", b"*.rot filter=rot\n");
    fixture.put("a.rot", b"hello\n");
    fixture.commit("two");
    fixture.put("a.rot", b"edited here\n");
    let message = refused(&fixture, &TREE);
    assert!(message.contains("фильтр rot"), "{message}");
    assert!(!fixture.has_branch("copy-test"));
}

#[test]
fn takes_lfs_content_from_local_storage() {
    let fixture = Fixture::new("lfs");
    let content = b"large content\n";
    let oid = ci_base::hash::sha256_hex(content);
    let pointer = format!(
        "version https://git-lfs.github.com/spec/v1\noid sha256:{oid}\nsize {}\n",
        content.len()
    );
    fixture.put("a.bin", pointer.as_bytes());
    fixture.commit("two");
    fixture.put(".gitattributes", b"*.bin filter=lfs -text\n");
    fixture.commit("three");
    git(
        &fixture.src,
        &["config", "filter.lfs.process", "git-lfs filter-process"],
    );
    git(
        &fixture.src,
        &["config", "filter.lfs.smudge", "git-lfs smudge -- %f"],
    );
    git(&fixture.src, &["config", "filter.lfs.required", "true"]);
    fixture.put(
        format!(".git/lfs/objects/{}/{}/{oid}", &oid[..2], &oid[2..4]).as_str(),
        content,
    );
    fixture.worktree();
    assert_eq!(fixture.copied("a.bin"), content);
}

#[test]
fn respects_sparse_checkout() {
    let fixture = Fixture::new("sparse");
    fixture.put("in/a.txt", b"a\n");
    fixture.put("out/b.txt", b"b\n");
    fixture.commit("two");
    git(&fixture.src, &["sparse-checkout", "set", "--cone", "in"]);
    fixture.worktree();
    assert!(fixture.dest.join("in/a.txt").exists());
    assert!(!fixture.dest.join("out").exists());
    assert!(is_clean(&fixture));
}

#[test]
fn branch_cannot_replace_folder_of_branches() {
    let fixture = Fixture::new("folders");
    git(&fixture.src, &["branch", "copy-test/one"]);
    let message = refused(&fixture, &TREE);
    assert!(message.contains("cannot lock ref"), "{message}");
    assert!(fixture.has_branch("copy-test/one"));
}

#[test]
fn stale_registration_stops_and_leaves_nothing() {
    let fixture = Fixture::new("stale");
    let dest = fixture.dest.to_str().unwrap();
    git(&fixture.src, &["worktree", "add", "-q", "--detach", dest]);
    fs::remove_dir_all(&fixture.dest).unwrap();
    let message = refused(&fixture, &TREE);
    assert!(
        message.contains("missing but already registered"),
        "{message}"
    );
    assert!(!fixture.has_branch("copy-test"));
}

#[test]
fn rollback_keeps_branch_with_own_commits() {
    let fixture = Fixture::new("unmerged");
    git(&fixture.src, &["checkout", "-qb", "side"]);
    fixture.put("side.py", b"side = 1\n");
    fixture.commit("side");
    git(&fixture.src, &["checkout", "-q", "main"]);
    fixture.put(".code-index/index.rattle", b"invalid index bytes");
    fs::create_dir(&fixture.dest).unwrap();
    let (output, report) = fixture.run(&[&TREE[..], &["--commit", "side"]].concat());
    assert_eq!(output.status.code(), Some(6));
    let rollback = report.get("rollback").unwrap();
    assert!(flag(rollback, "files_removed"));
    assert!(!flag(rollback, "branch_deleted"));
    let note = rollback.get("branch_note").unwrap().as_str().unwrap();
    assert!(note.contains("not fully merged"), "{note}");
    assert!(fixture.has_branch("copy-test"));
    // Пустая папка была до запуска, поэтому возвращается.
    assert_eq!(fs::read_dir(&fixture.dest).unwrap().count(), 0);
}

#[test]
fn copies_every_known_file_as_it_is_on_disk() {
    let fixture = Fixture::new("plain");
    fixture.put("d/b.txt", b"committed\n");
    fixture.commit("two");
    fixture.put("d/b.txt", b"edited\n");
    fixture.put("untracked.txt", b"x\n");
    symlink("sample.py", fixture.src.join("link")).unwrap();
    git(&fixture.src, &["add", "link"]);
    let (output, report) = fixture.run(&[]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(number(&report, "files_copied"), 2);
    assert_eq!(number(&report, "files_skipped"), 1);
    assert_eq!(fixture.copied("d/b.txt"), b"edited\n");
    assert!(!fixture.dest.join("untracked.txt").exists());
    assert!(!fixture.dest.join(".git").exists());
}

/// У оригинала относительный приёмник считается от исходника и ломает копирование.
#[test]
fn relative_destination_counts_from_current_folder() {
    let fixture = Fixture::new("relative");
    let mut command = common::clean_command(common::PROGRAM);
    command
        .args(["source", "destination"])
        .args(TREE)
        .current_dir(&fixture.temp);
    let (output, report) = common::report(&mut command);
    assert_eq!(output.status.code(), Some(0), "{}", report.to_text());
    assert!(is_clean(&fixture));
    let listed = try_git(&fixture.src, &["worktree", "list"]);
    assert_eq!(String::from_utf8_lossy(&listed.stdout).lines().count(), 2);
}

const MODULE: &str = "Процедура ИМЯ() Экспорт\n    Общий.Общий();\nКонецПроцедуры\n";

/// Конфигурация, где один модуль — малая часть: правка пишется файлом изменений.
fn configuration(name: &str) -> Fixture {
    let fixture = Fixture::new(name);
    fixture.put(
        "Configuration.xml",
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<MetaDataObject \
         xmlns=\"http://v8.1c.ru/8.3/MDClasses\"><Configuration uuid=\"1\"><Properties><Name>П</Name>\
         </Properties><ChildObjects><CommonModule>Общий</CommonModule></ChildObjects></Configuration>\
         </MetaDataObject>\n"
            .as_bytes(),
    );
    let text = MODULE.replace("ИМЯ", "Общий");
    fixture.put("CommonModules/Общий/Ext/Module.bsl", text.as_bytes());
    for number in 0..40 {
        let text = MODULE.replace("ИМЯ", format!("Дело{number}").as_str());
        let name = format!("CommonModules/Модуль{number}/Ext/Module.bsl");
        fixture.put(name.as_str(), text.as_bytes());
    }
    fixture.commit("two");
    fixture
}

/// Обновляет индекс исходника и данные 1С к нему.
fn update_extra(fixture: &Fixture) {
    fixture.index();
    let root = fixture.src.to_str().unwrap();
    let index = ci_daemon::changes::load(root).unwrap().index;
    let mut extra = ci_daemon::extra::Extra::open(&index, root, Some("bsl")).unwrap();
    extra.save(&index).unwrap();
}

/// Данные 1С лежат отдельным файлом; следов лишних модулей не должно остаться и в нём.
#[test]
fn removes_untracked_modules_from_1c_data() {
    let fixture = configuration("bsl");
    let text = MODULE.replace("ИМЯ", "ОсобыйСекрет");
    fixture.put("CommonModules/Секрет/Ext/Module.bsl", text.as_bytes());
    update_extra(&fixture);
    assert!(fixture.src.join(".code-index/bsl.rattle").exists());
    assert!(common::index_mentions(&fixture.src, "ОсобыйСекрет"));
    fixture.worktree();
    assert!(fixture.dest.join(".code-index/bsl.rattle").exists());
    assert!(!common::index_mentions(&fixture.dest, "ОсобыйСекрет"));
}

/// Модуль удалили до копирования: в самом исходнике его строки лежат до следующей записи
/// данных целиком.
#[test]
fn removed_modules_do_not_reach_the_copy() {
    let fixture = configuration("bsl-removed");
    let text = MODULE.replace("ИМЯ", "ОсобыйСекрет");
    let secret = "CommonModules/Секрет/Ext/Module.bsl";
    fixture.put(secret, text.as_bytes());
    update_extra(&fixture);
    std::fs::remove_file(fixture.src.join(secret)).unwrap();
    update_extra(&fixture);
    assert!(fixture.src.join(".code-index/bsl.rattle.changes").exists());
    fixture.worktree();
    assert!(fixture.dest.join(".code-index/bsl.rattle").exists());
    assert!(!fixture.dest.join(".code-index/bsl.rattle.changes").exists());
    assert!(!common::index_mentions(&fixture.dest, "ОсобыйСекрет"));
}

fn record(fixture: &Fixture, name: &str) -> PathBuf {
    fixture.src.join(".git/worktrees").join(name)
}

/// Индекс исходника негоден. Узнаётся это, когда файлы и запись о рабочем дереве уже созданы.
fn break_index(fixture: &Fixture) {
    fixture.put(".code-index/index.rattle", b"invalid index bytes");
}

/// Запись о рабочем дереве на снятом диске остаётся: она не этого запуска.
#[test]
fn foreign_registrations_survive_a_failure() {
    let fixture = Fixture::new("foreign");
    let dest = fixture.dest.to_str().unwrap();
    for (locked, wanted) in [(true, "missing but locked"), (false, "already registered")] {
        let add = ["worktree", "add", "-q", "--detach", dest];
        git(&fixture.src, &add);
        if locked {
            git(&fixture.src, &["worktree", "lock", dest]);
        }
        fs::remove_dir_all(&fixture.dest).unwrap();
        let head = fs::read(record(&fixture, "destination").join("HEAD")).unwrap();
        let message = refused(&fixture, &TREE);
        assert!(message.contains(wanted), "{message}");
        assert!(!fixture.has_branch("copy-test"));
        assert_eq!(
            fs::read(record(&fixture, "destination").join("HEAD")).unwrap(),
            head
        );
        let git_dir = record(&fixture, "destination");
        assert_eq!(git_dir.join("locked").exists(), locked);
        if locked {
            git(&fixture.src, &["worktree", "unlock", dest]);
        }
        git(&fixture.src, &["worktree", "prune"]);
    }
    // Откат после созданной копии убирает свою запись и не трогает соседнюю.
    let other = fixture.temp.join("other");
    let other = other.to_str().unwrap();
    git(&fixture.src, &["worktree", "add", "-q", "--detach", other]);
    fs::remove_dir_all(other).unwrap();
    break_index(&fixture);
    refused(&fixture, &TREE);
    assert!(record(&fixture, "other").exists());
    assert!(!record(&fixture, "destination").exists());
}

/// Новый git пишет в запись относительный путь: рабочее дерево то же самое.
#[test]
fn relative_registrations_are_recognized() {
    let fixture = Fixture::new("relative-record");
    let dest = fixture.dest.to_str().unwrap();
    git(&fixture.src, &["worktree", "add", "-q", "--detach", dest]);
    fs::remove_dir_all(&fixture.dest).unwrap();
    let path = "../../../../destination/.git\n";
    fs::write(record(&fixture, "destination").join("gitdir"), path).unwrap();
    let message = refused(&fixture, &TREE);
    assert!(
        message.contains("missing but already registered"),
        "{message}"
    );
}

/// Приёмник — ссылка на пустую папку: после отката и ссылка, и папка на месте.
#[test]
fn rollback_keeps_a_linked_destination() {
    let fixture = Fixture::new("linked-destination");
    let place = fixture.temp.join("place");
    fs::create_dir(&place).unwrap();
    symlink(&place, &fixture.dest).unwrap();
    break_index(&fixture);
    for args in [&TREE[..], &[]] {
        let (output, _) = fixture.run(args);
        assert_ne!(output.status.code(), Some(0));
        assert_eq!(fs::read_link(&fixture.dest).unwrap(), place);
        assert_eq!(fs::read_dir(&place).unwrap().count(), 0, "{args:?}");
        assert!(!fixture.has_branch("copy-test"));
    }
}

/// Записи испорченного дерева стоят не по порядку, но в `index` порядок обязателен.
#[test]
fn unordered_tree_gives_an_ordered_index() {
    let fixture = Fixture::new("unordered");
    let blob = git(&fixture.src, &["rev-parse", "HEAD:sample.py"]);
    let blob = blob.trim();
    let mut tree = Vec::new();
    for name in ["z", "b", "a"] {
        tree.extend_from_slice(format!("100644 {name}\0").as_bytes());
        for at in 0..20 {
            tree.push(u8::from_str_radix(&blob[at * 2..at * 2 + 2], 16).unwrap());
        }
    }
    fixture.put("../raw", &tree);
    let raw = fixture.temp.join("raw");
    let raw = raw.to_str().unwrap();
    let hash = ["hash-object", "-w", "--literally", "-t", "tree", raw];
    let tree = git(&fixture.src, &hash);
    let commit = [
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@t",
        "commit-tree",
        tree.trim(),
        "-m",
        "x",
    ];
    let commit = git(&fixture.src, &commit);
    let args = [&TREE[..], &["--commit", commit.trim()]].concat();
    let (output, report) = fixture.run(&args);
    assert_eq!(output.status.code(), Some(0), "{}", report.to_text());
    let listed = git(&fixture.dest, &["ls-files"]);
    assert_eq!(listed, "a\nb\nz\n");
    let fsck = try_git(&fixture.dest, &["fsck"]);
    let error = String::from_utf8_lossy(&fsck.stderr).into_owned();
    assert!(!error.contains("unordered stage"), "{error}");
}

/// Число в дате больше `int`, как и у git, заворачивается, а не роняет программу.
#[test]
fn huge_number_in_a_date_is_not_fatal() {
    let fixture = Fixture::new("huge-date");
    let args = [&TREE[..], &["--commit", "main@{1 2147483648}"]].concat();
    let (output, report) = fixture.run(&args);
    assert_eq!(output.status.code(), Some(0), "{}", report.to_text());
}

/// Общей части `index` нет: работать с «пустым» исходником нельзя, git тоже отказывает.
#[test]
fn broken_index_stops_before_the_branch() {
    let fixture = Fixture::new("broken-index");
    git(&fixture.src, &["update-index", "--split-index"]);
    for entry in fs::read_dir(fixture.src.join(".git")).unwrap() {
        let path = entry.unwrap().path();
        if path.to_str().unwrap().contains("sharedindex.") {
            fs::remove_file(path).unwrap();
        }
    }
    let message = refused(&fixture, &TREE);
    assert!(message.contains("index file open failed"), "{message}");
    assert!(!fixture.has_branch("copy-test"));
}

/// Правил атрибутов больше предела: файлы нельзя записать, учтя только их часть.
#[test]
fn too_many_attribute_rules_stop_the_copy() {
    let fixture = Fixture::new("attribute-rules");
    let rules = "a b\n".repeat(1_100_000);
    fixture.put(".gitattributes", rules.as_bytes());
    fixture.commit("rules");
    let message = refused(&fixture, &TREE);
    assert!(message.contains("атрибутов"), "{message}");
    assert!(!fixture.has_branch("copy-test"));
}
