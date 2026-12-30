//! Тесты `federation/{config,repos,whitelist}.rs` оригинала.

use ci_config::repos::{git_warnings, merge};
use ci_config::serve::{DEFAULT_REMOTE_PORT, load_from_folder, parse, validate};
use ci_config::{DaemonConfig, ServeConfig, daemon, whitelist};
use std::net::IpAddr;

fn read(text: &str) -> ServeConfig {
    let config = parse(text).unwrap();
    validate(&config).unwrap();
    config
}

fn folder(name: &str) -> String {
    let path = std::env::temp_dir().join(format!("ci_config-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path.to_str().unwrap().to_string()
}

fn address(text: &str) -> IpAddr {
    text.parse().unwrap()
}

#[test]
fn a_file_is_read() {
    let config = read(
        "[me]\nip = \"192.0.2.10\"\n[[paths]]\nalias = \"ut\"\nip = \"192.0.2.50\"\nport = 8021\n[[paths]]\nalias = \"dev\"\nip = \"192.0.2.10\"\n",
    );
    assert_eq!(config.me.ip, "192.0.2.10");
    assert!(config.me.token.is_none());
    assert!(config.me.allowed_hosts.is_empty());
    assert_eq!(config.paths.len(), 2);
    assert_eq!(config.paths[0].effective_port(), 8021);
    assert_eq!(config.paths[1].port, None);
    assert_eq!(config.paths[1].effective_port(), DEFAULT_REMOTE_PORT);

    let config = read(
        "[me]\nip = \"127.0.0.1\"\ntoken = \"secret\"\nallowed_hosts = [\"192.0.2.10\", \"ci.internal:8011\"]\n[pool]\npool_size = 2\nreserve_for_short_requests = true\n",
    );
    assert!(config.paths.is_empty());
    assert_eq!(config.me.token.as_deref(), Some("secret"));
    assert_eq!(config.me.allowed_hosts, ["192.0.2.10", "ci.internal:8011"]);
    assert_eq!(config.pool.pool_size, Some(2));
    assert!(config.pool.reserve_for_short_requests);
}

#[test]
fn a_missing_file_means_no_federation() {
    let folder = folder("serve");
    assert_eq!(load_from_folder(folder.as_str()), Ok(None));
    std::fs::write(format!("{folder}/serve.toml"), "[me]\nip = \"127.0.0.1\"\n").unwrap();
    let config = load_from_folder(folder.as_str()).unwrap().unwrap();
    assert_eq!(config.me.ip, "127.0.0.1");
    std::fs::remove_dir_all(folder).unwrap();
}

fn network(me: &str, paths: &[(&str, &str, u16)]) -> ServeConfig {
    let mut text = format!("[me]\nip = '{me}'\n");
    for (alias, ip, port) in paths {
        text.push_str(format!("[[paths]]\nalias = '{alias}'\nip = '{ip}'\n").as_str());
        if *port != 0 {
            text.push_str(format!("port = {port}\n").as_str());
        }
    }
    read(text.as_str())
}

fn local(paths: &[(&str, &str)]) -> DaemonConfig {
    let mut text = String::new();
    for (path, more) in paths {
        text.push_str(format!("[[paths]]\npath = '{path}'\n{more}\n").as_str());
    }
    daemon::parse(text.as_str()).unwrap()
}

#[test]
fn local_and_remote_repos_are_merged() {
    let serve = network(
        "192.0.2.10",
        &[
            ("ut", "192.0.2.50", 8021),
            ("dev", "192.0.2.10", 0),
            ("missing", "192.0.2.10", 0),
            ("wms", "192.0.2.51", 0),
        ],
    );
    let daemon = local(&[(
        "/нет/dev_repo",
        "alias = 'dev'\ngit = true\ngit_path = '/нет'",
    )]);
    let (repos, warnings) = merge(&serve, &daemon);
    let mut seen = Vec::new();
    for repo in &repos {
        seen.push((repo.alias.as_str(), repo.is_local(), repo.port));
    }
    assert_eq!(
        seen,
        [
            ("ut", false, 8021),
            ("dev", true, DEFAULT_REMOTE_PORT),
            ("wms", false, DEFAULT_REMOTE_PORT)
        ]
    );
    assert_eq!(repos[1].root.as_deref(), Some("/нет/dev_repo"));
    assert!(repos[1].git.is_enabled);
    assert_eq!(repos[1].git.path.as_deref(), Some("/нет"));
    assert!(!repos[0].git.is_enabled);
    assert_eq!(
        warnings,
        [
            "serve.toml: репо 'missing' помечен как локальный (ip=192.0.2.10), но в daemon.toml нет PathEntry с этим алиасом. Репо пропущен."
        ]
    );
}

#[test]
fn a_default_alias_is_found_too() {
    let serve = network("127.0.0.1", &[("repo1c", "127.0.0.1", 0)]);
    let (repos, warnings) = merge(&serve, &local(&[("/нет/Repo1C", "")]));
    assert!(warnings.is_empty());
    assert_eq!(repos.len(), 1);
    assert!(repos[0].is_local());
}

#[test]
fn a_git_path_without_git_does_nothing() {
    let daemon = local(&[
        ("/нет/a", "git_path = '/x'"),
        ("/нет/b", "git = true\ngit_path = '/x'"),
    ]);
    assert_eq!(
        git_warnings(&daemon),
        [
            "config_watch: у /нет/a задан git_path, но git не включён (нужно git = true) — путь игнорируется"
        ]
    );
    let serve = network("127.0.0.1", &[("a", "127.0.0.1", 0)]);
    let (repos, _) = merge(&serve, &daemon);
    assert_eq!(repos[0].git.path, None);
}

#[test]
fn only_known_machines_are_allowed() {
    let list = whitelist::build(&network(
        "192.0.2.10",
        &[("ut", "192.0.2.50", 0), ("dev", "192.0.2.10", 0)],
    ));
    assert_eq!(list.len(), 4);
    for text in [
        "127.0.0.1",
        "::1",
        "192.0.2.50",
        "192.0.2.10",
        "::ffff:192.0.2.50",
    ] {
        assert!(whitelist::is_allowed(&list, address(text)), "{text}");
    }
    assert!(!whitelist::is_allowed(&list, address("192.0.2.51")));
    assert_eq!(
        whitelist::refusal(address("::ffff:192.0.2.51")),
        "{\"error\":\"forbidden\",\"peer\":\"192.0.2.51\"}"
    );

    let mut broken = network("192.0.2.10", &[("ut", "192.0.2.50", 0)]);
    broken.paths[0].ip = "not-ip".to_string();
    assert_eq!(whitelist::build(&broken).len(), 3);
}
