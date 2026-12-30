//! Папка без демона: сервер сам держит индекс свежим и сохраняет его.

mod common;

use ci_json::Json;
use common::web::{Client, Home, wait};
use common::{folder, serve};

fn exists(path: &str) -> bool {
    std::fs::metadata(path).is_ok()
}

fn write(dir: &str, function: &str) {
    let text = format!("def {function}():\n    pass\n");
    std::fs::write(format!("{dir}/a.py"), text).unwrap();
}

/// Есть ли функция в ответе; `None` — вместо ответа пришло состояние папки.
fn has(client: &Client, repo: &str, function: &str) -> Option<bool> {
    let arguments = format!(r#"{{"repo":"{repo}","name":"{function}"}}"#);
    let answer = client.call("get_function", &arguments);
    let result = answer.get("result")?.as_array()?;
    Some(!result.is_empty())
}

fn message(client: &Client, repo: &str) -> String {
    let answer = client.call(
        "get_function",
        &format!(r#"{{"repo":"{repo}","name":"x"}}"#),
    );
    assert_eq!(answer.get("status").and_then(Json::as_str), Some("error"));
    answer.get("message").unwrap().as_str().unwrap().to_string()
}

const FILE: [(&str, &str); 1] = [("a.py", "def helper():\n    pass\n")];

fn start(name: &str, aliases: &[&str]) -> (Home, Client) {
    let mut home = Home::new(name);
    for alias in aliases {
        home.repo(alias, &FILE);
    }
    home.configure("[mcp]\ndedup_enabled = false", aliases);
    let port = home.start_serve(&[]);
    (home, Client::connect(port))
}

#[test]
fn a_change_is_in_the_next_answer() {
    let (home, client) = start("fresh", &["r"]);
    let dir = format!("{}/r", home.dir);
    assert_eq!(has(&client, "r", "helper"), Some(true));
    for name in ["second", "third"] {
        // Сразу после прошлой сверки папка не перечитывается: сверки идут не чаще 0,1 с.
        std::thread::sleep(std::time::Duration::from_millis(500));
        write(&dir, name);
        assert_eq!(has(&client, "r", name), Some(true));
    }
    assert_eq!(has(&client, "r", "helper"), Some(false));
    std::thread::sleep(std::time::Duration::from_millis(500));
    std::fs::rename(format!("{dir}/a.py"), format!("{dir}/b.py")).unwrap();
    let files = client.call("list_files", r#"{"repo":"r","pattern":"*.py"}"#);
    let files = files.to_text();
    assert!(files.contains("b.py") && !files.contains("a.py"), "{files}");
}

/// Как бы быстро после правки ни спросили: правят там же, где и в прошлый раз.
#[test]
fn many_quick_changes_are_in_the_very_next_answers() {
    let (home, client) = start("quick", &["r"]);
    let dir = format!("{}/r", home.dir);
    assert_eq!(has(&client, "r", "helper"), Some(true));
    // Первую правку в папке замечает обход, а он идёт не чаще 0,1 с. Дальше правленные файлы
    // и их папки проверяются при каждом вызове.
    std::thread::sleep(std::time::Duration::from_millis(500));
    for round in 0..50 {
        write(&dir, &format!("quick_{round}"));
        assert_eq!(
            has(&client, "r", &format!("quick_{round}")),
            Some(true),
            "правка {round} не видна"
        );
        let text = format!("def new_{round}():\n    pass\n");
        std::fs::write(format!("{dir}/new_{round}.py"), text).unwrap();
        assert_eq!(
            has(&client, "r", &format!("new_{round}")),
            Some(true),
            "новый файл {round} не виден"
        );
    }
}

#[test]
fn the_saved_index_is_read_by_the_next_server() {
    let dir = folder("saved");
    let mut session = serve(std::slice::from_ref(&dir));
    session.open();
    assert_eq!(session.close(), Some(0));
    let index = format!("{dir}/.code-index/index.rattle");
    let before = std::fs::metadata(&index).unwrap().modified().unwrap();
    let mut session = serve(std::slice::from_ref(&dir));
    session.open();
    assert_eq!(session.close(), Some(0));
    let after = std::fs::metadata(&index).unwrap().modified().unwrap();
    assert_eq!(before, after, "папка не менялась, и файл не переписан");
}

#[test]
fn a_reader_takes_over_when_the_writer_leaves() {
    let dir = folder("takeover");
    let pid_file = format!("{dir}/.code-index/index.rattle.lock");
    let mut writer = serve(&[format!("a={dir}")]);
    writer.open();
    let (_home, client) = {
        let mut home = Home::new("takeover");
        home.configure("[mcp]\ndedup_enabled = false", &[]);
        let config = format!("{}/daemon.toml", home.dir);
        let path = format!("r={dir}");
        let port = home.start_serve(&["--path", &path, "--config", &config]);
        (home, Client::connect(port))
    };
    assert_eq!(has(&client, "r", "helper"), Some(true));
    let owner = writer.child.id().to_string();
    assert_eq!(std::fs::read_to_string(&pid_file).unwrap(), owner);
    write(&dir, "early");
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert_eq!(
        has(&client, "r", "early"),
        Some(true),
        "читатель тоже свежий"
    );
    assert_eq!(writer.close(), Some(0));
    assert!(!exists(&pid_file));
    write(&dir, "late");
    wait("сервер занял блокировку", || {
        assert!(has(&client, "r", "late").is_some());
        if exists(&pid_file) { Some(()) } else { None }
    });
    assert_eq!(has(&client, "r", "late"), Some(true));
    assert_ne!(std::fs::read_to_string(&pid_file).unwrap(), owner);
}

#[test]
fn a_folder_that_disappeared_comes_back() {
    let (home, client) = start("lost", &["r", "other"]);
    let dir = format!("{}/r", home.dir);
    assert_eq!(has(&client, "r", "helper"), Some(true));
    std::thread::sleep(std::time::Duration::from_millis(500));
    std::fs::rename(&dir, format!("{dir}-hidden")).unwrap();
    assert!(message(&client, "r").contains(dir.as_str()));
    assert_eq!(has(&client, "other", "helper"), Some(true));
    std::fs::rename(format!("{dir}-hidden"), &dir).unwrap();
    wait("папка вернулась", || {
        has(&client, "r", "helper")
    });
}

/// Испорченные настройки не применяются, пока есть прежние, но начать с ними нельзя.
#[test]
fn a_broken_config_leaves_the_old_settings_in_force() {
    let (mut home, client) = start("config", &["r"]);
    assert_eq!(has(&client, "r", "helper"), Some(true));
    let config = format!("{}/r/.code-index/config.json", home.dir);
    std::fs::write(&config, "{").unwrap();
    write(&format!("{}/r", home.dir), "second");
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert_eq!(has(&client, "r", "second"), Some(true));
    let port = home.start_serve(&[]);
    let client = Client::connect(port);
    let refusal = message(&client, "r");
    assert!(
        refusal.contains("config.json") && refusal.contains("line 1 column 1"),
        "{refusal}"
    );
    std::fs::write(&config, r#"{"exclude_dirs":[]}"#).unwrap();
    wait("настройки исправлены", || {
        has(&client, "r", "second")
    });
}

#[test]
fn wrong_arguments_are_more_important_than_a_folder_that_is_not_ready() {
    let mut home = Home::new("order");
    home.configure("", &["absent"]);
    let port = home.start_serve(&[]);
    let client = Client::connect(port);
    for repo in ["absent", "unknown"] {
        let answer = client.call("get_callers", &format!(r#"{{"repo":"{repo}"}}"#));
        let error = answer.as_str().unwrap();
        assert!(
            error.starts_with("failed to deserialize parameters: missing field `function_name`"),
            "{error}"
        );
    }
    assert!(message(&client, "absent").contains("/absent"));
}
