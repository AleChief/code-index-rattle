//! Тесты `write_language_back` из `daemon_core/language_detect.rs`.

use ci_config::daemon::parse;
use ci_config::language::write_back;
use std::os::unix::fs::PermissionsExt;

fn file(name: &str, text: &str) -> String {
    let path = std::env::temp_dir().join(format!("ci_config-{name}-{}.toml", std::process::id()));
    std::fs::write(&path, text).unwrap();
    path.to_str().unwrap().to_string()
}

#[test]
fn the_language_goes_to_its_own_entry() {
    let text = "# Комментарий должен сохраниться\n[daemon]\nhttp_port = 8009\n\n[[paths]]\npath = \"/srv/repos/ut\"\nalias = \"ut\"\n\n[[paths]]\npath = \"/srv/repos/foo\"\n";
    let path = file("language", text);
    assert_eq!(write_back(path.as_str(), "/srv/repos/ut", "bsl"), Ok(true));
    let changed = std::fs::read_to_string(path.as_str()).unwrap();
    assert_eq!(
        changed,
        text.replace("alias = \"ut\"\n", "alias = \"ut\"\nlanguage = \"bsl\"\n")
    );
    let config = parse(changed.as_str()).unwrap();
    assert_eq!(config.paths[0].language.as_deref(), Some("bsl"));
    assert!(config.paths[1].language.is_none());
    std::fs::remove_file(path).unwrap();
}

#[test]
fn an_unknown_path_leaves_the_file_alone() {
    let text = "\n[[paths]]\npath = \"/srv/repos/other\"\n";
    let path = file("other", text);
    assert_eq!(
        write_back(path.as_str(), "/srv/repos/missing", "bsl"),
        Ok(false)
    );
    assert_eq!(std::fs::read_to_string(path.as_str()).unwrap(), text);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_file_that_cannot_be_changed_is_reported() {
    let path = file("broken", "x = \n");
    assert_eq!(
        write_back(path.as_str(), "/a", "bsl"),
        Err(format!("Невалидный TOML в {path}"))
    );
    std::fs::write(path.as_str(), "x = 1\n").unwrap();
    assert_eq!(
        write_back(path.as_str(), "/a", "bsl"),
        Err(format!("В {path} отсутствует [[paths]]"))
    );
    std::fs::write(path.as_str(), "paths = 1\n").unwrap();
    assert_eq!(
        write_back(path.as_str(), "/a", "bsl"),
        Err(format!("В {path} ключ `paths` не является массивом таблиц"))
    );
    std::fs::remove_file(path.as_str()).unwrap();
    assert_eq!(
        write_back(path.as_str(), "/a", "bsl"),
        Err(format!("Не удалось прочитать {path}"))
    );
}

#[test]
fn a_failed_write_keeps_the_settings() {
    let folder = std::env::temp_dir().join(format!("ci_config-failed-{}", std::process::id()));
    let folder = folder.to_str().unwrap();
    std::fs::create_dir(folder).unwrap();
    let path = format!("{folder}/daemon.toml");
    let text = "[[paths]]\npath = \"/a\"\n";
    std::fs::write(&path, text).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    // Новый файл записать некуда: его имя занято папкой.
    let fresh = format!("{path}.{}.new", std::process::id());
    std::fs::create_dir(&fresh).unwrap();
    assert!(write_back(path.as_str(), "/a", "bsl").is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    std::fs::remove_dir(&fresh).unwrap();

    // Через ссылку меняется сам файл, права у него прежние.
    let link = format!("{folder}/link.toml");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    assert_eq!(write_back(link.as_str(), "/a", "bsl"), Ok(true));
    assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
    assert!(std::fs::read_to_string(&path).unwrap().contains("\"bsl\""));
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    assert_eq!(std::fs::read_dir(folder).unwrap().count(), 2);
    std::fs::remove_dir_all(folder).unwrap();
}
