//! Содержимое файлов: построчный поиск, чтение, шапки производных файлов и файлы
//! больше предела. Случаи из `storage/mod.rs` и `storage/search_support.rs` оригинала.

mod common;
#[path = "common/fixtures.rs"]
mod fixtures;

use ci_base::index::{FileEntry, Index};
use ci_base::types::ParsedFunction;
use ci_json::Json;
use common::*;
use fixtures::Folder;

fn lines(answer: &Json, path: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(found) = at(answer, "result.files").get(path) {
        for line in found.as_array().unwrap() {
            out.push(line.as_str().unwrap().to_string());
        }
    }
    out
}

fn with_body(path: &str, language: &str, name: &str, body: &str) -> FileEntry {
    let mut file = code(path, language, body);
    file.parsed.functions.push(ParsedFunction {
        name: name.to_string(),
        line_start: 10,
        line_end: 9 + body.lines().count(),
        body: body.to_string(),
        ..ParsedFunction::default()
    });
    file
}

#[test]
fn anchors_match_lines_in_any_file() {
    let index = index(vec![
        text("cfg.yaml", "host: 10.0.0.1\nport: 8080\nname: example\n"),
        code(
            "crlf.rs",
            "rust",
            "use std::sync::Arc;\r\n\r\nfn bar() {\r\n    let x = 1;\r\n}\r\n",
        ),
        code(
            "Module.bsl",
            "bsl",
            "\u{feff}#Если Сервер Тогда\r\nПроцедура А()\r\nКонецПроцедуры\r\n",
        ),
        text("Rights.xml", "\u{feff}<?xml version=\"1.0\"?>\n<Rights/>\n"),
    ]);
    for (tool, regex, path, wanted) in [
        ("grep_text", "^port:", "cfg.yaml", "2: port: 8080"),
        ("grep_text", "8080$", "cfg.yaml", "2: port: 8080"),
        (
            "grep_text",
            r"^<\\?xml",
            "Rights.xml",
            "1: <?xml version=\"1.0\"?>",
        ),
        (
            "grep_code",
            "^use std::sync::Arc;$",
            "crlf.rs",
            "1: use std::sync::Arc;",
        ),
        (
            "grep_code",
            r"^fn bar\\(\\) \\{$",
            "crlf.rs",
            "3: fn bar() {",
        ),
        (
            "grep_code",
            "^#Если Сервер",
            "Module.bsl",
            "1: #Если Сервер Тогда",
        ),
    ] {
        let answer = ask(&index, tool, format!(r#"{{"regex":"{regex}"}}"#).as_str());
        assert_eq!(lines(&answer, path), [wanted], "{regex}");
        assert_eq!(int_at(&answer, "result.shown"), 1, "{regex}");
    }
    for (path, start) in [("Module.bsl", "#Если"), ("Rights.xml", "<?xml")] {
        let answer = ask(
            &index,
            "read_file",
            format!(r#"{{"path":"{path}"}}"#).as_str(),
        );
        assert!(
            str_at(&answer, "result.content").starts_with(start),
            "{path}"
        );
    }
}

#[test]
fn grep_body_reads_bodies_line_by_line() {
    let index = index(vec![
        with_body(
            "crlf.py",
            "python",
            "foo",
            "def foo(x, y):\r\n    return x + y\r\n",
        ),
        with_body(
            "m.bsl",
            "bsl",
            "Расчёт",
            "Процедура Расчёт()\n    Если Значение(Итого*2) Тогда\n    КонецЕсли;\nКонецПроцедуры",
        ),
    ]);
    for (args, path) in [
        (r#"{"regex":"^    return x \\+ y$"}"#, "crlf.py"),
        (r#"{"pattern":"ЗНАЧЕНИЕ(итого"}"#, "m.bsl"),
        (r#"{"pattern":"Итого*2"}"#, "m.bsl"),
    ] {
        let answer = ask(&index, "grep_body", args);
        assert_eq!(int_at(&answer, "result.shown"), 1, "{args}");
        let found = lines(&answer, path);
        assert_eq!(found.len(), 1, "{args}");
        assert!(found[0].ends_with(": 11"), "{args}: {found:?}");
    }
}

/// Строки внутри тела называет то же условие, которое отобрало тело (#239). Пустая строка
/// уступает заполненному ключу, `query` — второе имя для `regex`.
#[test]
fn grep_body_lines_follow_the_selecting_criterion() {
    let body = "def foo(x, y):\n    return x + y";
    let index = index(vec![with_body("m.py", "python", "foo", body)]);
    for (args, line) in [
        (r#"{"pattern":"return","regex":"нет такого"}"#, 11),
        (r#"{"pattern":"return","regex":"def foo"}"#, 11),
        (r#"{"pattern":"return","query":"def foo"}"#, 11),
        (r#"{"pattern":"return","regex":"(","context_lines":1}"#, 11),
        (r#"{"pattern":"","regex":"def foo"}"#, 10),
        (r#"{"pattern":" ","query":"def foo"}"#, 10),
        (r#"{"regex":" ","query":"return"}"#, 11),
        (r#"{"regex":"return","query":"def foo"}"#, 11),
    ] {
        let answer = ask(&index, "grep_body", args);
        assert_eq!(int_at(&answer, "result.shown"), 1, "{args}");
        let found = lines(&answer, "m.py");
        assert!(
            found[0].ends_with(format!(": {line}").as_str()),
            "{args}: {found:?}"
        );
    }
}

#[test]
fn grep_body_limit_is_exact() {
    let body = "def do_thing():\n    target = 1\n    other = 2\n    return target";
    let index = index(vec![
        with_body("code.py", "python", "do_thing", body),
        with_body(
            "other.py",
            "python",
            "other",
            "def other():\n    return target",
        ),
    ]);
    for (args, shown, truncated) in [
        (r#"{"pattern":"target","limit":1}"#, 1, true),
        (
            r#"{"pattern":"target","limit":1,"path_glob":"code.py"}"#,
            1,
            false,
        ),
        (
            r#"{"pattern":"target","limit":1,"path_glob":"absent.py"}"#,
            0,
            false,
        ),
        (r#"{"pattern":"target","limit":2}"#, 2, false),
    ] {
        let answer = ask(&index, "grep_body", args);
        assert_eq!(int_at(&answer, "result.shown"), shown, "{args}");
        assert_eq!(
            at(&answer, "result.truncated"),
            &Json::Bool(truncated),
            "{args}"
        );
    }
}

/// Файл больше предела, который виден построчному поиску: текст в индексе есть.
fn oversize_page() -> Index {
    let page = FileEntry {
        oversize: true,
        also_text: true,
        ..code(
            "page.html",
            "html",
            "<p>первая</p>\n<p>вторая нужная строка</p>\n",
        )
    };
    let module = FileEntry {
        oversize: true,
        size: 200,
        content: String::new(),
        ..code("big.py", "python", "")
    };
    index(vec![page, module])
}

#[test]
fn oversize_text_stays_searchable_as_text() {
    let index = oversize_page();
    let answer = ask(&index, "grep_text", r#"{"regex":"нужная"}"#);
    assert_eq!(
        lines(&answer, "page.html"),
        ["2: <p>вторая нужная строка</p>"]
    );
    let answer = ask(&index, "search_text", r#"{"query":"нужная"}"#);
    assert_eq!(column(&answer, "result", "path"), ["page.html"]);
    let answer = ask(
        &index,
        "read_file",
        r#"{"path":"page.html","line_start":1,"line_end":1}"#,
    );
    assert_eq!(str_at(&answer, "result.content"), "<p>первая</p>");
}

#[test]
fn oversize_code_is_skipped_and_counted() {
    let index = oversize_page();
    let answer = ask(&index, "grep_code", r#"{"regex":"нужная"}"#);
    assert_eq!(int_at(&answer, "result.shown"), 0);
    assert_eq!(int_at(&answer, "result.search_usage.oversize"), 2);
    // Построчный поиск находит то, чего поиск по коду не видит.
    assert_eq!(str_at(&answer, "other_category.tool"), "grep_text");
    assert_eq!(int_at(&answer, "other_category.matched"), 1);
    let answer = ask(&index, "stat_file", r#"{"path":"big.py"}"#);
    assert_eq!(str_at(&answer, "category"), "code");
    assert_eq!(at(&answer, "oversize"), &Json::Bool(true));
    // Страница числится текстом, а у текста предела нет: так отвечает и оригинал.
    let answer = ask(&index, "stat_file", r#"{"path":"page.html"}"#);
    assert_eq!(str_at(&answer, "category"), "text");
    assert!(answer.get("oversize").is_none());
    let answer = ask(&index, "read_file", r#"{"path":"big.py"}"#);
    assert_eq!(str_at(&answer, "result.content"), "");
    assert_eq!(at(&answer, "result.oversize"), &Json::Bool(true));
    let answer = ask(&index, "list_files", "{}");
    assert_eq!(len_at(&answer, "result"), 2);
}

#[test]
fn read_file_cuts_by_symbols() {
    let wide = "я".repeat(400_000);
    let many = "строка\n".repeat(6000);
    let huge = "я".repeat(1_500_000);
    let index = index(vec![
        text("wide.txt", wide.as_str()),
        text("many.txt", many.as_str()),
        text("huge.txt", huge.as_str()),
    ]);
    let answer = ask(&index, "read_file", r#"{"path":"huge.txt"}"#);
    assert!(str_at(&answer, "error").contains("превышает hard-cap"));
    let answer = ask(&index, "read_file", r#"{"path":"wide.txt"}"#);
    let content = str_at(&answer, "result.content");
    assert!(!content.is_empty() && content.chars().all(|c| c == 'я'));
    assert!(content.len() < wide.len());
    assert_eq!(at(&answer, "result.truncated"), &Json::Bool(true));
    assert_eq!(int_at(&answer, "result.lines_returned"), 1);
    let answer = ask(
        &index,
        "read_file",
        r#"{"path":"many.txt","line_start":5999}"#,
    );
    assert_eq!(str_at(&answer, "result.content"), "строка\nстрока");
    let answer = ask(&index, "read_file", r#"{"path":"many.txt"}"#);
    assert_eq!(at(&answer, "result.truncated"), &Json::Bool(true));
}

/// Выражение через перевод строки: построчный поиск говорит, что такие места есть, а поиск по
/// телам называет строку, с которой совпадение начинается.
#[test]
fn a_match_across_lines_is_not_silent() {
    let body = "def f():\r\n    with open(p) as fh:\r\n        return fh.read()\r\n";
    let index = index(vec![with_body("a.py", "python", "f", body)]);
    for args in [
        r#"{"regex":"as fh:\\n\\s+return"}"#,
        r#"{"pattern":"as fh:\n        return"}"#,
    ] {
        let answer = ask(&index, "grep_code", args);
        assert_eq!(int_at(&answer, "result.shown"), 0);
        let hint = str_at(&answer, "hint");
        assert!(
            hint.contains("через перевод строки, файлов: 1 (a.py)"),
            "{hint}"
        );
        assert!(hint.contains("grep_body"), "{hint}");
        let answer = ask(&index, "grep_body", args);
        let lines = at(&answer, "result.files").to_text();
        assert!(lines.contains("L10-12: 11"), "{lines}");
    }
    // Одни переводы строк о коде ничего не говорят.
    let answer = ask(&index, "grep_code", r#"{"regex":"\\n"}"#);
    assert!(!str_at(&answer, "hint").contains("через перевод строки"));
    // Совпало в строке — ответ полный и лишнего не говорит.
    let answer = ask(&index, "grep_code", r#"{"regex":"open|fh:\\n"}"#);
    assert_eq!(int_at(&answer, "result.shown"), 1);
    assert!(answer.get("hint").is_none());
}

/// Совпадение только через перевод строки: адрес тела называет строку, с которой оно
/// начинается, при любых концах строк, и контекст берётся вокруг неё.
#[test]
fn grep_body_names_the_line_of_a_match_across_lines() {
    for end in ["\n", "\r\n"] {
        let body = [
            "def f():",
            "    with open(p) as fh:",
            "        return fh.read()",
        ]
        .join(end);
        let index = index(vec![with_body("a.py", "python", "f", body.as_str())]);
        for args in [
            r#"{"regex":"as fh:\\n\\s+return"}"#,
            r#"{"regex":"\\n\\s+with open"}"#,
            r#"{"pattern":"as fh:\n        return"}"#,
        ] {
            let answer = ask(&index, "grep_body", args);
            assert_eq!(int_at(&answer, "result.shown"), 1, "{args}");
            assert_eq!(
                lines(&answer, "a.py"),
                ["f (function) L10-12: 11"],
                "{args} {end:?}"
            );
        }
        let answer = ask(
            &index,
            "grep_body",
            r#"{"regex":"as fh:\\n\\s+return","context_lines":1}"#,
        );
        let found = lines(&answer, "a.py");
        assert_eq!(found[0], "f (function) L10-12: 11", "{end:?}");
        assert_eq!(found.len(), 4, "{found:?}");
        // Выражение, которому подходят одни пробелы, места не называет.
        let answer = ask(&index, "grep_body", r#"{"regex":"\\n\\s+"}"#);
        assert_eq!(lines(&answer, "a.py"), ["f (function) L10-12: "]);
    }
}

/// Продолжение чтения не теряет остаток длинной строки молча и не ведёт в отказ.
#[test]
fn a_long_line_is_read_on() {
    let long = "x".repeat(40_000);
    let wide = format!("начало\n{}\nконец\n", "y".repeat(600_000));
    let index = index(vec![
        text("long.txt", long.as_str()),
        text("wide.txt", wide.as_str()),
    ]);
    // Файл без диапазона: предел меньше, та же строка с диапазоном входит целиком.
    let answer = ask(&index, "read_file", r#"{"path":"long.txt"}"#);
    assert_eq!(str_at(&answer, "result.content").len(), 32 * 1024);
    assert_eq!(int_at(&answer, "page.next_line"), 1);
    assert!(str_at(&answer, "result.hint").contains("32768 из 40000 байт"));
    let answer = ask(&index, "read_file", r#"{"path":"long.txt","line_start":1}"#);
    assert_eq!(str_at(&answer, "result.content"), long);
    assert!(answer.get("page").is_none());
    // Строка длиннее и большего предела: сказано, что остаток не отдан, чтение идёт дальше.
    let answer = ask(&index, "read_file", r#"{"path":"wide.txt","line_start":2}"#);
    let hint = str_at(&answer, "result.hint");
    assert!(hint.contains("Строка 2") && hint.contains("512000 из 600000 байт"));
    assert!(hint.contains("не отдаёт"));
    assert_eq!(int_at(&answer, "page.next_line"), 3);
    // Диапазон на ней и кончается: следующая строка в него не входит.
    let answer = ask(
        &index,
        "read_file",
        r#"{"path":"wide.txt","line_start":2,"line_end":2}"#,
    );
    assert_eq!(at(&answer, "result.truncated"), &Json::Bool(true));
    assert!(answer.get("page").is_none());
}

/// Чтение канала ждёт того, кто в него пишет, а такого нет.
#[test]
fn a_pipe_in_place_of_the_config_is_not_read() {
    let folder = Folder::new("pipe");
    let own = format!("{}/.code-index", folder.path);
    std::fs::create_dir_all(&own).unwrap();
    let made = std::process::Command::new("mkfifo")
        .arg(format!("{own}/config.json"))
        .status();
    assert!(made.unwrap().success());
    let index = Index::build(folder.path.clone(), Vec::new());
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let answer = ask(&index, "stat_file", r#"{"path":"a.png"}"#);
        let _ = sender.send(answer.to_text());
    });
    let answer = receiver.recv_timeout(std::time::Duration::from_secs(10));
    let answer = answer.expect("ответ ждёт канала");
    assert!(answer.contains("'.png' не индексируется"), "{answer}");
}

#[test]
fn equivalent_paths_are_resolved_or_refused() {
    let one = index(vec![code("dir/Тестовыи\u{306}.py", "python", "needle")]);
    let answer = ask(&one, "stat_file", r#"{"path":"dir/Тестовый.py"}"#);
    assert_eq!(str_at(&answer, "path"), "dir/Тестовыи\u{306}.py");
    for glob in ["dir/Тестовый.py", "dir/Тестовы?.py"] {
        let args = format!(r#"{{"regex":"needle","path_glob":"{glob}"}}"#);
        let answer = ask(&one, "grep_code", args.as_str());
        assert_eq!(int_at(&answer, "result.shown"), 1, "{glob}");
    }
    let two = index(vec![
        code("й/ё.py", "python", ""),
        code("и\u{306}/е\u{308}.py", "python", ""),
    ]);
    let answer = ask(&two, "stat_file", r#"{"path":"й/е\u0308.py"}"#);
    assert!(str_at(&answer, "error").contains("укажите точное имя"));
    let answer = ask(&two, "stat_file", r#"{"path":"й/ё.py"}"#);
    assert_eq!(str_at(&answer, "path"), "й/ё.py");
}

#[test]
fn underscore_in_a_prefix_is_literal() {
    let index = index(vec![
        code("src/daemon_core/worker.rs", "rust", ""),
        code("src/daemon_core/runner.rs", "rust", ""),
        code("src/daemonXcore/other.rs", "rust", ""),
        code("src/storage/mod.rs", "rust", ""),
    ]);
    let answer = ask(
        &index,
        "list_files",
        r#"{"path_prefix":"src/daemon_core/"}"#,
    );
    assert_eq!(len_at(&answer, "result"), 2);
}

const HEADERS: [(&str, &str, i64); 33] = [
    ("rust", "#[doc = \"DO NOT EDIT\"]\nfn main() {}", 0),
    ("rust", "#![doc = \"DO NOT EDIT\"]\nfn main() {}", 0),
    ("rust", "#[cfg(test)]\n// DO NOT EDIT", 0),
    ("php", "#[Attribute(\"DO NOT EDIT\")]", 0),
    ("c", "#define TEXT \"DO NOT EDIT\"", 0),
    ("cpp", "#pragma message(\"DO NOT EDIT\")", 0),
    ("csharp", "#region DO NOT EDIT", 0),
    ("rust", "/// DO NOT EDIT\nfn main() {}", 1),
    ("rust", "//! Не редактировать\nfn main() {}", 1),
    ("rust", "/*\n * AUTO-GENERATED\n */\nfn main() {}", 2),
    (
        "rust",
        "\u{feff}#!/usr/bin/env rust-script\r\n\r\n  // DO NOT EDIT\r\nfn main() {}",
        3,
    ),
    ("python", "# НЕ РЕДАКТИРОВАТЬ\npass", 1),
    ("ruby", "# generated file\nputs 1", 1),
    ("python", "#[ DO NOT EDIT ]", 1),
    ("ruby", "#[ DO NOT EDIT ]", 1),
    ("php", "# DO NOT EDIT\n$x = 1;", 1),
    ("php", "// DO NOT EDIT", 1),
    ("text", "\u{feff}#!/bin/sh\r\n  # DO NOT EDIT\r\nx", 2),
    ("text", "<!-- DO NOT EDIT -->\ntext", 1),
    ("text", "(* Не редактировать *)", 1),
    ("text", "-- derived file", 1),
    ("text", "/* auto-generated */", 1),
    ("text", "#[doc = \"DO NOT EDIT\"]", 0),
    ("text", "#![doc = \"DO NOT EDIT\"]", 0),
    ("rust", "const X: &str = \"DO NOT EDIT\";", 0),
    ("python", "x = 'DO NOT EDIT'", 0),
    ("rust", "fn main() {}\n// DO NOT EDIT", 0),
    ("python", "print(1)\n# DO NOT EDIT", 0),
    ("php", "#[Attribute]\n# DO NOT EDIT", 0),
    ("c", "#include <x>\n// DO NOT EDIT", 0),
    ("c", "// DO NOT EDIT\nint x;", 1),
    ("cpp", "/* Не редактировать */\nint x;", 1),
    ("csharp", "/// DO NOT EDIT\nclass X {}", 1),
];

/// Строка шапки, по которой файл назван производным; 0 — не назван.
fn header_line(language: &str, content: &str) -> i64 {
    let index = index(vec![code("name.bin", language, content)]);
    let answer = ask(&index, "list_files", "{}");
    let note = at(&answer, "file_annotations").get("name.bin").unwrap();
    if note.get("derived") == Some(&Json::Bool(true)) {
        return int_at(note, "header_line");
    }
    0
}

#[test]
fn derived_headers_follow_the_language() {
    for (language, header, line) in HEADERS {
        assert_eq!(header_line(language, header), line, "{language}: {header}");
    }
    // Шапка — первые 20 строк и 4096 байт, до первого кода.
    let below = format!("{}// DO NOT EDIT", "\n".repeat(20));
    assert_eq!(header_line("rust", below.as_str()), 0);
    let above = format!("{}// DO NOT EDIT", "\n".repeat(19));
    assert_eq!(header_line("rust", above.as_str()), 20);
    let far = format!("// {}DO NOT EDIT", " ".repeat(4096));
    assert_eq!(header_line("rust", far.as_str()), 0);
    let after = "/* clean */ const X: &str = \"DO NOT EDIT\";";
    assert_eq!(header_line("rust", after), 0);
}
