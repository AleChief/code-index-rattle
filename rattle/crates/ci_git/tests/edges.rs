//! Редкие ветки настроек и сравнения. Ожидания — ответы git 2.43.

mod common;

use ci_git::clock::{Clock, Meter};
use ci_git::config::Config;
use ci_git::ere::{Options, Regex, Trouble};
use ci_git::oid::Oid;
use ci_git::pathspec::Pathspec;
use ci_git::repo::is_git_dir;
use ci_git::wildmatch::wildmatch;
use common::writer::{self, two_versions};
use common::{Folder, ask, at, str_at};

#[test]
fn several_magic_words_in_a_pathspec() {
    let found = |spec: &str, path: &str| {
        let spec = Pathspec::parse(&[spec.to_string()], "Sub/", None, "").unwrap();
        spec.matches(
            path.as_bytes(),
            false,
            &mut Meter::new(Clock::default()),
            |_| false,
        )
    };
    assert!(found(":(top,icase)sub/a.BSL", "Sub/A.bsl"));
    assert!(!found(":(top,icase)a.BSL", "Sub/A.bsl"));
    assert!(found(":(icase,top)B.TXT", "b.txt"));
    assert!(found(":(icase)a.BSL", "Sub/A.bsl"));
    let spec = ":(icase\\,top)b.txt".to_string();
    let refusal = Pathspec::parse(&[spec], "", None, "").err();
    assert_eq!(
        refusal.as_deref(),
        Some("fatal: Invalid pathspec magic 'icase\\,top' in ':(icase\\,top)b.txt'")
    );
}

#[test]
fn control_characters_in_a_wildcard() {
    for (text, expected) in [
        ("x\u{1}", true),
        ("x\u{1f}", true),
        ("x ", false),
        ("x\u{7f}", true),
    ] {
        assert_eq!(
            wildmatch(b"x[[:cntrl:]]", text.as_bytes(), 0),
            expected,
            "{text:?}"
        );
    }
}

#[test]
fn named_classes_in_a_regular_expression() {
    let regex = |pattern: &str| {
        let options = Options {
            extended: true,
            ignore_case: false,
        };
        Regex::with_locale(pattern.as_bytes(), options, true)
    };
    let is_match = |pattern: &str, text: &str| {
        let mut meter = Meter::new(Clock::default());
        regex(pattern)
            .unwrap()
            .is_match(text.as_bytes(), &mut meter)
    };
    let name = "^ *[[:upper:]][[:lower:]]+";
    assert!(is_match(name, "  Alpha here"));
    assert!(!is_match(name, "  alpha here"));
    assert!(is_match("^[[:digit:]-]+$", "1-2"));
    for wrong in ["[[:digit:]", "[[:digit:x]]", "[[:nope:]]"] {
        assert_eq!(regex(wrong).err(), Some(Trouble::Invalid), "{wrong}");
    }
}

/// Настройку без значения git пишет как `'ключ'=`. Переменную окружения видит только новый процесс, поэтому тест
/// запускает сам себя.
#[test]
fn settings_from_the_environment() {
    if let Ok(expected) = std::env::var("CI_GIT_EXPECTED") {
        let mut config = Config::default();
        config.add_environment().unwrap();
        assert_eq!(format!("{:?}", config.entries), expected);
        return;
    }
    let one = |key: &str, value: Option<&str>| (key.to_string(), value.map(str::to_string));
    for (line, expected) in [
        ("'a.b'=", vec![one("a.b", None)]),
        ("'a.b'='c d'", vec![one("a.b", Some("c d"))]),
        (
            "'a.b=c' 'd.e'=",
            vec![one("a.b", Some("c")), one("d.e", None)],
        ),
        (
            "'a.b'= 'd.e'='1'",
            vec![one("a.b", None), one("d.e", Some("1"))],
        ),
    ] {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "settings_from_the_environment"])
            .env_remove("GIT_CONFIG_COUNT")
            .env("GIT_CONFIG_PARAMETERS", line)
            .env("CI_GIT_EXPECTED", format!("{expected:?}"))
            .output()
            .unwrap();
        assert!(output.status.success(), "{line}: {output:?}");
    }
}

#[test]
fn folder_instead_of_head_is_not_a_repository() {
    let folder = Folder::new("head-folder");
    for name in ["a", "b"] {
        folder.write(&format!("{name}/objects/x"), b"");
        folder.write(&format!("{name}/refs/x"), b"");
    }
    folder.write("a/HEAD", b"ref: refs/heads/main\n");
    folder.write("b/HEAD/x", b"");
    assert!(is_git_dir(&folder.at("a")));
    assert!(!is_git_dir(&folder.at("b")));
}

#[test]
fn brackets_in_an_attribute_pattern() {
    let folder = Folder::new("attribute-brackets");
    let old = [("a.txt", &b"1\n"[..]), ("c.txt", &b"1\n"[..])];
    let new = [("a.txt", &b"2\n"[..]), ("c.txt", &b"2\n"[..])];
    two_versions(&folder, "a/.git", &old, &new);
    folder.write("a/.git/info/attributes", b"[ab].txt -diff\n");
    let is_binary = |path: &str| {
        let args = format!(r#"{{"repo":"demo","from":"HEAD~1","to":"HEAD","path":"{path}"}}"#);
        let answer = ask(&folder.at("a"), "git_diff", &args);
        at(&answer, "binary").as_bool()
    };
    assert_eq!(is_binary("a.txt"), Some(true));
    assert_eq!(is_binary("c.txt"), Some(false));
}

/// Сходство переименованных файлов не зависит от вида концов строк.
#[test]
fn rename_with_other_line_ends() {
    let folder = Folder::new("rename-crlf");
    let mut old = String::new();
    let mut new = String::new();
    for number in 0..12 {
        old.push_str(&format!("line {number} of the text\n"));
        match number {
            3 => new.push_str("other\r\n"),
            _ => new.push_str(&format!("line {number} of the text\r\n")),
        }
    }
    let (old, new) = ([("lf.txt", old.as_bytes())], [("crlf.txt", new.as_bytes())]);
    two_versions(&folder, "a/.git", &old, &new);
    let range = r#"{"repo":"demo","from":"HEAD~1","to":"HEAD"}"#;
    let answer = ask(&folder.at("a"), "git_changed_files", range);
    assert_eq!(str_at(&answer, "files.0.path"), "crlf.txt");
    assert_eq!(str_at(&answer, "files.0.old_path"), "lf.txt");
}

/// Родители слияния идут от нового к старому. Дату до 1970 года git читает как число без знака, то есть как самую новую.
#[test]
fn a_date_before_1970_is_the_newest_one() {
    let folder = Folder::new("negative-date");
    writer::init(&folder, "r/.git");
    let tree = writer::loose(&folder, "r/.git", "tree", b"");
    let new = writer::commit_data(&tree, &[], 1_600_000_000, "seed new");
    let new = writer::loose(&folder, "r/.git", "commit", &new);
    let text = String::from_utf8(writer::commit_data(&tree, &[], 77, "seed old")).unwrap();
    let old = writer::loose(
        &folder,
        "r/.git",
        "commit",
        text.replace(" 77 ", " -77 ").as_bytes(),
    );
    let merge = writer::commit_data(&tree, &[new, old], 1_700_000_000, "merge");
    let merge = writer::loose(&folder, "r/.git", "commit", &merge);
    writer::branch(&folder, "r/.git", "main", &merge);
    let answer = ask(&folder.at("r"), "git_log", r#"{"repo":"demo"}"#);
    assert_eq!(str_at(&answer, "commits.1.subject"), "seed old");
    assert_eq!(str_at(&answer, "commits.2.subject"), "seed new");
}

/// Местное время до 1970 года git 2.43 не показывает; текст отказа — его.
#[test]
fn local_time_before_the_epoch_is_refused_in_the_words_of_git() {
    let refusal = |time, offset| ci_git::object::strict_date(time, offset).unwrap_err();
    let start = "fatal: Timestamp before Unix epoch:";
    assert_eq!(refusal(100, -300), format!("{start} 100 -300"));
    assert_eq!(refusal(100, -30), format!("{start} 100 -030"));
}

/// Файл в старой кодировке git показывает, а оригинал отвечал пустым патчем без объяснения.
#[test]
fn patch_of_a_file_not_in_utf8() {
    let folder = Folder::new("patch-cp1251");
    let old = [("a.txt", &b"\xef\xf0\xe8\nx\n"[..])];
    let new = [("a.txt", &b"\xef\xf0\xe8\ny\n"[..])];
    two_versions(&folder, "a/.git", &old, &new);
    let args = r#"{"repo":"demo","from":"HEAD~1","to":"HEAD","path":"a.txt"}"#;
    let answer = ask(&folder.at("a"), "git_diff", args);
    assert_eq!(at(&answer, "binary").as_bool(), Some(false));
    assert!(str_at(&answer, "patch").ends_with(" \u{fffd}\u{fffd}\u{fffd}\n-x\n+y\n"));
    assert!(str_at(&answer, "note").contains("не в UTF-8"));
}

/// Подмодуль `three.js` и файл с именем не в UTF-8 пропускаются с объяснением, остальное разбирается.
#[test]
fn changed_functions_skip_what_has_no_content() {
    let folder = Folder::new("skip-odd");
    let git = "r/.git";
    writer::init(&folder, git);
    let mut parents = Vec::new();
    for (number, body) in [
        &b"def f():\n    return 1\n"[..],
        &b"def f():\n    return 2\n"[..],
    ]
    .iter()
    .enumerate()
    {
        let blob = writer::loose(&folder, git, "blob", body);
        let mut inner = Oid { bytes: [7; 20] };
        inner.bytes[0] = number as u8;
        let mut tree =
            writer::tree_data(&[("100644", "a.py", blob), ("160000", "three.js", inner)]);
        tree.extend_from_slice(b"100644 \xcf\xf0.py\0");
        tree.extend_from_slice(&blob.bytes);
        let tree = writer::loose(&folder, git, "tree", &tree);
        let time = 1_600_000_000 + number as u64;
        let commit = writer::commit_data(&tree, &parents, time, "правка");
        parents = vec![writer::loose(&folder, git, "commit", &commit)];
    }
    writer::branch(&folder, git, "main", &parents[0]);
    let args = r#"{"repo":"demo","from":"HEAD~1"}"#;
    let answer = ask(&folder.at("r"), "git_changed_functions", args);
    assert_eq!(
        str_at(&answer, "functions.0.path"),
        "a.py",
        "{}",
        answer.to_text()
    );
    assert_eq!(at(&answer, "functions_total").as_i64(), Some(1));
    assert_eq!(at(&answer, "files_skipped_total").as_i64(), Some(2));
    assert_eq!(str_at(&answer, "files_skipped.0.reason"), "подмодуль");
    assert_eq!(
        str_at(&answer, "files_skipped.1.reason"),
        "имя файла не в UTF-8"
    );
}
