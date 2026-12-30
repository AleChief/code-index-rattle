//! Что обслуживает сервер: командная строка, `daemon.toml`, `serve.toml`. Случаи — из `cli.rs`
//! и `mcp/config_watch.rs` оригинала.

#[path = "../src/settings.rs"]
#[allow(dead_code)]
mod settings;

use settings::{allowed_hosts, declares_sections, federated, federation_file, reload, single};
use std::path::PathBuf;
use std::time::Duration;

/// Папка с настройками; удаляется в конце теста.
struct Folder(PathBuf);

impl Folder {
    fn file(&self, name: &str, text: &str) -> String {
        let path = self.path(name);
        std::fs::write(path.as_str(), text).unwrap();
        path
    }

    fn path(&self, name: &str) -> String {
        self.0.join(name).to_str().unwrap().to_string()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn folder(name: &str) -> Folder {
    let dir = std::env::temp_dir().join(format!("ci_mcp_settings_{}_{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    Folder(dir)
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| item.to_string()).collect()
}

#[test]
fn only_explicit_serve_sections_trigger_the_warning() {
    let paths = "[[paths]]\npath = \"C:/repo\"\ngit = true\n";
    assert!(!declares_sections(""));
    assert!(!declares_sections(paths));
    assert!(!declares_sections("[[paths]\nbroken"));
    assert!(!declares_sections("tools = 1\n"));
    for section in [
        "[tools]\nenabled = []\n",
        "[mcp]\n",
        "[cap]\nmax_response_bytes = 1\n",
    ] {
        assert!(
            declares_sections(format!("{paths}{section}").as_str()),
            "{section}"
        );
    }
    assert!(declares_sections("\u{feff}[mcp]\n"));
}

#[test]
fn wildcard_addresses_add_nothing_to_allowed_hosts() {
    for bind in ["0.0.0.0", "::", "[::]", "", "  "] {
        assert!(allowed_hosts(bind, &[]).is_empty(), "{bind}");
    }
}

#[test]
fn the_bind_address_is_always_an_allowed_host() {
    assert_eq!(allowed_hosts("192.0.2.10", &[]), ["192.0.2.10"]);
}

#[test]
fn configured_hosts_extend_the_bind_address_without_repeats() {
    let configured = strings(&["192.0.2.10", " ci.internal:8011 ", "", "CI.INTERNAL:8011"]);
    assert_eq!(
        allowed_hosts("192.0.2.10", &configured),
        ["192.0.2.10", "ci.internal:8011"]
    );
}

#[test]
fn paths_from_the_command_line_are_named_and_sorted() {
    let dir = folder("named");
    let config = dir.file("daemon.toml", "");
    let plan = single(&strings(&["b=/two", "a = /one"]), Some(config.as_str())).unwrap();
    let found: Vec<(&str, &str)> = plan
        .places
        .iter()
        .map(|place| (place.alias.as_str(), place.dir.as_str()))
        .collect();
    assert_eq!(found, [("a", " /one"), ("b", "/two")]);
    assert!(plan.places.iter().all(|place| place.is_named));

    let plan = single(&strings(&["/one"]), Some(config.as_str())).unwrap();
    assert_eq!(plan.places[0].alias, "default");

    let error = single(&strings(&["=/one"]), Some(config.as_str())).unwrap_err();
    assert_eq!(error, "Пустой alias в --path '=/one'. Формат: alias=dir.");
    let error = single(&strings(&["a=/1", "b=/2", "a=/3"]), Some(config.as_str())).unwrap_err();
    assert_eq!(
        error,
        "Алиас репо 'a' указан дважды — алиасы должны быть уникальны."
    );
}

#[test]
fn a_config_without_paths_needs_paths_on_the_command_line() {
    let dir = folder("empty");
    let config = dir.file("daemon.toml", "[mcp]\n");
    let error = single(&[], Some(config.as_str())).unwrap_err();
    assert!(error.contains("нет ни одной секции [[paths]]"), "{error}");
    let missing = dir.path("absent.toml");
    let error = single(&[], Some(missing.as_str())).unwrap_err();
    assert!(error.starts_with("чтение конфигурации "), "{error}");
}

/// Язык одиночного режима: из записи с тем же алиасом, без записи — по самой папке (`None`).
#[test]
fn language_of_a_command_line_path_comes_from_the_entry_with_its_alias() {
    let dir = folder("language");
    let config = dir.file(
        "daemon.toml",
        "[[paths]]\npath = \"/other\"\nalias = \"a\"\nlanguage = \"python\"\ngit = true\n",
    );
    let plan = single(&strings(&["a=/one", "b=/two"]), Some(config.as_str())).unwrap();
    assert_eq!(plan.places[0].language.as_deref(), Some("python"));
    assert_eq!(plan.places[0].dir, "/one");
    assert!(plan.places[0].git.is_enabled);
    assert_eq!(plan.places[1].language, None);
    assert!(!plan.places[1].git.is_enabled);
}

#[test]
fn sections_of_the_config_become_settings() {
    let dir = folder("sections");
    let config = dir.file(
        "daemon.toml",
        r#"
[[paths]]
path = "/srv/a"

[tools]
enabled = ["get_stats", "grep_code"]

[mcp]
dedup_enabled = false
default_repo = "  a  "
tool_timeout_sec = 7
batch_wait_ms = 15
mass_mode_tools = ["get_stats"]

[cap]
max_response_bytes = 5000
max_response_bytes_hard = 0
max_function_body_chars = 30
"#,
    );
    let plan = single(&[], Some(config.as_str())).unwrap();
    let settings = &plan.settings;
    assert_eq!(settings.allowed_tools, ["get_stats", "grep_code"]);
    assert_eq!(settings.mass_mode_tools, ["get_stats"]);
    assert!(!settings.dedup_enabled);
    assert_eq!(settings.default_repo.as_deref(), Some("a"));
    assert_eq!(settings.tool_timeout, Some(Duration::from_secs(7)));
    assert_eq!(settings.batch_wait, Duration::from_millis(15));
    assert_eq!(settings.limits.response_bytes, 5000);
    assert_eq!(settings.limits.body_chars, 30);
    // Ноль — не «без предела»: действует обычный потолок.
    let standard = settings::Settings::standard();
    assert_eq!(
        settings.limits.response_bytes_hard,
        standard.limits.response_bytes_hard
    );
    assert!(standard.dedup_enabled);
    assert_eq!(plan.config_file.as_deref(), Some(config.as_str()));
    assert!(!plan.places[0].is_named);
}

#[test]
fn reload_picks_up_languages() {
    let dir = folder("reload");
    let text = r#"
[[paths]]
path = "/tmp/x"
language = "bsl"

[[paths]]
path = "/tmp/y"
language = "python"

[[paths]]
path = "/tmp/z"
"#;
    let config = dir.file("daemon.toml", text);
    let languages: Vec<Option<String>> = reload(config.as_str())
        .unwrap()
        .iter()
        .map(|place| place.language.clone())
        .collect();
    assert_eq!(
        languages,
        [Some("bsl".to_string()), Some("python".to_string()), None]
    );
}

/// Прежние языки остаются в силе: файл мог пропасть на миг, пока его сохраняет редактор.
#[test]
fn reload_of_a_missing_file_is_an_error_that_changes_nothing() {
    let dir = folder("missing");
    assert!(reload(dir.path("never_existed.toml").as_str()).is_err());
}

/// Git включает только `git = true`; `git_path` без него отбрасывается.
#[test]
fn git_settings_follow_the_flag() {
    let dir = folder("git");
    let text = r#"
[[paths]]
path = "/srv/a"
alias = "a"
git = true

[[paths]]
path = "/srv/b"
alias = "b"
git_path = "/srv/repo"

[[paths]]
path = "/srv/c"
alias = "c"
"#;
    let config = dir.file("daemon.toml", text);
    let places = reload(config.as_str()).unwrap();
    assert!(places[0].git.is_enabled);
    assert_eq!(places[0].git.path, None);
    assert!(!places[1].git.is_enabled);
    assert_eq!(places[1].git.path, None);
    assert!(!places[2].git.is_enabled);
}

#[test]
fn serve_config_is_used_only_over_http_without_paths() {
    let dir = folder("choice");
    let given = dir.file("serve.toml", "[me]\nip = \"127.0.0.1\"\n");
    let given = given.as_str();
    let one = strings(&["/one"]);
    assert_eq!(federation_file("stdio", &[], Some(given)), Ok(None));
    assert_eq!(federation_file("http", &one, Some(given)), Ok(None));
    assert_eq!(
        federation_file("http", &[], Some(given)),
        Ok(Some(given.to_string()))
    );
    let missing = dir.path("absent.toml");
    let error = federation_file("http", &[], Some(missing.as_str())).unwrap_err();
    assert!(error.ends_with("absent.toml не существует."), "{error}");
}

#[test]
fn a_federated_server_knows_repos_of_all_machines() {
    let dir = folder("federated");
    let serve = dir.file(
        "serve.toml",
        "[me]\nip = \"10.0.0.1\"\n\n\
         [[paths]]\nalias = \"theirs\"\nip = \"10.0.0.2\"\n\n\
         [[paths]]\nalias = \"mine\"\nip = \"10.0.0.1\"\n\n\
         [[paths]]\nalias = \"other\"\nip = \"10.0.0.2\"\nport = 8021\n\n\
         [[paths]]\nalias = \"lost\"\nip = \"10.0.0.1\"\n",
    );
    let config = dir.file(
        "daemon.toml",
        "[[paths]]\npath = \"/srv/mine\"\nalias = \"mine\"\nlanguage = \"go\"\ngit = true\n\n\
         [[paths]]\npath = \"/srv/unlisted\"\nalias = \"unlisted\"\nlanguage = \"bsl\"\n",
    );
    let plan = federated(serve.as_str(), Some(config.as_str())).unwrap();
    let mut aliases = Vec::new();
    for place in &plan.places {
        aliases.push(place.alias.as_str());
    }
    // Своего репозитория без папки в `daemon.toml` нет.
    assert_eq!(aliases, ["mine", "other", "theirs"]);
    let mine = &plan.places[0];
    assert_eq!(mine.dir, "/srv/mine");
    assert_eq!(mine.language.as_deref(), Some("go"));
    assert!(mine.git.is_enabled);
    assert_eq!(mine.peer, None);
    let other = plan.places[1].peer.as_ref().unwrap();
    assert_eq!((other.ip.as_str(), other.port), ("10.0.0.2", 8021));
    let theirs = plan.places[2].peer.as_ref().unwrap();
    assert_eq!((theirs.ip.as_str(), theirs.port), ("10.0.0.2", 8011));
    // Инструменты языка нужны и для чужих репозиториев.
    assert_eq!(plan.settings.languages, ["go", "bsl"]);
    assert_eq!(plan.federation.unwrap().file, serve);
}
