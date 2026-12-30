//! Случаи из тестов `git_tools.rs` оригинала и то, чего они не проверяют: аргументы,
//! SHA-256, повреждённый репозиторий, пояса.

mod common;

use ci_bsl_base::MetadataModule;
use ci_git::GitRepo;
use ci_git::moment::{local_moment, parse_moment, parse_offset};
use ci_git::tz::{Local, Zone, by_name, days_from_civil, parse_rule, parse_tzif};
use ci_json::Json;
use ci_tools::Limits;
use ci_tools::bindings::NoBindings;
use common::writer::{
    branch, commit_data, init, loose, loose_name, stored, tree_data, two_versions,
};
use common::{Folder, ask, at, golden_repos, index_of, json, reply, str_at};

const RANGE: &str = r#"{"repo":"demo","from":"HEAD~1","to":"HEAD"}"#;

fn number(value: &Json, path: &str) -> i64 {
    at(value, path).as_i64().unwrap_or(-1)
}

fn simple(name: &str) -> Folder {
    let folder = Folder::new(name);
    two_versions(
        &folder,
        "a/.git",
        &[("a.bsl", "Процедура А()\nКонецПроцедуры\n".as_bytes())],
        &[(
            "a.bsl",
            "Процедура А()\n// правка\nКонецПроцедуры\n".as_bytes(),
        )],
    );
    folder
}

#[test]
fn dates_keep_explicit_offsets_and_range_boundaries() {
    let cases = [
        (
            "2024-02-29",
            false,
            "UTC",
            "2024-02-29T00:00:00+00:00",
            "+00:00",
        ),
        (
            "2024-02-29",
            true,
            "+03:00",
            "2024-02-29T23:59:59+03:00",
            "+03:00",
        ),
        (
            "2024-02-29 04:05",
            false,
            "-05:30",
            "2024-02-29T04:05:00-05:30",
            "-05:30",
        ),
        (
            "2024-02-29T04:05",
            false,
            "Z",
            "2024-02-29T04:05:00+00:00",
            "+00:00",
        ),
    ];
    for (input, end_of_day, tz, text, offset) in cases {
        let moment = parse_moment("repo", input, end_of_day, Some(tz)).unwrap();
        assert_eq!(
            (moment.text.as_str(), moment.offset.as_str()),
            (text, offset)
        );
    }
    for input in ["2024-02-30", "2024-02-29T04:05:06", " -5-01-01", ""] {
        assert!(
            parse_moment("repo", input, false, Some("UTC")).is_err(),
            "{input}"
        );
    }
    assert_eq!(parse_offset("-00:30"), Some(-1800));
    assert_eq!(parse_offset("+14:59"), Some(53_940));
    for text in ["+15:00", "+03:60", "03:00", "+05", "Europe/Moscow", ""] {
        assert_eq!(parse_offset(text), None, "{text}");
    }
}

fn naive(year: i64, month: i64, day: i64, hour: i64, minute: i64) -> i64 {
    days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60
}

fn posix(text: &str) -> Zone {
    assert!(parse_rule(text.as_bytes()).is_some());
    // Файл без единого перехода: действует только правило в его конце.
    let mut raw = Vec::new();
    for _ in 0..2 {
        raw.extend_from_slice(b"TZif2");
        raw.extend_from_slice(&[0; 15]);
        for count in [0u32, 0, 0, 0, 1, 4] {
            raw.extend_from_slice(&count.to_be_bytes());
        }
        raw.extend_from_slice(&[0; 4]);
        raw.extend_from_slice(b"\0\0STD\0");
    }
    raw.extend_from_slice(format!("\n{text}\n").as_bytes());
    parse_tzif(&raw).unwrap()
}

#[test]
fn a_skipped_and_a_repeated_local_hour_differ() {
    let zone = posix("EST5EDT,M3.2.0,M11.1.0");
    let skipped = naive(2024, 3, 10, 2, 30);
    let repeated = naive(2024, 11, 3, 1, 30);
    assert_eq!(zone.local(skipped), Local::Gap);
    assert_eq!(zone.local(repeated), Local::Fold);
    for (moment, diagnostic) in [(skipped, "не существует"), (repeated, "неоднозначен")]
    {
        let error = local_moment("repo", "дата", moment, &zone)
            .unwrap_err()
            .to_text();
        assert!(error.contains(diagnostic), "{error}");
    }
    assert_eq!(zone.local(naive(2024, 7, 1, 0, 0)), Local::One(-4 * 3600));
    assert_eq!(zone.local(naive(2024, 12, 1, 0, 0)), Local::One(-5 * 3600));
    // Южное полушарие: летнее время идёт через Новый год.
    let zone = posix("AEST-10AEDT,M10.1.0,M4.1.0/3");
    assert_eq!(zone.local(naive(2024, 1, 1, 0, 0)), Local::One(11 * 3600));
    assert_eq!(zone.local(naive(2024, 7, 1, 0, 0)), Local::One(10 * 3600));
}

/// Настоящая база поясов; без неё пояс неизвестен, как у оригинала.
#[test]
fn the_zone_database_is_read_when_present() {
    assert!(by_name("Нет/Такого").is_none());
    assert!(by_name("../../etc/passwd").is_none());
    let zone = match by_name("Europe/Berlin") {
        Some(zone) => zone,
        None => return,
    };
    assert_eq!(zone.local(naive(2024, 3, 31, 2, 30)), Local::Gap);
    assert_eq!(zone.local(naive(2024, 10, 27, 2, 30)), Local::Fold);
    assert_eq!(zone.local(naive(2050, 7, 1, 0, 0)), Local::One(7200));
}

#[test]
fn damaged_zone_files_are_refused() {
    let mut raw = b"TZif2".to_vec();
    raw.extend_from_slice(&[0; 15]);
    raw.extend_from_slice(&[0xff; 24]);
    raw.extend_from_slice(&[0; 100]);
    assert!(parse_tzif(&raw).is_none());
    for cut in 0..raw.len() {
        let _ = parse_tzif(&raw[..cut]);
    }
    for rule in [
        "",
        "EST",
        "EST5EDT,M13.1.0,M1.1.0",
        "EST5EDT,M3.2.0",
        "<+03",
        "EST999",
    ] {
        assert!(parse_rule(rule.as_bytes()).is_none(), "{rule}");
    }
}

#[test]
fn disabled_and_absent_repositories_explain_themselves() {
    let answer = json(&ci_git::disabled("demo").text);
    assert!(str_at(&answer, "error").contains("не включён"));
    assert!(str_at(&answer, "hint").contains("git = true"));
    let folder = Folder::new("absent");
    folder.write("a/.git", b"gitdir: missing-git-directory\n");
    let answer = ask(&folder.at("a"), "git_log", r#"{"repo":"demo"}"#);
    assert!(str_at(&answer, "error").contains("не удалось обнаружить git-репозиторий"));
    assert_eq!(str_at(&answer, "configured_path"), folder.at("a"));
}

#[test]
fn a_shallow_history_is_refused() {
    let folder = golden_repos("shallow");
    let answer = ask(&folder.at("shallow"), "git_log", r#"{"repo":"demo"}"#);
    assert!(str_at(&answer, "error").contains("обрезана"));
    assert!(str_at(&answer, "hint").contains("--unshallow"));
}

#[test]
fn a_change_is_counted_from_the_root() {
    let folder = simple("root");
    let answer = ask(&folder.at("a"), "git_changed_files", RANGE);
    assert_eq!(number(&answer, "files_changed"), 1);
    assert_eq!(str_at(&answer, "files.0.path"), "a.bsl");
    assert_eq!(str_at(&answer, "files.0.status"), "M");
    assert_eq!(number(&answer, "files.0.insertions"), 1);
    let empty = r#"{"repo":"demo","from":"HEAD","to":"HEAD"}"#;
    let answer = ask(&folder.at("a"), "git_changed_files", empty);
    assert_eq!(at(&answer, "empty_range").as_bool(), Some(true));
    assert_eq!(at(&answer, "files").to_text(), "[]");
}

#[test]
fn paths_are_relative_to_the_indexed_folder() {
    let folder = Folder::new("inner");
    init(&folder, "a/.git");
    let mut parents = Vec::new();
    for (time, text) in [(1, "Процедура Х()\n"), (2, "Процедура Х()\n// правка\n")]
    {
        let blob = loose(&folder, "a/.git", "blob", text.as_bytes());
        let base = loose(
            &folder,
            "a/.git",
            "tree",
            &tree_data(&[("100644", "x.bsl", blob)]),
        );
        let root = loose(
            &folder,
            "a/.git",
            "tree",
            &tree_data(&[("40000", "base", base)]),
        );
        let commit = commit_data(&root, &parents, time, "правка");
        parents = vec![loose(&folder, "a/.git", "commit", &commit)];
    }
    branch(&folder, "a/.git", "main", &parents[0]);
    std::fs::create_dir_all(folder.path.join("a/base")).unwrap();
    let root = folder.at("a/base");
    let answer = ask(&root, "git_changed_files", RANGE);
    assert_eq!(str_at(&answer, "files.0.path"), "x.bsl");
    let shown = ask(
        &root,
        "git_show_file",
        r#"{"repo":"demo","path":"x.bsl","rev":"HEAD"}"#,
    );
    assert!(str_at(&shown, "content").contains("правка"));
}

#[test]
fn a_date_chooses_the_last_commit_before_it() {
    let folder = simple("dates");
    let root = folder.at("a");
    // Коммиты 2020-01-01 10:00 и 2020-01-02 10:00 по Москве.
    let log = |rev: &str, tz: &str| {
        let args = format!(r#"{{"repo":"demo","rev":"{rev}","tz":"{tz}"}}"#);
        ask(&root, "git_log", &args)
    };
    let answer = log("2020-01-02", "+03:00");
    assert_eq!(str_at(&answer, "rev.resolved_as"), "date");
    assert_eq!(str_at(&answer, "rev.timezone"), "+03:00");
    assert_eq!(str_at(&answer, "commits.0.subject"), "второй");
    let answer = log("2020-01-01 23:00", "-11:00");
    assert_eq!(str_at(&answer, "commits.0.subject"), "второй");
    let answer = log("2020-01-01 23:00", "Z");
    assert_eq!(str_at(&answer, "commits.0.subject"), "первый");
    let answer = log("2010-01-01", "UTC");
    assert!(str_at(&answer, "error").contains("не найден коммит"));
    assert_eq!(str_at(&answer, "input"), "2010-01-01");
}

#[test]
fn files_are_grouped_by_module_and_by_layout() {
    let folder = Folder::new("objects");
    init(&folder, "a/.git");
    let mut parents = Vec::new();
    for (time, text) in [(1, "первая\n"), (2, "вторая\n")] {
        let blob = loose(&folder, "a/.git", "blob", text.as_bytes());
        let tree = |entries: &[(&str, &str, ci_git::oid::Oid)]| {
            loose(&folder, "a/.git", "tree", &tree_data(entries))
        };
        let module = tree(&[("100644", "ObjectModule.bsl", blob)]);
        let documents = tree(&[("40000", "Документ", module)]);
        let unknown = tree(&[("40000", "Объект", module)]);
        let base = tree(&[
            ("40000", "Documents", documents),
            ("40000", "Неизвестная", unknown),
        ]);
        let external = tree(&[("40000", "Обработка", module)]);
        let extensions = tree(&[("40000", "Расширение", module)]);
        let root = tree(&[
            ("40000", "External", external),
            ("40000", "base", base),
            ("40000", "extensions", extensions),
            ("100644", "свой.bsl", blob),
        ]);
        let commit = commit_data(&root, &parents, time, "правка");
        parents = vec![loose(&folder, "a/.git", "commit", &commit)];
    }
    branch(&folder, "a/.git", "main", &parents[0]);
    let index = index_of(&folder.at("a"));
    let module = MetadataModule {
        object_name: "Catalogs.Товары.Form.Форма".to_string(),
        code_path: Some("свой.bsl".to_string()),
        ..MetadataModule::default()
    };
    let repo = GitRepo {
        alias: "demo",
        index: &index,
        git_path: None,
        language: "bsl",
        bindings: &NoBindings,
        modules: &[module],
    };
    let answer = ci_git::call(
        &repo,
        "git_changes_by_object",
        &json(RANGE),
        &Limits::standard(),
    );
    let answer = json(&answer.unwrap().text);
    let mut found = Vec::new();
    for object in at(&answer, "objects").as_array().unwrap() {
        let kind = at(object, "meta_type").as_str().unwrap_or("-");
        found.push(format!("{} {kind}", str_at(object, "object_name")));
    }
    assert_eq!(
        found,
        [
            "Catalogs.Товары.Form.Форма Catalog",
            "Документ Document",
            "Обработка -",
            "Расширение Extension",
        ]
    );
    assert_eq!(number(&answer, "ungrouped.files_changed"), 1);
    assert_eq!(number(&answer, "totals.files_changed"), 5);
}

#[test]
fn renames_binaries_and_limits() {
    let folder = Folder::new("renames");
    let text = "Процедура А()\nКонецПроцедуры\n".as_bytes();
    two_versions(
        &folder,
        "a/.git",
        &[("старый.bsl", text), ("bin.dat", &[0, 1, 2, 3])],
        &[("новый.bsl", text), ("bin.dat", &[0, 7, 8, 9])],
    );
    let root = folder.at("a");
    let answer = ask(&root, "git_changed_files", RANGE);
    assert_eq!(str_at(&answer, "files.0.path"), "bin.dat");
    assert_eq!(at(&answer, "files.0.binary").as_bool(), Some(true));
    assert_eq!(number(&answer, "files.0.insertions"), 0);
    assert_eq!(str_at(&answer, "files.1.path"), "новый.bsl");
    assert_eq!(str_at(&answer, "files.1.status"), "R");
    assert_eq!(str_at(&answer, "files.1.old_path"), "старый.bsl");
    let one = r#"{"repo":"demo","from":"HEAD~1","to":"HEAD","limit":1}"#;
    let answer = ask(&root, "git_changed_files", one);
    assert_eq!(at(&answer, "files").as_array().unwrap().len(), 1);
    assert_eq!(number(&answer, "files_changed"), 2);
    assert_eq!(at(&answer, "truncated").as_bool(), Some(true));
}

#[test]
fn line_ranges_and_the_byte_order_mark() {
    let folder = Folder::new("lines");
    let bom = "\u{feff}#Если Сервер Тогда\nПроцедура А()\nКонецПроцедуры\n";
    let files: [(&str, &[u8]); 2] = [("Module.bsl", bom.as_bytes()), ("a.txt", b"a\nb\nc\n")];
    two_versions(&folder, "a/.git", &files, &files);
    let show = |args: &str| ask(&folder.at("a"), "git_show_file", args);
    let answer = show(r#"{"repo":"demo","path":"a.txt","line_start":2,"line_end":3}"#);
    assert_eq!(str_at(&answer, "content"), "b\nc");
    assert_eq!(number(&answer, "lines_total"), 3);
    let answer = show(r#"{"repo":"demo","path":"a.txt","line_start":10}"#);
    assert_eq!(at(&answer, "content").as_str(), Some(""));
    let answer = show(r#"{"repo":"demo","path":"a.txt","line_start":0}"#);
    assert!(str_at(&answer, "error").contains(">= 1"));
    let answer = show(r#"{"repo":"demo","path":"Module.bsl"}"#);
    let whole = "#Если Сервер Тогда\nПроцедура А()\nКонецПроцедуры";
    assert_eq!(str_at(&answer, "content"), whole);
    let answer = show(r#"{"repo":"demo","path":"Module.bsl","line_start":1,"line_end":1}"#);
    assert_eq!(str_at(&answer, "content"), "#Если Сервер Тогда");
}

#[test]
fn a_diff_of_text_binary_and_missing_files() {
    let folder = Folder::new("diff");
    two_versions(
        &folder,
        "a/.git",
        &[
            ("a.bsl", "Процедура А()\n".as_bytes()),
            ("bin.dat", &[0, 1, 2]),
        ],
        &[
            ("a.bsl", "Процедура А()\n// правка\n".as_bytes()),
            ("bin.dat", &[0, 4, 5]),
        ],
    );
    let diff = |path: &str| {
        let args = format!(r#"{{"repo":"demo","from":"HEAD~1","to":"HEAD","path":"{path}"}}"#);
        ask(&folder.at("a"), "git_diff", &args)
    };
    assert!(str_at(&diff("a.bsl"), "patch").contains("\n+// правка"));
    let binary = diff("bin.dat");
    assert_eq!(at(&binary, "binary").as_bool(), Some(true));
    assert_eq!(at(&binary, "patch").as_str(), Some(""));
    assert!(str_at(&diff("нет-такого.bsl"), "error").contains("отсутствует в обоих снимках"));
}

/// Ожидания — ответы `git diff` 2.43 на таком же репозитории.
#[test]
fn settings_change_the_diff() {
    let folder = Folder::new("settings");
    let mut old = String::new();
    for number in 1..10 {
        old.push_str(&format!("строка {number}\n"));
    }
    let new = format!("{old}ещё\n");
    two_versions(
        &folder,
        "a/.git",
        &[
            ("old.txt", old.as_bytes()),
            ("same.txt", old.as_bytes()),
            ("t.sh", b"  main ( ) x\n1\n2\n3\n4\n5\n"),
        ],
        &[
            ("new.txt", new.as_bytes()),
            ("same.txt", new.as_bytes()),
            ("t.sh", b"  main ( ) x\n1\n2\n3\n4\n6\n"),
        ],
    );
    folder.write("a/.git/config", b"[core]\n\tbigFileThreshold = 50\n");
    folder.write("a/.git/info/attributes", b"*.sh diff=bash\n");
    // Скобку тела git требует только после слова function.
    let args = r#"{"repo":"demo","from":"HEAD~1","to":"HEAD","path":"t.sh"}"#;
    let shown = ask(&folder.at("a"), "git_diff", args);
    assert!(
        str_at(&shown, "patch").contains("\n@@ -3,4 +3,4 @@ main ( )\n"),
        "{}",
        shown.to_text()
    );
    // Файл длиннее порога двоичный, если его не прочёл поиск переименований.
    let shown = ask(&folder.at("a"), "git_changed_files", RANGE);
    let files = at(&shown, "files").as_array().unwrap();
    let seen: Vec<(&str, bool, i64)> = files
        .iter()
        .map(|file| {
            let binary = at(file, "binary").as_bool().unwrap();
            (str_at(file, "path"), binary, number(file, "insertions"))
        })
        .collect();
    assert_eq!(
        seen,
        [
            ("new.txt", false, 1),
            ("same.txt", true, 0),
            ("t.sh", false, 1)
        ]
    );
    let args = r#"{"repo":"demo","from":"HEAD~1","to":"HEAD","path":"same.txt"}"#;
    let shown = ask(&folder.at("a"), "git_diff", args);
    assert_eq!(
        at(&shown, "binary").as_bool(),
        Some(true),
        "{}",
        shown.to_text()
    );
}

/// С `log.follow` история файла продолжается под прежним именем.
#[test]
fn history_follows_a_rename_when_asked() {
    let folder = Folder::new("follow");
    let (kept, moved) = (("same.txt", &b"1\n"[..]), &b"2\n3\n4\n"[..]);
    two_versions(
        &folder,
        "a/.git",
        &[kept, ("old.txt", moved)],
        &[("new.txt", moved), kept],
    );
    let total = || {
        let args = r#"{"repo":"demo","path":"new.txt"}"#;
        number(&ask(&folder.at("a"), "git_log", args), "total")
    };
    assert_eq!(total(), 1);
    folder.write("a/.git/config", b"[log]\n\tfollow = true\n");
    assert_eq!(total(), 2);
}

/// Без `git` оригинал не работает вовсе, а порт читает подмены так же, как он.
#[test]
fn replaced_objects_are_followed() {
    let folder = simple("replace");
    let new = "Процедура А()\n// правка\nКонецПроцедуры\n".as_bytes();
    let new = ci_git::sha1::object_id("blob", new);
    let other = loose(&folder, "a/.git", "blob", "замена\n".as_bytes());
    let name = format!("a/.git/refs/replace/{}", new.to_hex());
    folder.write(&name, format!("{}\n", other.to_hex()).as_bytes());
    let shown = ask(
        &folder.at("a"),
        "git_show_file",
        r#"{"repo":"demo","path":"a.bsl"}"#,
    );
    assert_eq!(str_at(&shown, "content"), "замена");
}

#[test]
fn unsupported_formats_and_damaged_objects_are_named() {
    let folder = Folder::new("formats");
    init(&folder, "a/.git");
    let config = "[core]\n\trepositoryformatversion = 1\n[extensions]\n\tobjectformat = sha256\n";
    folder.write("a/.git/config", config.as_bytes());
    let answer = ask(&folder.at("a"), "git_log", r#"{"repo":"demo"}"#);
    assert!(answer.to_text().contains("SHA-256"), "{}", answer.to_text());

    let folder = simple("damaged");
    let new = "Процедура А()\n// правка\nКонецПроцедуры\n".as_bytes();
    let name = format!(
        "a/.git/{}",
        loose_name(&ci_git::sha1::object_id("blob", new))
    );
    let args = r#"{"repo":"demo","path":"a.bsl"}"#;
    for data in [
        Vec::new(),
        b"x".to_vec(),
        stored(b"blob 5\0abc"),
        stored(b"blip 3\0abc"),
    ] {
        folder.write(&name, &data);
        for tool in ["git_show_file", "git_diff"] {
            let answer = ask(&folder.at("a"), tool, args);
            // `git_diff` без `from` и `to` сравнивает HEAD с собой и файла не читает.
            let is_read = tool == "git_show_file";
            assert_eq!(
                answer.get("error").is_some(),
                is_read,
                "{tool}: {}",
                answer.to_text()
            );
        }
        let answer = ask(&folder.at("a"), "git_changed_files", RANGE);
        assert!(answer.get("error").is_some(), "{}", answer.to_text());
    }
}

#[test]
fn arguments_are_checked_like_by_serde() {
    let cases = [
        ("git_log", r#"{}"#, "missing field `repo`"),
        ("git_log", r#"{"repo":5}"#, "invalid type"),
        ("git_diff", r#"{"repo":"a"}"#, "missing field `path`"),
        ("git_log", r#"{"repo":"a","limit":-1}"#, "invalid value"),
        ("git_log", r#"{"repo":"a","limit":1.5}"#, "invalid type"),
    ];
    for (tool, args, text) in cases {
        let refusal = ci_git::check_args(tool, &json(args)).unwrap();
        assert!(refusal.is_error);
        assert!(
            refusal.text.contains(text),
            "{tool} {args}: {}",
            refusal.text
        );
        assert_eq!(reply("/нет", None, tool, &json(args)).text, refusal.text);
    }
    for args in [
        r#"{"repo":"a","limit":null}"#,
        r#"{"repo":"a","неизвестный":1}"#,
    ] {
        assert!(
            ci_git::check_args("git_log", &json(args)).is_none(),
            "{args}"
        );
    }
}

#[test]
fn six_tools_are_described() {
    let mut names = Vec::new();
    for spec in ci_git::specs() {
        names.push(spec.name);
        assert!(!spec.description.is_empty());
        assert!(
            spec.input_schema.get("properties").is_some(),
            "{}",
            spec.name
        );
    }
    assert_eq!(
        names,
        [
            "git_changed_files",
            "git_changed_functions",
            "git_changes_by_object",
            "git_diff",
            "git_log",
            "git_show_file",
        ]
    );
    let folder = simple("other");
    let index = index_of(&folder.at("a"));
    let repo = GitRepo {
        alias: "demo",
        index: &index,
        git_path: None,
        language: "",
        bindings: &NoBindings,
        modules: &[],
    };
    let other = ci_git::call(&repo, "search_text", &json("{}"), &Limits::standard());
    assert!(other.is_none());
}
