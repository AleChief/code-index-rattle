//! `migrate_languages` оригинала: язык папки определяется и дописывается в `daemon.toml`.

mod common;

use ci_config::daemon::parse;
use ci_daemon::languages::fill;
use common::{folder, write};

#[test]
fn missing_languages_are_found_and_written_back() {
    let root = folder("languages");
    write(&root, "rust_repo/Cargo.toml", "");
    write(&root, "bsl_repo/Configuration.xml", "");
    let file = format!("{root}/daemon.toml");
    let text = format!(
        "# user comment\n[[paths]]\npath = '{root}/rust_repo'\n\n[[paths]]\npath = '{root}/bsl_repo'\n"
    );
    std::fs::write(&file, &text).unwrap();
    let mut config = parse(&text).unwrap();
    fill(&file, &mut config);
    assert_eq!(config.paths[0].language.as_deref(), Some("rust"));
    assert_eq!(config.paths[1].language.as_deref(), Some("bsl"));
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("# user comment"));
    assert!(text.contains(r#"language = "rust""#));
    assert!(text.contains(r#"language = "bsl""#));
}

#[test]
fn a_given_language_is_kept() {
    let root = folder("given");
    write(&root, "repo/Cargo.toml", "");
    let file = format!("{root}/daemon.toml");
    let text = format!("[[paths]]\npath = '{root}/repo'\nlanguage = \"python\"\n");
    std::fs::write(&file, &text).unwrap();
    let mut config = parse(&text).unwrap();
    fill(&file, &mut config);
    assert_eq!(config.paths[0].language.as_deref(), Some("python"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
}

#[test]
fn an_unknown_language_is_not_a_failure() {
    let root = folder("unknown");
    std::fs::create_dir(format!("{root}/empty")).unwrap();
    let file = format!("{root}/daemon.toml");
    let text = format!("[[paths]]\npath = '{root}/empty'\n");
    std::fs::write(&file, &text).unwrap();
    let mut config = parse(&text).unwrap();
    fill(&file, &mut config);
    assert_eq!(config.paths[0].language, None);
}
