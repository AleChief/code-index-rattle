//! Ввод, который задаёт чужой: числа на краю, шаблоны и настройки, которые разрастаются без
//! конца, объекты больше памяти. На всё есть ответ — такой же, как у git, или понятный отказ.

mod common;

use ci_git::approxidate::approxidate;
use ci_git::clock::{Clock, Meter};
use ci_git::ere::{Options, Regex, Trouble};
use ci_git::odb::Kind;
use ci_git::repo::Repo;
use ci_git::sha1::object_id;
use ci_git::tz::Zone;
use ci_json::Json;
use common::writer::{Link, branch, delta, entry, init, loose, pack};
use common::{Folder, ask, commit_file, golden_repos, str_at};
use std::fs;
use std::process::Command;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

fn now() -> i64 {
    let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    time.as_secs() as i64
}

/// Репозиторий `a` из двух коммитов, меняющих `f`.
fn two(name: &str) -> Folder {
    let folder = Folder::new(name);
    init(&folder, "a/.git");
    let first = commit_file(&folder, "a/.git", "f", b"1\n", &[]);
    let second = commit_file(&folder, "a/.git", "f", b"2\n", &[first]);
    branch(&folder, "a/.git", "main", &second);
    folder
}

const CHANGED: &str = r#"{"repo":"demo","from":"HEAD~1"}"#;
const DIFF: &str = r#"{"repo":"demo","from":"HEAD~1","path":"f"}"#;

fn searched(folder: &Folder, pattern: &str) -> String {
    let args = format!(r#"{{"repo":"demo","rev":"HEAD^{{/{pattern}}}"}}"#);
    let found = ask(&folder.at("a"), "git_log", &args);
    format!(
        "{}{}",
        refusal(&found).trim(),
        str_at(&found, "commits.0.subject")
    )
}

/// Текст отказа вместе с тем, что напечатал бы git.
fn refusal(reply: &Json) -> String {
    format!("{} {}", str_at(reply, "error"), str_at(reply, "stderr"))
}

/// Числа в датах заворачиваются, как `int` у git. В сборке без проверки переполнений тест
/// сверяет значения, с проверкой — ещё и отсутствие паники.
#[test]
fn numbers_in_dates_wrap_like_in_git() {
    let folder = two("dates");
    let zone = Zone::fixed(0);
    let texts = [
        "1 2147483648",
        "31:2147483648",
        "9 +6442450944",
        "1a2147483648",
        "9}~6442450944",
        "1/2147483648/9999",
        "1-2147483648-2",
        "2147483648.2.3",
        "9999999999999999999999",
        "2147483648 months ago",
        "2147483649 weeks ago",
        "4294967295 days",
        "2147483648 friday",
        "12 2147483648pm",
        "dec 2147483648 2147483648",
        "1 2147483648 2147483648 2147483648",
        "99999999999 +99999999",
    ];
    for text in texts {
        loop {
            let before = now();
            let output = Command::new("git")
                .arg("-C")
                .arg(folder.at("a"))
                .args(["rev-parse", format!("--since={text}").as_str()])
                .env("TZ", "UTC")
                .output()
                .unwrap();
            let after = now();
            let ours = approxidate(text, before, &zone).0;
            // Недостающее берётся из текущего времени: секунда не должна смениться.
            if before == after {
                let theirs = String::from_utf8(output.stdout).unwrap();
                assert_eq!(format!("--max-age={ours}\n"), theirs, "{text}");
                break;
            }
        }
    }
    folder.write("a/.git/logs/refs/heads/main", b"");
    for text in texts {
        let args = format!(r#"{{"repo":"demo","rev":"main@{{{text}"}}"#);
        assert!(
            ask(&folder.at("a"), "git_log", &args)
                .get("error")
                .is_some()
        );
    }
}

fn regex(pattern: &str) -> Result<Regex, Trouble> {
    let options = Options {
        extended: true,
        ignore_case: false,
    };
    Regex::with_locale(pattern.as_bytes(), options, true)
}

fn is_match(pattern: &str, text: &str) -> bool {
    let mut meter = Meter::new(Clock::default());
    regex(pattern)
        .unwrap()
        .is_match(text.as_bytes(), &mut meter)
}

/// Повтор пустого тела сколько угодно раз — всё то же пустое тело.
#[test]
fn repeated_emptiness_does_not_grow() {
    let started = Instant::now();
    assert!(is_match("^x(a)(){32767}{32767}{32767}y$", "xay"));
    assert!(is_match("^x{0}{32767}{32767}{32767}y$", "y"));
    assert!(!is_match("^x{0}{32767}{32767}{32767}y$", "xy"));
    assert!(is_match("^(^|$){0,32767}{0,32767}a", "a"));
    let once = format!("^a{}$", "{1}".repeat(160_000));
    assert!(is_match(&once, "a"));
    assert!(!is_match(&once, "aa"));
    let many = format!("^a{}$", "*".repeat(160_000));
    assert!(is_match(&many, "aaaa"));
    assert!(!is_match(&many, "ab"));
    assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
}

#[test]
fn expressions_beyond_the_limits_are_refused() {
    let started = Instant::now();
    for pattern in [
        "x{32767}{32767}{32767}",
        "(x{1,255}y){1,255}",
        "(((x+){300}){300}){300}",
    ] {
        assert_eq!(regex(pattern).unwrap_err(), Trouble::TooBig, "{pattern}");
    }
    let deep = format!("{}x{}", "(".repeat(100_000), ")".repeat(100_000));
    assert_eq!(regex(&deep).unwrap_err(), Trouble::TooBig);
    let good = format!("{}x{}", "(".repeat(200), ")".repeat(200));
    assert!(is_match(&good, "x"));
    for pattern in ["x{32768}", "a(", "x{2,1}"] {
        assert_eq!(regex(pattern).unwrap_err(), Trouble::Invalid, "{pattern}");
    }

    let folder = two("regex");
    assert_eq!(searched(&folder, "к(о)(){32767}{32767}{32767}м"), "коммит");
    let refused = searched(&folder, "x{32767}{32767}{32767}");
    assert!(refused.contains("слишком велико"), "{refused}");
    assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());

    // Свои заголовки кусков задаёт настройка репозитория.
    let config = fs::read_to_string(folder.at("a/.git/config")).unwrap();
    let config = format!("{config}[diff \"own\"]\n\txfuncname = x{{32767}}{{32767}}\n");
    folder.write("a/.git/config", config.as_bytes());
    folder.write("a/.gitattributes", b"f diff=own\n");
    let shown = ask(&folder.at("a"), "git_diff", DIFF);
    let error = refusal(&shown);
    assert!(error.contains("слишком велико"), "{}", shown.to_text());
}

/// Настройки, которые включают друг друга веером, в десяток уровней дают миллиарды файлов.
#[test]
fn settings_that_multiply_are_refused() {
    let folder = two("include");
    for level in 0..8 {
        let below = format!("[include]\n\tpath = inc{}\n", level + 1).repeat(12);
        folder.write(&format!("a/.git/inc{level}"), below.as_bytes());
    }
    folder.write("a/.git/inc8", b"[a]\n\tb = 1\n");
    let mut config = fs::read(folder.at("a/.git/config")).unwrap();
    config.extend_from_slice(b"[include]\n\tpath = inc0\n");
    folder.write("a/.git/config", &config);
    let started = Instant::now();
    let shown = ask(&folder.at("a"), "git_log", r#"{"repo":"demo"}"#);
    let error = refusal(&shown);
    assert!(error.contains("слишком много настроек"), "{error}");
    assert!(started.elapsed().as_secs() < 60, "{:?}", started.elapsed());
}

/// Разбор `.gitmodules` не должен для каждого подмодуля просматривать все остальные.
#[test]
fn many_submodules_take_linear_time() {
    let folder = two("modules");
    let mut text = String::new();
    for number in 0..60_000 {
        text.push_str(&format!(
            "[submodule \"m{number}\"]\n\tpath = p{number}\n\turl = u\n\tignore = all\n"
        ));
    }
    folder.write("a/.gitmodules", text.as_bytes());
    let started = Instant::now();
    let shown = ask(&folder.at("a"), "git_changed_files", CHANGED);
    assert_eq!(str_at(&shown, "files.0.path"), "f");
    assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
}

#[test]
fn too_many_attribute_rules_are_refused() {
    let folder = two("attributes");
    folder.write("a/.gitattributes", "a b\n".repeat(1_100_000).as_bytes());
    let shown = ask(&folder.at("a"), "git_diff", DIFF);
    let error = refusal(&shown);
    assert!(error.contains("атрибутов"), "{}", shown.to_text());
    folder.write("a/.gitattributes", "a b\n".repeat(1_000).as_bytes());
    let shown = ask(&folder.at("a"), "git_diff", DIFF);
    assert!(shown.get("error").is_none(), "{}", shown.to_text());
}

/// Размер известен из заголовка объекта: распаковывать его, чтобы отказать, не нужно.
#[test]
fn a_huge_file_is_refused_by_its_header() {
    let folder = Folder::new("huge");
    let git = "a/.git";
    init(&folder, git);
    let blob = object_id("blob", b"huge");
    let half = object_id("blob", b"half");
    // Содержимого в pack нет: попытка прочитать его дала бы другую ошибку.
    let entries = [
        (blob, entry(3, 400_000_000, Link::None, b"")),
        (half, entry(3, 3, Link::None, b"ok\n")),
    ];
    pack(&folder, git, "one", &entries);
    let tree = common::writer::tree_data(&[("100644", "big", blob), ("100644", "ok", half)]);
    let tree = loose(&folder, git, "tree", &tree);
    let commit = common::writer::commit_data(&tree, &[], 5, "а");
    let commit = loose(&folder, git, "commit", &commit);
    branch(&folder, git, "main", &commit);
    let shown = ask(
        &folder.at("a"),
        "git_show_file",
        r#"{"repo":"demo","path":"big"}"#,
    );
    let error = refusal(&shown);
    assert!(error.contains("400000000"), "{}", shown.to_text());
    let shown = ask(
        &folder.at("a"),
        "git_show_file",
        r#"{"repo":"demo","path":"ok"}"#,
    );
    assert_eq!(str_at(&shown, "content"), "ok");
}

/// Испорченная основа дельты берётся из другой копии, как у git.
#[test]
fn a_damaged_base_is_replaced_by_another_copy() {
    let folder = Folder::new("rescue");
    let git = "a/.git";
    init(&folder, git);
    let (base, result) = (
        object_id("blob", b"0123456789"),
        object_id("blob", b"01234ab"),
    );
    let change = delta(10, 7, &[0x90, 5, 2, b'a', b'b']);
    let mut damaged = entry(3, 10, Link::None, b"0123456789");
    let last = damaged.len() - 1;
    damaged[last] ^= 1;
    let entries = [
        (base, damaged),
        (result, entry(7, change.len(), Link::Named(base), &change)),
    ];
    pack(&folder, git, "bad", &entries);
    let mut repo = Repo::open(&folder.at("a")).unwrap();
    assert!(repo.odb.read(&result).is_err());
    loose(&folder, git, "blob", b"0123456789");
    let mut repo = Repo::open(&folder.at("a")).unwrap();
    assert_eq!(repo.odb.read(&result).unwrap().data.as_slice(), b"01234ab");
    assert_eq!(repo.odb.info(&result), Some((Kind::Blob, 7)));
}

/// Рабочее дерево с относительными путями: так его создаёт git 2.48 и новее.
fn linked(name: &str, version: u8) -> Folder {
    let folder = two(name);
    let config = format!(
        "[core]\n\trepositoryformatversion = {version}\n[extensions]\n\trelativeWorktrees = true\n"
    );
    folder.write("a/.git/config", config.as_bytes());
    folder.write("b/.git", b"gitdir: ../a/.git/worktrees/b\n");
    folder.write("a/.git/worktrees/b/gitdir", b"../../../../b/.git\n");
    folder.write("a/.git/worktrees/b/commondir", b"../..\n");
    folder.write("a/.git/worktrees/b/HEAD", b"ref: refs/heads/main\n");
    folder
}

#[test]
fn relative_worktrees_are_read() {
    let folder = linked("relative", 1);
    for root in ["a", "b"] {
        let log = ask(&folder.at(root), "git_log", r#"{"repo":"demo"}"#);
        assert_eq!(str_at(&log, "commits.0.subject"), "коммит", "{root}");
    }
    // Это расширение есть только у репозиториев версии 1.
    let folder = linked("relative-0", 0);
    let log = ask(&folder.at("a"), "git_log", r#"{"repo":"demo"}"#);
    assert!(refusal(&log).contains("relativeworktrees"));
}

/// Хранилища, которые порт не читает, он называет, а не выдаёт за пустой репозиторий.
#[test]
fn unknown_storage_is_named() {
    for (setting, wanted) in [
        ("objectFormat = sha256", "SHA-256"),
        ("refStorage = reftable", "reftable"),
        ("somethingNew = 1", "somethingnew"),
    ] {
        let folder = two("storage");
        let config = format!("[core]\n\trepositoryformatversion = 1\n[extensions]\n\t{setting}\n");
        folder.write("a/.git/config", config.as_bytes());
        folder.write("a/.git/HEAD", b"ref: refs/heads/.invalid\n");
        folder.write("a/.git/reftable/tables.list", b"\0\xff/../x.ref\n");
        let log = ask(&folder.at("a"), "git_log", r#"{"repo":"demo"}"#);
        let text = log.to_text();
        assert!(text.contains(wanted), "{setting}: {text}");
    }
}

/// Из чужого рабочего дерева видны только его собственные ссылки.
#[test]
fn main_worktree_shows_only_its_own_references() {
    let folder = linked("main-worktree", 1);
    let root = folder.at("b");
    let log = |rev: &str| {
        let args = format!(r#"{{"repo":"demo","rev":"{rev}"}}"#);
        ask(&root, "git_log", &args)
    };
    assert_eq!(
        str_at(&log("main-worktree/HEAD"), "commits.0.subject"),
        "коммит"
    );
    assert!(log("main-worktree/refs/heads/main").get("error").is_some());
}

/// Времени `never` нет ни у одной записи журнала: у git это ошибка, а не самая старая запись.
#[test]
fn never_is_not_a_moment_of_the_log() {
    let folder = golden_repos("never");
    let args = r#"{"repo":"demo","rev":"main@{never}"}"#;
    let log = ask(&folder.at("main"), "git_log", args);
    assert!(log.get("error").is_some(), "{}", log.to_text());
}
