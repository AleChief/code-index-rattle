//! Перечитывание `serve.toml` и `daemon.toml` без перезапуска. Случаи — из тестов
//! `federation/reload.rs` оригинала; адреса 192.0.2.x отведены для примеров.

mod common;

use ci_json::Json;
use common::web::{Client, Home, Reply, send, wait};

const OLD: &str = "[[paths]]\nalias = \"old\"\nip = \"192.0.2.10\"\n";
const NEW: &str = "[[paths]]\nalias = \"new\"\nip = \"192.0.2.20\"\n";
const FILE: [(&str, &str); 1] = [("a.py", "def helper():\n    pass\n")];

struct Site {
    home: Home,
    client: Client,
}

/// Запись о своём репозитории: в `serve.toml` и в `daemon.toml`.
fn local(home: &Home, alias: &str, folder: &str) -> (String, String) {
    (
        format!("[[paths]]\nalias = \"{alias}\"\nip = \"127.0.0.1\"\n"),
        format!(
            "[[paths]]\nalias = \"{alias}\"\npath = \"{}/{folder}\"\nlanguage = \"python\"\n",
            home.dir
        ),
    )
}

/// Пишет файл за один шаг: слежение за файлами не должно увидеть половину.
fn write(home: &Home, name: &str, text: &str) {
    let file = format!("{}/{name}", home.dir);
    std::fs::write(format!("{file}.new"), text).unwrap();
    std::fs::rename(format!("{file}.new"), file).unwrap();
}

fn list(home: &Home, paths: &str) {
    let text = format!("[me]\nip = \"127.0.0.1\"\n{paths}");
    write(home, "serve.toml", text.as_str());
}

fn site(mut home: Home, paths: &str, daemon: &str) -> Site {
    list(&home, paths);
    write(&home, "daemon.toml", daemon);
    let serve = format!("{}/serve.toml", home.dir);
    let config = format!("{}/daemon.toml", home.dir);
    let port = home.start_serve(&["--serve-config", &serve, "--config", &config]);
    let client = Client::connect(port);
    Site { home, client }
}

/// Сервер с одним чужим репозиторием `old`.
fn remote(name: &str) -> Site {
    site(Home::new(name), OLD, "")
}

fn strings(value: &Json, name: &str) -> Vec<String> {
    let mut out = Vec::new();
    for item in value.get(name).unwrap().as_array().unwrap() {
        out.push(item.as_str().unwrap().to_string());
    }
    out
}

impl Site {
    fn request(&self) -> Reply {
        send(self.client.port, "POST /reload", &[], "")
    }

    /// Перечитывает настройки. Само слежение могло успеть раньше, поэтому сравнивается то,
    /// что вернул этот вызов, вместе с последним итогом из `health`.
    fn reload(&self) -> Json {
        let reply = self.request();
        assert_eq!(reply.status, 200);
        reply.message()
    }

    fn aliases(&self) -> Vec<String> {
        let health = self.client.call("health", "{}");
        strings(health.get("mcp").unwrap(), "repos")
    }
}

fn is_reloaded(result: &Json) -> bool {
    result.get("reloaded") == Some(&Json::Bool(true))
}

fn error(result: &Json) -> String {
    assert!(!is_reloaded(result), "{}", result.to_text());
    result.get("error").unwrap().as_str().unwrap().to_string()
}

#[test]
fn a_new_repo_is_visible_to_sessions_that_are_already_open() {
    let site = remote("reload-add");
    list(&site.home, &format!("{OLD}{NEW}"));
    let result = site.reload();
    assert!(is_reloaded(&result));
    assert_eq!(strings(&result, "added"), ["new"]);
    assert_eq!(result.get("generation"), Some(&Json::Int(1)));
    let names = [
        "reloaded",
        "generation",
        "added",
        "removed",
        "changed",
        "restart_required",
        "error",
        "finished_at_unix",
    ];
    let mut found = Vec::new();
    for (name, _) in result.as_object().unwrap() {
        found.push(name.as_str());
    }
    assert_eq!(found, names);
    assert_eq!(site.aliases(), ["new", "old"]);
    let health = site.client.call("health", "{}");
    let mut last = result;
    last.sort_keys();
    assert_eq!(health.get("config_reload"), Some(&last));
}

#[test]
fn a_new_folder_is_indexed_and_answers() {
    let site = remote("reload-local");
    site.home.repo("mine", &FILE);
    let (serve, daemon) = local(&site.home, "mine", "mine");
    write(&site.home, "daemon.toml", &daemon);
    list(&site.home, &format!("{OLD}{serve}"));
    let result = site.reload();
    assert_eq!(strings(&result, "added"), ["mine"]);
    let args = r#"{"repo":"mine","query":"helper"}"#;
    let found = site.client.call("search_function", args).to_text();
    assert!(found.contains("a.py"), "{found}");
}

#[test]
fn a_mistake_in_the_files_changes_nothing() {
    let site = remote("reload-mistakes");
    let orphan = "[[paths]]\nalias = \"mine\"\nip = \"127.0.0.1\"\n";
    list(&site.home, &format!("{OLD}{orphan}"));
    assert_eq!(
        error(&site.reload()),
        "Локальные алиасы serve.toml без пары в daemon.toml: mine"
    );
    write(&site.home, "serve.toml", "not = [toml");
    assert!(!error(&site.reload()).is_empty());
    std::fs::remove_file(format!("{}/serve.toml", site.home.dir)).unwrap();
    assert!(!error(&site.reload()).is_empty());
    list(&site.home, OLD);
    write(&site.home, "daemon.toml", "not = [toml");
    let result = site.reload();
    assert!(!error(&result).is_empty());
    assert_eq!(result.get("generation"), Some(&Json::Int(0)));
    std::fs::remove_file(format!("{}/daemon.toml", site.home.dir)).unwrap();
    assert!(!error(&site.reload()).is_empty());

    let (serve, daemon) = local(&site.home, "mine", "missing");
    list(&site.home, &serve);
    write(&site.home, "daemon.toml", &daemon);
    let root = format!("{}/missing", site.home.dir);
    assert_eq!(
        error(&site.reload()),
        format!("Корень локального репо 'mine' не существует или не является каталогом: {root}")
    );
    assert!(!std::path::Path::new(&root).exists());
    assert_eq!(site.aliases(), ["old"]);
}

#[test]
fn only_the_moved_folder_is_opened_again() {
    let home = Home::new("reload-moved");
    for folder in ["one", "two", "moved"] {
        home.repo(folder, &[(format!("{folder}.py").as_str(), "x = 1\n")]);
    }
    let (first, first_folder) = local(&home, "one", "one");
    let (second, second_folder) = local(&home, "two", "two");
    let (_, moved_folder) = local(&home, "two", "moved");
    let paths = format!("{first}{second}");
    let site = site(home, &paths, &format!("{first_folder}{second_folder}"));
    let files = |alias: &str| {
        let args = format!(r#"{{"repo":"{alias}","pattern":"*.py"}}"#);
        site.client.call("list_files", &args).to_text()
    };
    assert!(files("one").contains("one.py"));
    assert!(files("two").contains("two.py"));
    write(
        &site.home,
        "daemon.toml",
        &format!("{first_folder}{moved_folder}"),
    );
    let result = site.reload();
    assert_eq!(strings(&result, "changed"), ["two"]);
    assert!(files("one").contains("one.py"));
    assert!(files("two").contains("moved.py"));
    // Прежнюю папку больше никто не держит: её индекс может вести другой процесс.
    let two = format!("{}/two", site.home.dir);
    wait("папка освобождена", || {
        let done = site.home.run(&["index", &two]);
        if done.status.success() {
            Some(())
        } else {
            None
        }
    });
}

#[test]
fn a_removed_repo_is_unknown() {
    let home = Home::new("reload-removed");
    home.repo("mine", &FILE);
    let (serve, daemon) = local(&home, "mine", "mine");
    let site = site(home, &serve, &daemon);
    list(&site.home, "");
    let result = site.reload();
    assert_eq!(strings(&result, "removed"), ["mine"]);
    let args = r#"{"repo":"mine","path":"a.py"}"#;
    let answer = site.client.call("read_file", args);
    let status = answer.get("status").unwrap().as_str();
    assert_eq!(status, Some("unknown_repo"));
}

#[test]
fn settings_of_the_start_need_a_restart() {
    let site = remote("reload-restart");
    write(&site.home, "serve.toml", "[me]\nip = \"127.0.0.2\"\n");
    let result = site.reload();
    assert_eq!(strings(&result, "restart_required"), ["[me].ip"]);
    let message = "Изменение [me].ip требует перезапуска serve";
    assert_eq!(error(&result), message);
    assert_eq!(site.aliases(), ["old"]);

    list(&site.home, &format!("{OLD}{NEW}[pool]\npool_size = 9\n"));
    let result = site.reload();
    assert_eq!(strings(&result, "restart_required"), ["[pool]"]);
    assert_eq!(strings(&result, "added"), ["new"]);
    let reserve = "[pool]\nreserve_for_short_requests = true\n";
    list(&site.home, &format!("{OLD}{NEW}{reserve}"));
    assert_eq!(strings(&site.reload(), "restart_required"), ["[pool]"]);
    // Значения по умолчанию, названные явно, — не правка.
    let same = "[pool]\npool_size = 4\nper_conn_cache_kib = 0\nbusy_timeout_ms = 5000\n";
    list(&site.home, &format!("{OLD}{NEW}{same}"));
    assert!(strings(&site.reload(), "restart_required").is_empty());

    let mcp = "[mcp]\nmass_mode_tools = [\"get_object_structure\"]\n";
    write(&site.home, "daemon.toml", mcp);
    let result = site.reload();
    assert!(is_reloaded(&result));
    assert_eq!(strings(&result, "restart_required"), ["[mcp]"]);
    let both = "[tools]\nenabled = [\"read_file\"]\n\n[cap]\nmax_response_bytes = 20000\n";
    write(&site.home, "daemon.toml", both);
    let result = site.reload();
    assert_eq!(strings(&result, "restart_required"), ["[tools]", "[cap]"]);
}

#[test]
fn reloading_unchanged_files_does_not_count() {
    let site = remote("reload-same");
    for _ in 0..2 {
        let result = site.reload();
        assert!(is_reloaded(&result));
        assert_eq!(result.get("generation"), Some(&Json::Int(0)));
        for name in ["added", "removed", "changed", "restart_required"] {
            assert!(strings(&result, name).is_empty(), "{name}");
        }
    }
}

#[test]
fn simultaneous_reloads_apply_an_edit_once() {
    let site = remote("reload-together");
    list(&site.home, &format!("{OLD}{NEW}"));
    let port = site.client.port;
    let mut threads = Vec::new();
    for _ in 0..4 {
        threads.push(std::thread::spawn(move || {
            send(port, "POST /reload", &[], "").message()
        }));
    }
    for thread in threads {
        let result = thread.join().unwrap();
        assert!(is_reloaded(&result));
        assert_eq!(result.get("generation"), Some(&Json::Int(1)));
    }
    assert_eq!(site.aliases(), ["new", "old"]);
}

#[test]
fn edits_are_noticed_without_a_request() {
    let site = remote("reload-watch");
    let mut listener = site.client.listen();
    let aliases = || site.aliases().join(",");
    list(&site.home, &format!("{OLD}{NEW}"));
    wait("новый репозиторий", || {
        if aliases() == "new,old" {
            Some(())
        } else {
            None
        }
    });
    // Перечень алиасов — часть описаний инструментов, поэтому клиентам о нём сообщают.
    listener.wait("tools/list_changed").unwrap();
    // Удалённый и вновь записанный файл — обычная правка.
    std::fs::remove_file(format!("{}/serve.toml", site.home.dir)).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1200));
    assert_eq!(aliases(), "new,old");
    list(&site.home, NEW);
    wait("прежний репозиторий удалён", || {
        if aliases() == "new" { Some(()) } else { None }
    });
}

/// `[me].token` ничего не защищает, и тому, кто его задал, об этом говорит журнал: при запуске и
/// при каждом перечитывании. Самого токена в журнале нет.
#[test]
fn a_token_that_protects_nothing_is_reported_without_its_value() {
    let note = "[me].token в serve.toml не проверяется";
    let given = format!("token = \"sk-7f3a\"\n{OLD}");
    let site = remote("reload-token");
    for paths in [OLD.to_string(), format!("token = \" \"\n{OLD}")] {
        list(&site.home, &paths);
        assert!(is_reloaded(&site.reload()));
    }
    let journal = site.home.log(0);
    assert!(!journal.contains("[me].token"), "{journal}");
    let mut count = 0;
    for _ in 0..2 {
        list(&site.home, &given);
        assert!(is_reloaded(&site.reload()));
        let journal = site.home.log(0);
        let seen = journal.matches(note).count();
        assert!(seen > count, "{journal}");
        count = seen;
        assert!(!journal.contains("7f3a"), "{journal}");
    }

    // Место ошибки названо, значение — нет: ни в ответе, ни в журнале.
    list(&site.home, &format!("token = 739\n{OLD}"));
    let answer = site.reload().to_text();
    assert!(answer.contains("TOML parse error at line "), "{answer}");
    let journal = site.home.log(0);
    assert!(!format!("{answer}{journal}").contains("739"), "{answer}");

    let home = Home::new("reload-token-start");
    let started = self::site(home, &given, "");
    let journal = started.home.log(0);
    assert_eq!(journal.matches(note).count(), 1, "{journal}");
    assert!(journal.contains("rattle/deploy/proxy"), "{journal}");
    assert!(!journal.contains("7f3a"), "{journal}");
}
