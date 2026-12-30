//! Обход папки и состав индекса. Ожидания — из тестов `indexer/mod.rs`,
//! `indexer/config.rs` и `daemon_core/language_detect.rs`.

use ci_base::index::{Category, Index};
use ci_base::segment::Names;
use ci_index::{Options, build_index, build_with_problems, default_options, detect_language};
use common::{Folder, entry, paths};

mod common;

fn build(folder: &Folder) -> Index {
    let (index, problems) = build_with_problems(&folder.text(), &default_options()).unwrap();
    assert_eq!(problems, []);
    index
}

#[test]
fn fields_of_an_entry() {
    let folder = Folder::new();
    folder.write("src/main.py", b"def f():\n    pass\n\n");
    folder.write("readme.md", "# Проект\nтекст".as_bytes());
    folder.write("web/index.html", b"<p>");
    folder.date("readme.md", 1_700_000_000);
    let index = build(&folder);
    assert_eq!(index.root, folder.text());
    assert_eq!(
        paths(&index),
        ["readme.md", "src/main.py", "web/index.html"]
    );

    let text = entry(&index, "readme.md");
    assert_eq!(
        (text.language.as_str(), text.category, text.also_text),
        ("text", Category::Text, false)
    );
    assert_eq!(
        text.content_hash,
        ci_base::hash::sha256_hex("# Проект\nтекст".as_bytes())
    );
    assert_eq!(
        (text.size, text.mtime, text.lines_total),
        (25, 1_700_000_000, 2)
    );
    assert_eq!(text.content, "# Проект\nтекст");
    assert!(
        ci_index::clock::parse(&text.indexed_at).is_some(),
        "{}",
        text.indexed_at
    );

    let code = entry(&index, "src/main.py");
    assert_eq!(
        (code.language.as_str(), code.category, code.also_text),
        ("python", Category::Code, false)
    );
    assert_eq!(code.lines_total, 3);
    let page = entry(&index, "web/index.html");
    assert_eq!(
        (page.language.as_str(), page.category, page.also_text),
        ("html", Category::Code, true)
    );
}

#[test]
fn skips_binary_excluded_and_service_folders() {
    let folder = Folder::new();
    folder.write("main.py", b"y = 2\n");
    folder.write("image.png", b"\x89PNG\r\n\x1a\n");
    folder.write("Module.bsl", b"\xFF\xFF\xFF\x7Fdata");
    folder.write("zero.md", b"a\0b");
    for dir in [
        "target",
        "node_modules",
        ".git",
        ".code-index",
        "a/b/dist",
        "vendor/.code-index",
    ] {
        folder.write(&format!("{dir}/debug.py"), b"x = 1\n");
    }
    // Сам `.gitignore` оригинал не читает, поэтому и порт тоже.
    folder.write(".gitignore", b"ignored.py\n");
    folder.write("ignored.py", b"x = 1\n");
    folder.write("bin/tool.py", b"x = 1\n");
    folder.write("target.py", b"x = 1\n");
    let index = build(&folder);
    assert_eq!(
        paths(&index),
        ["bin/tool.py", "ignored.py", "main.py", "target.py"]
    );
}

#[test]
fn saved_index_is_not_indexed() {
    let folder = Folder::new();
    folder.write("a.py", b"x\n");
    let index = build(&folder);
    ci_index::save(&index, &folder.path(".code-index/index.json")).unwrap();
    let (index, stats) = ci_index::refresh(index, &default_options()).unwrap();
    assert_eq!(paths(&index), ["a.py"]);
    assert_eq!(
        (stats.added, stats.changed, stats.removed, stats.unchanged),
        (0, 0, 0, 1)
    );
}

#[test]
fn symbolic_links_are_not_followed() {
    use std::os::unix::fs::symlink;
    let folder = Folder::new();
    folder.write("real/a.py", b"x\n");
    symlink(".", folder.root.join("loop")).unwrap();
    symlink("../real", folder.root.join("real/again")).unwrap();
    symlink("real/a.py", folder.root.join("link.py")).unwrap();
    symlink("nowhere", folder.root.join("dangling.py")).unwrap();
    symlink("/", folder.root.join("system")).unwrap();
    assert_eq!(paths(&build(&folder)), ["real/a.py"]);
    // Ссылка на сам корень раскрывается.
    symlink(&folder.root, folder.root.join("real/root")).unwrap();
    let index = build_index(&folder.path("real/root"), &default_options()).unwrap();
    assert_eq!(
        (index.root.as_str(), paths(&index)),
        (folder.text().as_str(), vec!["real/a.py".to_string()])
    );
}

#[test]
fn unusual_names() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let folder = Folder::new();
    folder.write("с пробелом.md", b"1");
    folder.write("новая\nстрока.py", b"1");
    folder.write("a\\b.py", b"1");
    for (name, text) in [(&b"bad\xff.py"[..], "1"), (&b"bad\xfe.py"[..], "2")] {
        std::fs::write(folder.root.join(OsStr::from_bytes(name)), text).unwrap();
    }
    let index = build(&folder);
    // Два имени не в UTF-8 дают один путь: остаётся одна запись, как в базе оригинала.
    assert_eq!(
        paths(&index),
        [
            "a/b.py",
            "bad\u{FFFD}.py",
            "новая\nстрока.py",
            "с пробелом.md"
        ]
    );
    assert_eq!(entry(&index, "bad\u{FFFD}.py").content, "1");
}

#[test]
fn very_deep_folders_do_not_overflow_the_stack() {
    let folder = Folder::new();
    let mut path = String::new();
    for _ in 0..1500 {
        path.push_str("d/");
    }
    folder.write(&format!("{path}x.py"), b"1");
    assert_eq!(build(&folder).files.len(), 1);
}

/// Путь длиннее 4095 байт ОС не принимает. Недоступен один файл, а не вся его папка.
#[test]
fn unreachable_name_does_not_hide_its_neighbours() {
    let folder = Folder::new();
    let long = "д".repeat(100);
    let room = 4095 - folder.text().len() - "/a/".len() - "/9.py".len();
    let mut deep = "d/".repeat(room / 2 - 60);
    for number in 0..5 {
        folder.write(&format!("a/{deep}{number}.py"), b"1");
        // Своя папка: порядок имён в ней задаёт диск.
        folder.write(&format!("a/{deep}{number}{}.py", &long[..100]), b"1");
    }
    // Папка наверху получает имя подлиннее, и длинные имена становятся недоступны.
    let top = "a".repeat(60);
    std::fs::rename(folder.root.join("a"), folder.root.join(&top)).unwrap();
    deep.insert_str(0, &format!("{top}/"));
    let (index, problems) = build_with_problems(&folder.text(), &default_options()).unwrap();
    let wanted: Vec<String> = (0..5).map(|n| format!("{deep}{n}.py")).collect();
    assert_eq!(paths(&index), wanted);
    let mut named: Vec<String> = problems.into_iter().map(|p| p.path).collect();
    named.sort();
    let wanted: Vec<String> = (0..5)
        .map(|n| format!("{deep}{n}{}.py", &long[..100]))
        .collect();
    assert_eq!(named, wanted);
}

#[test]
fn size_limits() {
    let folder = Folder::new();
    let limit = 1_048_576;
    folder.write("ok.json", &vec![b'a'; limit]);
    folder.write("big.json", &vec![b'a'; limit + 1]);
    folder.write("big.py", &vec![b'#'; limit + 1]);
    folder.write("Rights.xml", &vec![b'a'; limit + 1]);
    assert_eq!(paths(&build(&folder)), ["Rights.xml", "big.py", "ok.json"]);

    // Предел кода меряется текстом после перекодировки, а не байтами файла.
    let options = Options {
        max_code_file_size: 10,
        exclude: Vec::new(),
    };
    let folder = Folder::new();
    folder.write("fits.py", b"0123456789");
    folder.write("over.py", b"0123456789\n");
    folder.write("grows.py", b"\xff\xff\xff\xff");
    folder.write("text.md", b"0123456789\n");
    folder.write("over.c", b"int f();\n\n\n");
    let index = build_index(&folder.text(), &options).unwrap();
    for (path, oversize) in [
        ("fits.py", false),
        ("over.py", true),
        ("grows.py", true),
        ("text.md", false),
    ] {
        let entry = entry(&index, path);
        assert_eq!(
            (entry.oversize, entry.content.is_empty()),
            (oversize, oversize),
            "{path}"
        );
        assert_eq!(entry.lines_total, 1, "{path}");
    }
    // Двойная индексация: код скрыт пределом, а текст остаётся для построчного поиска.
    let entry = entry(&index, "over.c");
    assert_eq!((entry.oversize, entry.also_text), (true, true));
    assert_eq!(entry.content, "int f();\n\n\n");
}

/// `.h` следует языку папки, остальные расширения — нет.
#[test]
fn headers_follow_the_repository() {
    let folder = Folder::new();
    folder.write("db/a.h", b"int f();\n");
    folder.write("db/B.H", b"int f();\n");
    folder.write("main.c", b"int f();\n");
    assert_eq!(entry(&build(&folder), "db/a.h").language, "c");
    folder.write("impl/a.cc", b"int f();\n");
    folder.write("impl/b.cc", b"int f();\n");
    let index = build(&folder);
    assert_eq!(entry(&index, "db/a.h").language, "cpp");
    assert_eq!(entry(&index, "db/B.H").language, "cpp");
    assert_eq!(entry(&index, "main.c").language, "c");
}

#[test]
fn language_detection() {
    let expect = |files: &[&str], language: Option<&str>| {
        let folder = Folder::new();
        for file in files {
            folder.write(file, b"");
        }
        assert_eq!(detect_language(&folder.text()), language, "{files:?}");
    };
    expect(&["Configuration.xml", "Cargo.toml"], Some("bsl"));
    expect(&["Cargo.toml"], Some("rust"));
    expect(&["pyproject.toml"], Some("python"));
    expect(&["go.mod"], Some("go"));
    expect(&["build.gradle.kts"], Some("java"));
    expect(&["package.json", "tsconfig.json"], Some("typescript"));
    expect(&["package.json"], Some("javascript"));
    expect(&["a.py", "b.py", "c.go"], Some("python"));
    expect(&["a.h", "b.h", "c.h", "d.h", "impl.cc"], Some("cpp"));
    expect(&["main.c", "util.c"], Some("c"));
    expect(&["only.h"], None);
    expect(
        &["Makefile", "db/impl/a.cc", "db/impl/b.cc", "db/impl/a.h"],
        Some("cpp"),
    );
    expect(
        &[
            "main.py",
            "node_modules/p/a.js",
            "node_modules/p/b.js",
            ".x/a.js",
            ".x/b.js",
        ],
        Some("python"),
    );
    expect(&["page.html", "readme.md"], None);
    expect(&[], None);
}

#[test]
fn project_settings() {
    let folder = Folder::new();
    folder.write("vendor/lib.py", b"x\n");
    folder.write("app.py", b"0123456789\n");
    folder.write("app.log", b"x\n");
    folder.write("lib.rs", b"x\n");
    folder.write("a.h", b"x\n");
    folder.write("big.md", b"0123456789\n");
    folder.write(
        ".code-index/config.json",
        "\u{feff}{\"exclude_dirs\":[\"vendor\"],\"extra_text_extensions\":[\".LOG\"],\
\"languages\":[\"python\",\"cpp\",\"cobol\"],\"max_file_size\":10,\"max_code_file_size_bytes\":5,\
\"repo_language\":\"cpp\",\"debounce_ms\":1}"
            .as_bytes(),
    );
    let index = build(&folder);
    assert_eq!(paths(&index), ["a.h", "app.log", "app.py"]);
    assert_eq!(entry(&index, "a.h").language, "cpp");
    assert!(entry(&index, "app.py").oversize);
    // Предел из параметров вызова главнее файла.
    let options = Options {
        max_code_file_size: 11,
        exclude: Vec::new(),
    };
    let index = build_index(&folder.text(), &options).unwrap();
    assert!(!entry(&index, "app.py").oversize);

    folder.write(".code-index/config.json", b"{\"max_files\":2}");
    assert_eq!(paths(&build(&folder)), ["a.h", "app.py"]);

    for broken in [
        "{",
        "[]",
        "{\"max_file_size\":-1}",
        "{\"exclude_dirs\":\"a\"}",
        "{\"languages\":[1]}",
    ] {
        folder.write(".code-index/config.json", broken.as_bytes());
        let error = build_index(&folder.text(), &default_options()).unwrap_err();
        assert!(
            error.to_string().contains("config.json"),
            "{broken}: {error}"
        );
    }
    let pipe = format!("{}/.code-index/config.json", folder.text());
    std::fs::remove_file(&pipe).unwrap();
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    let error = build_index(&folder.text(), &default_options()).unwrap_err();
    assert!(error.to_string().contains("config.json"), "{error}");
}

#[test]
fn exclude_patterns_match_the_file_name() {
    let folder = Folder::new();
    for name in [
        "a.py",
        "a.tmp.py",
        "deep/b.tmp.py",
        "tmp/c.py",
        "deep/skip.md",
    ] {
        folder.write(name, b"x\n");
    }
    folder.write(
        ".code-index/config.json",
        b"{\"exclude_file_patterns\":[\"*.tmp.*\",\"[\"]}",
    );
    let options = Options {
        exclude: vec!["skip.*".to_string()],
        ..default_options()
    };
    let (index, problems) = build_with_problems(&folder.text(), &options).unwrap();
    assert_eq!(paths(&index), ["a.py", "tmp/c.py"]);
    // Негодный шаблон назван и пропущен.
    assert_eq!(problems.len(), 1);
    assert!(
        problems[0].message.contains("'['"),
        "{}",
        problems[0].message
    );
}

#[test]
fn metadata_of_1c() {
    let folder = Folder::new();
    let xml = "<MetaDataObject><Catalog><Properties><Name>Склады</Name></Properties></Catalog></MetaDataObject>";
    folder.write("Catalogs/Склады.xml", xml.as_bytes());
    folder.write("plain.xml", b"<a/>");
    folder.write("ConfigDumpInfo.xml", xml.as_bytes());
    let index = build(&folder);
    let object = entry(&index, "Catalogs/Склады.xml");
    assert_eq!(
        (object.language.as_str(), object.category, object.also_text),
        ("xml_1c", Category::Code, false)
    );
    assert_eq!(index.places(Names::Classes, "Склады").len(), 1);
    assert_eq!(entry(&index, "plain.xml").category, Category::Text);
    assert_eq!(index.files.len(), 2);
}

#[test]
fn missing_root_is_an_error() {
    let folder = Folder::new();
    folder.write("file.py", b"x\n");
    for path in ["нет", "file.py"] {
        let error = build_index(&folder.path(path), &default_options()).unwrap_err();
        assert!(error.to_string().contains(path), "{error}");
    }
}

/// Репозиторий может сам называться как исключённая папка. Такие же папки внутри него
/// по-прежнему пропускаются.
#[test]
fn excluded_name_of_the_root() {
    let folder = Folder::new();
    folder.write("build/main.py", b"y = 2\n");
    folder.write("build/build/debug.py", b"x = 1\n");
    let index = build_index(&folder.path("build"), &default_options()).unwrap();
    assert_eq!(paths(&index), ["main.py"]);
}
