//! Решения на настоящем индексе порта: членство, свежесть, исключения, владелец индекса,
//! устойчивость к вводу. Ожидания подтверждены сверкой с `code-index-guard` 1.26.0.

mod common;

use ci_base::paths::{INDEX_FILE, LOCK_FILE, OS_LOCK_FILE, repo_file};
use ci_guard::config::{self, Config};
use ci_guard::guard::is_served;
use ci_json::Json;
use common::{Folder, config, object, payload, verdict};
use std::time::Instant;

fn text(name: &str, value: &str) -> Json {
    object(&[(name, Json::text(value))])
}

fn sample(folder: &Folder) -> Config {
    folder.write("app/.code-index/config.json", "\u{feff}{\"exclude_dirs\":[\"Скрыто\"],\"exclude_file_patterns\":[\"*_run_*.json\"],\"max_code_file_size_bytes\":600}".as_bytes());
    folder.write("app/src/main.rs", "fn main() {}\n".repeat(20).as_bytes());
    folder.write("app/src/big.rs", "fn a() {}\n".repeat(200).as_bytes());
    folder.write("app/big.html", "<p>x</p>\n".repeat(200).as_bytes());
    folder.write(
        "app/Документы/Заказ клиента.bsl",
        "Процедура А()\nКонецПроцедуры\n".as_bytes(),
    );
    folder.write("app/.env", b"A=1\n");
    folder.write("app/logo.png", b"\x89PNG\0");
    folder.write("app/Скрыто/x.py", b"x = 1\n");
    folder.write("app/report_run_1.json", b"{}\n");
    let root = folder.index("app");
    config(&[(root.as_str(), "app")])
}

#[test]
fn read_is_refused_only_for_files_the_index_serves() {
    let folder = Folder::new();
    let config = sample(&folder);
    let check = |name: &str, expected: &str| {
        let call = payload("Read", text("file_path", folder.path(name).as_str()), "/");
        assert_eq!(verdict(&config, call.as_str(), "").0, expected, "{name}");
    };
    check("app/src/main.rs", "ОТКАЗ");
    check("app/Документы/Заказ клиента.bsl", "ОТКАЗ");
    // Больше предела кода, но язык хранится и как текст: `read_file` его отдаёт.
    check("app/big.html", "ОТКАЗ");
    for name in [
        "src/big.rs",
        ".env",
        "logo.png",
        "Скрыто/x.py",
        "report_run_1.json",
        "нет.rs",
        "",
    ] {
        check(format!("app/{name}").as_str(), "пропуск");
    }
    check("app-2/src/main.rs", "пропуск");
    folder.touch("app/src/main.rs");
    check("app/src/main.rs", "пропуск");
    // Удалённый файл индекс ещё отдаёт.
    std::fs::remove_file(folder.path("app/src/main.rs")).unwrap();
    check("app/src/main.rs", "ОТКАЗ");
}

/// Правит индекс так же, как демон: сам индекс и список файлов остаются прежними, а новое
/// ложится в файл изменений.
fn save_changes(root: &str) {
    let options = ci_index::default_options();
    let index = ci_daemon::changes::load(root).unwrap().index;
    let found = ci_index::find_changes(&index, &options).unwrap();
    let layer = index.changes(found.files, &found.removed).unwrap();
    let base = ci_index::open(repo_file(root, INDEX_FILE).as_str()).unwrap();
    let base = ci_daemon::changes::print_of(&base);
    ci_daemon::changes::write(root, base.as_str(), None, &layer).unwrap();
}

/// Целиком индекс пишется, когда папка успокоится. До тех пор о правленых, новых и убранных
/// из индекса файлах знает только файл изменений.
#[test]
fn files_edited_since_the_last_whole_save_are_guarded() {
    let folder = Folder::new();
    let config = sample(&folder);
    let root = folder.path("app");
    let check = |name: &str, expected: &str| {
        let call = payload("Read", text("file_path", folder.path(name).as_str()), "/");
        assert_eq!(verdict(&config, call.as_str(), "").0, expected, "{name}");
        let relative = name.strip_prefix("app/").unwrap();
        let command = text("command", format!("cat {relative}").as_str());
        let call = payload("Bash", command, root.as_str());
        assert_eq!(verdict(&config, call.as_str(), "").0, expected, "{name}");
    };
    folder.write("app/src/main.rs", b"fn main() { edited(); }\n");
    folder.touch("app/src/main.rs");
    folder.write("app/src/new.rs", b"fn created() {}\n");
    folder.write("app/big.html", b"\0");
    // Индекс отстал: `read_file` вернул бы старое.
    check("app/src/main.rs", "пропуск");
    check("app/src/new.rs", "пропуск");
    save_changes(root.as_str());
    check("app/src/main.rs", "ОТКАЗ");
    check("app/src/new.rs", "ОТКАЗ");
    // Файл стал двоичным, и в индексе его больше нет.
    check("app/big.html", "пропуск");
    // Изменения к другому индексу не действуют.
    folder.write("app/src/new.rs", b"fn renamed() {}\n");
    folder.index("app");
    std::fs::remove_file(folder.path("app/src/new.rs")).unwrap();
    folder.index("app");
    check("app/src/new.rs", "пропуск");
}

/// Старый индекс без списка читается целиком, повреждённый не доказывает ничего.
#[test]
fn list_is_optional_and_damage_abstains() {
    let folder = Folder::new();
    let config = sample(&folder);
    let call = payload(
        "Read",
        text("file_path", folder.path("app/src/main.rs").as_str()),
        "/",
    );
    let index = folder.path("app/.code-index/index.rattle");
    let list = ci_index::file_list_path(index.as_str());
    let whole = verdict(&config, call.as_str(), "");
    assert_eq!(whole.0, "ОТКАЗ");
    std::fs::write(list.as_str(), b"CI-FILES").unwrap();
    assert_eq!(verdict(&config, call.as_str(), ""), whole);
    std::fs::remove_file(list.as_str()).unwrap();
    assert_eq!(verdict(&config, call.as_str(), ""), whole);
    std::fs::write(index.as_str(), b"CI-RATTL").unwrap();
    assert_eq!(verdict(&config, call.as_str(), "").0, "пропуск");
    std::fs::remove_file(index.as_str()).unwrap();
    assert_eq!(verdict(&config, call.as_str(), "").0, "пропуск");
}

#[test]
fn commands_name_the_same_lines() {
    let folder = Folder::new();
    let config = sample(&folder);
    let root = folder.path("app");
    for (command, expected) in [
        (
            "cat src/main.rs",
            "read_file(repo=\"app\", path=\"src/main.rs\").",
        ),
        ("head src/main.rs", "line_start=1, line_end=10)"),
        ("head -n 5 src/main.rs", "line_start=1, line_end=5)"),
        ("tail -7 src/main.rs", "line_start=lines_total-7+1)"),
        ("sed -n '3,$p' src/main.rs", "line_start=3)"),
        ("cat \"Документы/Заказ клиента.bsl\"", ""),
        ("cat 'src/main.rs' | head", ""),
        ("cat src/big.rs", ""),
        ("gc src/main.rs -First 3", "line_start=1, line_end=3)"),
        ("grep -rn x src", "grep_code/grep_text"),
        ("ls src/main.rs", ""),
        ("ls Скрыто", ""),
        ("find . -name '*.png'", ""),
    ] {
        let (word, answer) = verdict(
            &config,
            payload("Bash", text("command", command), root.as_str()).as_str(),
            "",
        );
        let wanted = if expected.is_empty() {
            "пропуск"
        } else {
            "ОТКАЗ"
        };
        assert_eq!(word, wanted, "{command}");
        let reason = answer.replace("\\\"", "\"");
        assert!(reason.contains(expected), "{command}: {reason}");
    }
}

/// Владелец остановлен — запрещать чтение нельзя: индекс ответить не может.
#[test]
fn stopped_owner_releases_the_guard() {
    let folder = Folder::new();
    let root = folder.path("repo");
    std::fs::create_dir_all(repo_file(root.as_str(), "")).unwrap();
    let served = || is_served(root.as_str());
    assert!(served(), "индекса здесь нет: судить не по чему");
    std::fs::write(repo_file(root.as_str(), INDEX_FILE), "").unwrap();
    assert!(
        served(),
        "блокировки ещё не было: индекс построен отдельной командой"
    );
    let lock = std::fs::File::create(repo_file(root.as_str(), OS_LOCK_FILE)).unwrap();
    lock.lock().unwrap();
    let pid = repo_file(root.as_str(), LOCK_FILE);
    std::fs::write(pid.as_str(), "1").unwrap();
    assert!(served(), "владелец работает");
    lock.unlock().unwrap();
    assert!(!served(), "владелец снят аварийно, файл остался");
    std::fs::remove_file(pid.as_str()).unwrap();
    assert!(!served(), "владелец остановлен");
}

#[test]
fn config_sources_and_aliases() {
    let folder = Folder::new();
    let daemon = folder.write(
        "daemon.toml",
        "[[paths]]\npath = \"/r/Мой Проект/\"\n[[paths]]\npath = '/r/a'\nalias = \"первый\"\n[[paths]]\nalias = \"без пути\"\n".as_bytes(),
    );
    // Ключ после `[[local]]` принадлежит ему, но оригинал его находил.
    let own = folder.write(
        "guard.toml",
        format!("[[local]]\npath = \"/r/a/\"\nalias = \"второй\"\n[[local]]\npath = \"/r/b\"\ndaemon_toml = \"{daemon}\"\nevents_db = \"/x/e.db\"\n").as_bytes(),
    );
    let loaded = config::read(Some(own.clone()), None);
    let mut found = Vec::new();
    for root in &loaded.roots {
        found.push((root.path.as_str(), root.alias.as_str()));
    }
    assert_eq!(
        found,
        [
            ("/r/Мой Проект", "мой_проект"),
            ("/r/a", "первый"),
            ("/r/b", "b")
        ]
    );
    assert_eq!(loaded.events_db.as_deref(), Some("/x/e.db"));
    // Отдельно заданный путь к `daemon.toml` главнее ключа.
    let empty = config::read(Some(own), Some(folder.path("нет.toml")));
    assert_eq!(empty.roots.len(), 2);
    let broken = folder.write("broken.toml", b"[[local]\npath = 1");
    assert!(config::read(Some(broken), None).roots.is_empty());
    assert!(config::read(None, None).roots.is_empty());
    let odd = folder.write(
        "odd.toml",
        b"local = 1\npaths = [1, {path = 2}]\nevents_db = [1]\n",
    );
    assert!(config::read(Some(odd.clone()), Some(odd)).roots.is_empty());
}

#[test]
fn roots_are_listed_for_the_session() {
    assert!(ci_guard::roots_context(&Config::default(), "", Instant::now()).is_none());
    let config = config(&[("/r/a", "a"), ("/r/b", "")]);
    let text = ci_guard::roots_context(&config, "mcp__x__", Instant::now()).unwrap();
    assert!(
        text.starts_with("{\"hookSpecificOutput\":{\"additionalContext\":\"Каталоги в индексе")
    );
    assert!(text.ends_with("\\n\\n/r/a → a\\n/r/b\\n\",\"hookEventName\":\"SessionStart\"}}"));
    assert!(text.contains("mcp__x__read_file, mcp__x__grep_code"));
}

/// Ввод не того вида — воздержаться. Паника здесь уронила бы процесс, а с ним и тест.
#[test]
fn odd_input_never_panics() {
    let folder = Folder::new();
    let config = sample(&folder);
    let root = folder.path("app");
    for input in [
        "",
        " ",
        "null",
        "[]",
        "{}",
        "1",
        "\"x\"",
        "{\"tool_name\":1}",
        "{\"tool_name\":\"Bash\"}",
    ] {
        assert_eq!(verdict(&config, input, "").0, "пропуск", "{input}");
    }
    let deep = "[".repeat(200_000);
    assert_eq!(verdict(&config, deep.as_str(), "").0, "пропуск");
    let odd = [
        Json::Null,
        Json::Bool(true),
        Json::Int(-1),
        Json::Float(1.5),
        Json::text(""),
        Json::text("\0"),
        Json::text("ё"),
        Json::String("/".repeat(10_000)),
        Json::Array(vec![Json::Null]),
        object(&[("a", Json::Null)]),
    ];
    for tool in ["Read", "Grep", "Glob", "Bash", "PowerShell"] {
        for name in [
            "file_path",
            "limit",
            "offset",
            "path",
            "glob",
            "pattern",
            "command",
        ] {
            for value in &odd {
                let file = Json::String(format!("{root}/src/main.rs"));
                let input = object(&[("file_path", file), (name, value.clone())]);
                verdict(&config, payload(tool, input, root.as_str()).as_str(), "");
                let call = object(&[
                    ("cwd", value.clone()),
                    ("tool_name", Json::text(tool)),
                    ("tool_input", object(&[(name, value.clone())])),
                ]);
                verdict(&config, call.to_text().as_str(), "");
            }
        }
    }
}

/// Команды, на которых прямолинейный разбор работал бы минутами или съел бы память.
#[test]
fn hostile_commands_are_quick() {
    let folder = Folder::new();
    let config = sample(&folder);
    let root = folder.path("app");
    let mut doubling = "a0=xxxxxxxx".to_string();
    for i in 1..60 {
        // Значение с `$` не присваивается, пока не раскрыто, а раскрывается вдвое длиннее.
        doubling.push_str(format!("; a{i}=$a{}$a{}", i - 1, i - 1).as_str());
    }
    doubling.push_str("; grep x $a59");
    let started = Instant::now();
    for command in [
        doubling,
        format!("grep x {}", "a ".repeat(60_000)),
        format!("grep x {}", "/r/ap".repeat(20_000)),
        format!("ls {}", "x;".repeat(60_000)),
        format!("cat {}", "'".repeat(120_000)),
        "a=b;".repeat(30_000),
        "cd ..;".repeat(20_000),
        "x".repeat(10_000_000),
        "<<".repeat(60_000),
        "@'\n".repeat(40_000),
    ] {
        for tool in ["Bash", "PowerShell"] {
            verdict(
                &config,
                payload(tool, text("command", command.as_str()), root.as_str()).as_str(),
                "",
            );
        }
    }
    assert!(started.elapsed().as_secs() < 60, "{:?}", started.elapsed());
}
