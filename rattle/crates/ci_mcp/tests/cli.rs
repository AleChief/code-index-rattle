//! Командная строка, файл индекса и блокировка.

mod common;

use ci_json::Json;
use common::{folder, program, run, serve, text};
use std::process::Output;

const PING: &str = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;

fn exists(path: &str) -> bool {
    std::fs::metadata(path).is_ok()
}

fn failure(output: &Output, code: i32) -> &str {
    assert_eq!(output.status.code(), Some(code));
    assert_eq!(text(&output.stdout), "");
    text(&output.stderr)
}

#[test]
fn help_and_version_go_to_stdout() {
    for arguments in [["--help"], ["-h"], ["help"]] {
        let output = run(&arguments);
        assert_eq!(output.status.code(), Some(0));
        for word in ["index", "serve", "call", "daemon", "grep-body"] {
            assert!(text(&output.stdout).contains(word));
        }
    }
    for (arguments, word) in [
        (&["serve", "--help"][..], "--serve-config <FILE>"),
        (&["index", "-h"], "--out <FILE>"),
        (&["help", "query"], "<SYMBOL>"),
        (&["daemon", "--help"], "reload"),
        (&["daemon", "status", "--help"], "--json"),
    ] {
        let output = run(arguments);
        assert_eq!(output.status.code(), Some(0));
        assert!(text(&output.stdout).contains(word), "{arguments:?}");
    }
    let output = run(&["--version"]);
    let expected = format!(
        "ci_mcp {} (перенос code-index 1.29.1)\n",
        env!("CARGO_PKG_VERSION")
    );
    assert_eq!(text(&output.stdout), expected);
}

/// `grep-body` с двумя условиями: и тела, и строки в них ищет `--pattern`, негодный `--regex` не мешает (#239).
/// Порядок на одной строке — класс, потом функции по имени: от него зависит, что оставит `--limit`. Ответы сняты с 1.29.1.
#[test]
fn grep_body_searches_lines_with_the_selecting_criterion() {
    let root = folder("grep-body-both");
    let code = "class Bx { zed() { return helper } abc() { return helper } }\nfunction q() { return helper }\n";
    std::fs::write(format!("{root}/x.js"), code).unwrap();
    std::fs::remove_file(format!("{root}/a.py")).unwrap();
    assert_eq!(run(&["index", &root]).status.code(), Some(0));
    let all = "Bx 1 1|abc 1 1|zed 1 1|q 2 2|";
    for (extra, wanted) in [
        (&[][..], all),
        (&["--regex", "zed"], all),
        (&["--regex", "q("], all),
        (&["--limit", "2"], "Bx 1 1|abc 1 1|"),
    ] {
        let mut arguments = vec!["grep-body", "--path", &root, "--pattern", "HELPER"];
        arguments.extend_from_slice(extra);
        let output = run(&arguments);
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
        let mut found = String::new();
        let answer = Json::parse(text(&output.stdout)).unwrap();
        for row in answer.as_array().unwrap() {
            let name = row.get("name").and_then(Json::as_str).unwrap();
            let start = row.get("line_start").and_then(Json::as_i64).unwrap();
            let lines = row.get("match_lines").and_then(Json::as_array).unwrap();
            assert_eq!(lines.len(), 1);
            found += &format!("{name} {start} {}|", lines[0].as_i64().unwrap());
        }
        assert_eq!(found, wanted, "{extra:?}");
    }
}

/// Тексты и коды — оригинала (clap), сняты с него `compare/ci_mcp/cli.py`.
#[test]
fn a_wrong_command_line_exits_with_two() {
    for (arguments, message, usage) in [
        (
            &["bogus"][..],
            "unrecognized subcommand 'bogus'",
            "<COMMAND>",
        ),
        (
            &["daemon", "bogus"],
            "unrecognized subcommand 'bogus'",
            "daemon <COMMAND>",
        ),
        (
            &["serve", "--bogus"],
            "unexpected argument '--bogus' found",
            "serve [OPTIONS]",
        ),
        (
            &["index", "--bogus"],
            "unexpected argument '--bogus' found\n\n  tip: to pass '--bogus' as a value, use \
             '-- --bogus'",
            "index [OPTIONS] [PATH]",
        ),
        // Слитные ключи: виноват первый незнакомый.
        (
            &["stats", "-xyz"],
            "unexpected argument '-x' found",
            "stats [OPTIONS]",
        ),
        (
            &["index", "-f=1"],
            "unexpected argument '-=' found\n\n  tip: to pass '-=' as a value, use '-- -='",
            "index [OPTIONS] [PATH]",
        ),
        (
            &["serve", "--path"],
            "a value is required for '--path <ALIAS=DIR>' but none was supplied",
            "",
        ),
        (
            &["serve", "--port", "70000"],
            "invalid value '70000' for '--port <PORT>': 70000 is not in 0..=65535",
            "",
        ),
        (
            &["serve", "extra"],
            "unexpected argument 'extra' found",
            "serve [OPTIONS]",
        ),
        (
            &["index", ".", "--path", "a"],
            "the argument '[PATH]' cannot be used with '--path <PATH>'",
            "index <PATH>",
        ),
        (
            &["stats", "--path", "a", "--path", "b"],
            "the argument '--path <PATH>' cannot be used multiple times",
            "stats [OPTIONS]",
        ),
        (
            &["query"],
            "the following required arguments were not provided:\n  <SYMBOL>",
            "query <SYMBOL>",
        ),
    ] {
        let output = run(arguments);
        let usage = if usage.is_empty() {
            String::new()
        } else {
            format!("Usage: ci_mcp {usage}\n\n")
        };
        let expected = format!("error: {message}\n\n{usage}For more information, try '--help'.\n");
        assert_eq!(failure(&output, 2), expected, "{arguments:?}");
    }
}

#[test]
fn no_command_prints_the_help_and_exits_with_two() {
    for arguments in [&[][..], &["daemon"]] {
        let output = run(arguments);
        assert!(failure(&output, 2).contains("Commands:\n"), "{arguments:?}");
    }
}

#[test]
fn short_options_may_be_joined() {
    let root = folder("joined-options");
    for argument in [format!("-fp{root}"), format!("-fp={root}")] {
        let output = run(&["index", argument.as_str()]);
        assert_eq!(output.status.code(), Some(0), "{argument}");
    }
    let output = run(&["index", "-fp", root.as_str()]);
    assert_eq!(output.status.code(), Some(0));
    assert!(text(&run(&["index", "-fh"]).stdout).contains("--force"));
}

#[test]
fn wrong_aliases_are_errors_of_the_original() {
    for (paths, message) in [
        (
            &["=x"][..],
            "Пустой alias в --path '=x'. Формат: alias=dir.",
        ),
        (
            &["a=x", "a=y"],
            "Алиас репо 'a' указан дважды — алиасы должны быть уникальны.",
        ),
        (
            &["x", "y"],
            "Алиас репо 'default' указан дважды — алиасы должны быть уникальны.",
        ),
    ] {
        let mut arguments = vec!["serve"];
        for path in paths {
            arguments.push("--path");
            arguments.push(path);
        }
        let output = run(&arguments);
        let expected = format!("Error: {message}\n");
        assert!(
            failure(&output, 1).ends_with(expected.as_str()),
            "{arguments:?}: {}",
            text(&output.stderr)
        );
    }
}

#[test]
fn a_missing_folder_is_an_error() {
    let dir = folder("missing");
    let absent = format!("{dir}/absent");
    let file = format!("{dir}/a.py");
    for command in ["index", "serve", "stats"] {
        assert!(failure(&run(&[command, "--path", &absent]), 1).contains(absent.as_str()));
        assert!(failure(&run(&[command, "--path", &file]), 1).contains(file.as_str()));
    }
    assert!(!exists(&absent));
}

#[test]
fn index_writes_its_file_and_leaves_no_pid() {
    let dir = folder("index");
    let output = run(&["index", "--path", &dir]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert!(text(&output.stdout).contains("Найдено файлов:        1\n"));
    assert!(exists(&format!("{dir}/.code-index/index.rattle")));
    assert!(!exists(&format!("{dir}/.code-index/index.rattle.lock")));
    assert!(exists(&format!("{dir}/.code-index/index.rattle.lock.lck")));
    // Папку можно назвать и просто словом.
    let output = run(&["index", &dir]);
    assert!(text(&output.stdout).contains("Без изменений:         1\n"));
}

/// Обычная индексация дописывает к данным 1С изменения, а `--force` строит их с нуля.
#[test]
fn force_rebuilds_the_data_of_1c() {
    let dir = folder("force");
    let write = |name: &str, text: &str| {
        let path = format!("{dir}/{name}");
        std::fs::create_dir_all(&path[..path.rfind('/').unwrap()]).unwrap();
        std::fs::write(&path, text).unwrap();
    };
    write(
        "Configuration.xml",
        "<MetaDataObject><Configuration/></MetaDataObject>",
    );
    for number in 0..12 {
        let path = format!("CommonModules/М{number}/Ext/Module.bsl");
        write(&path, "Процедура А()\nКонецПроцедуры\n");
    }
    let file = format!("{dir}/.code-index/bsl.rattle");
    let changes = format!("{file}.changes");
    assert_eq!(run(&["index", &dir]).status.code(), Some(0));
    assert!(exists(&file) && !exists(&changes));
    write(
        "CommonModules/М1/Ext/Module.bsl",
        "Процедура Б()\nКонецПроцедуры\n",
    );
    assert_eq!(run(&["index", &dir]).status.code(), Some(0));
    assert!(exists(&changes));
    assert_eq!(run(&["index", &dir, "--force"]).status.code(), Some(0));
    assert!(exists(&file) && !exists(&changes));
}

#[test]
fn index_can_write_elsewhere() {
    let dir = folder("out");
    let file = format!("{}/ci_mcp-out.idx", env!("CARGO_TARGET_TMPDIR"));
    let _ = std::fs::remove_file(&file);
    let output = run(&["index", "--path", &dir, "--out", &file]);
    assert_eq!(output.status.code(), Some(0));
    assert!(exists(&file));
    assert!(!exists(&format!("{dir}/.code-index")));
    // Индекса ещё нет, но файл тот же: его пишут только под блокировкой.
    std::fs::create_dir_all(format!("{dir}/.code-index")).unwrap();
    let own_file = format!("{dir}/.code-index/index.rattle");
    let sideways = format!("{dir}/.code-index/../.code-index/./index.rattle");
    for file in [&own_file, &sideways] {
        let output = run(&["index", "--path", &dir, "--out", file]);
        assert!(failure(&output, 1).contains("вызовите index без --out"));
    }
    let output = program()
        .args(["index", "--out", "index.rattle", "--path", ".."])
        .current_dir(format!("{dir}/.code-index"))
        .output()
        .unwrap();
    assert!(failure(&output, 1).contains("вызовите index без --out"));
    assert!(!exists(&own_file));
    let bad = format!("{dir}/a.py/index");
    assert!(failure(&run(&["index", "--path", &dir, "--out", &bad]), 1).contains(bad.as_str()));
}

#[test]
fn only_one_process_writes_the_index() {
    let dir = folder("lock");
    let own_file = format!("{dir}/.code-index/index.rattle");
    let pid_file = format!("{own_file}.lock");
    let mut first = serve(&[format!("a={dir}")]);
    first.open();
    let pid = first.child.id().to_string();
    assert_eq!(std::fs::read_to_string(&pid_file).unwrap(), pid);

    // Второй писатель получает отказ с PID первого.
    let output = run(&["index", "--path", &dir]);
    let message = failure(&output, 1);
    assert!(
        message.contains(format!("(PID {pid})").as_str()),
        "{message}"
    );
    assert!(message.contains(pid_file.as_str()), "{message}");
    // Назвать файлом выгрузки сам индекс нельзя.
    let output = run(&["index", "--path", &dir, "--out", &own_file]);
    assert!(failure(&output, 1).contains("вызовите index без --out"));

    // Второй сервер работает и чужих файлов не трогает.
    let mut second = serve(&[format!("b={dir}")]);
    second.open();
    assert_eq!(second.ask(PING), r#"{"jsonrpc":"2.0","id":1,"result":{}}"#);
    assert_eq!(second.close(), Some(0));
    assert_eq!(std::fs::read_to_string(&pid_file).unwrap(), pid);

    assert_eq!(first.close(), Some(0));
    assert!(!exists(&pid_file));
    assert_eq!(run(&["index", "--path", &dir]).status.code(), Some(0));
}

#[test]
fn a_pid_left_by_a_killed_process_does_not_block() {
    let dir = folder("stale");
    let mut session = serve(std::slice::from_ref(&dir));
    session.open();
    session.child.kill().unwrap();
    session.child.wait().unwrap();
    let pid_file = format!("{dir}/.code-index/index.rattle.lock");
    assert!(exists(&pid_file));
    assert_eq!(run(&["index", "--path", &dir]).status.code(), Some(0));
    assert!(!exists(&pid_file));
}

#[test]
fn a_damaged_index_is_rebuilt() {
    let dir = folder("damaged");
    let file = format!("{dir}/.code-index/index.rattle");
    std::fs::create_dir_all(format!("{dir}/.code-index")).unwrap();
    std::fs::write(&file, "не индекс").unwrap();
    let mut session = serve(std::slice::from_ref(&dir));
    session.open();
    assert_eq!(session.close(), Some(0));
    assert_ne!(std::fs::read(&file).unwrap(), "не индекс".as_bytes());
}

#[test]
fn a_repository_that_cannot_be_locked_is_still_served() {
    let dir = folder("unlockable");
    let lock_file = format!("{dir}/.code-index/index.rattle.lock.lck");
    std::fs::create_dir_all(&lock_file).unwrap();
    let mut session = serve(std::slice::from_ref(&dir));
    session.open();
    assert_eq!(session.ask(PING), r#"{"jsonrpc":"2.0","id":1,"result":{}}"#);
    assert_eq!(session.close(), Some(0));
    assert!(!exists(&format!("{dir}/.code-index/index.rattle")));
    assert!(failure(&run(&["index", "--path", &dir]), 1).contains(lock_file.as_str()));
}

#[test]
fn call_reports_errors_of_its_arguments() {
    let dir = folder("call");
    let output = run(&["call", "--path", &dir, "health", "{"]);
    let expected = "Error: аргументы инструмента: EOF while parsing an object at line 1 column 1\n";
    assert_eq!(failure(&output, 1), expected);
    let output = run(&["call", "--path", &dir, "health", "[]"]);
    assert_eq!(
        failure(&output, 1),
        "Error: аргументы инструмента: нужен объект JSON\n"
    );
    let output = run(&["call", "--path", &dir, "nope"]);
    assert!(failure(&output, 1).ends_with("Error: -32602: tool not found\n"));
}

#[test]
fn the_current_folder_is_the_default() {
    let dir = folder("current");
    let output = program().arg("index").current_dir(&dir).output().unwrap();
    assert_eq!(output.status.code(), Some(0));
    assert!(exists(&format!("{dir}/.code-index/index.rattle")));
}

#[test]
fn index_reports_what_it_could_not_read() {
    let dir = folder("unreadable");
    std::os::unix::fs::symlink("loop.py", format!("{dir}/loop.py")).unwrap();
    std::fs::create_dir_all(format!("{dir}/.code-index")).unwrap();
    let config = format!("{dir}/.code-index/config.json");
    std::fs::write(&config, r#"{"exclude_file_patterns":["[a"]}"#).unwrap();
    let output = run(&["index", "--path", &dir]);
    assert_eq!(output.status.code(), Some(0));
    let out = text(&output.stdout);
    assert!(out.contains("  Ошибок:                1\n"), "{out}");
    let problem = "    [ERR] .code-index/config.json: некорректный exclude_file_pattern '[a': ";
    assert!(out.contains(problem), "{out}");
}

#[test]
fn index_counts_texts_that_are_too_big() {
    let dir = folder("too_big");
    std::fs::create_dir_all(format!("{dir}/.code-index")).unwrap();
    let config = format!("{dir}/.code-index/config.json");
    std::fs::write(config, r#"{"max_file_size":10}"#).unwrap();
    for name in ["big.txt", "Template.xml", "big.py", "Rights.xml"] {
        std::fs::write(format!("{dir}/{name}"), "x = 'long text'\n").unwrap();
    }
    std::fs::write(format!("{dir}/binary.txt"), "\0").unwrap();
    let output = run(&["index", "--path", &dir]);
    let out = text(&output.stdout);
    // Код и права роли размером не ограничены; двоичное найдено, но не взято.
    assert!(out.contains("Проиндексировано:      3\n"), "{out}");
    assert!(out.contains("Найдено файлов:        4\n"), "{out}");
    assert!(out.contains("Не индексируется:      3\n"), "{out}");
}

#[test]
fn a_broken_config_is_an_error() {
    let dir = folder("config");
    assert_eq!(run(&["index", "--path", &dir]).status.code(), Some(0));
    let config = format!("{dir}/.code-index/config.json");
    for (body, reason) in [
        ("{", "EOF while parsing an object at line 1 column 1"),
        ("[]", "ожидался объект JSON"),
        (
            r#"{"max_files":-1}"#,
            "поле `max_files`: ожидалось целое неотрицательное число",
        ),
    ] {
        std::fs::write(&config, body).unwrap();
        let expected = format!("Загрузка IndexConfig: {config}: {reason}");
        let output = run(&["index", "--path", &dir]);
        assert_eq!(failure(&output, 1), format!("Error: {expected}\n"));
        // Сервер начинает работу: у соседних папок всё может быть в порядке.
        let output = run(&["call", "--path", &dir, "stat_file", r#"{"path":"a.py"}"#]);
        assert_eq!(output.status.code(), Some(0));
        let answer = text(&output.stdout);
        assert!(answer.contains(expected.as_str()), "{answer}");
        assert!(answer.contains(r#""status":"error""#), "{answer}");
    }
    assert!(!exists(&format!("{dir}/.code-index/index.rattle.lock")));
}

/// По одной релевантности первым было бы имя, где слово повторяется, а тело короче.
#[test]
fn search_commands_put_the_exact_name_first() {
    let dir = folder("exact");
    let mut rest = String::new();
    for at in 0..200 {
        rest.push_str(format!("    x{at} = y{at}\n").as_str());
    }
    let code = format!(
        "def load():\n{rest}\ndef load_load_load():\n    pass\n\n\
         class Box:\n{rest}\nclass Box_Box_Box:\n    pass\n"
    );
    std::fs::write(format!("{dir}/a.py"), code).unwrap();
    assert!(run(&["index", &dir]).status.success());
    for (command, name) in [("search-function", "load"), ("search-class", "Box")] {
        let done = run(&[command, name, "--path", &dir, "--limit", "1"]);
        let found = ci_json::Json::parse(text(&done.stdout)).unwrap();
        let first = &found.as_array().unwrap()[0];
        let shown = first.get("name").unwrap().as_str();
        assert_eq!(shown, Some(name), "{command}");
    }
}
