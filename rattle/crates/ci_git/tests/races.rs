//! `git gc` и `git pack-refs` меняют хранилище, пока его читают.

mod common;

use ci_git::odb::Kind;
use ci_git::repo::Repo;
use common::Folder;
use std::path::Path;
use std::process::Command;

fn git(folder: &str, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(["-c", "gc.auto=0", "-c", "init.defaultBranch=main"])
        .args(args)
        .current_dir(folder)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "git {args:?}: {error}");
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

/// Репозиторий с тремя коммитами в отдельных файлах.
fn project(folder: &Folder) -> String {
    let root = folder.at("r");
    std::fs::create_dir(&root).unwrap();
    git(&root, &["init", "-q"]);
    for text in ["один", "два", "три"] {
        std::fs::write(Path::new(&root).join("a.txt"), text).unwrap();
        git(&root, &["add", "-A"]);
        git(&root, &["commit", "-qm", text]);
    }
    root
}

#[test]
fn objects_are_found_after_git_repacks_them() {
    let folder = Folder::new("races_objects");
    let root = project(&folder);
    let mut repo = Repo::open(&root).unwrap();
    // Отдельные файлы стали pack.
    git(&root, &["repack", "-adq"]);
    let (_, head) = repo.refs.resolve("HEAD").unwrap();
    assert_eq!(repo.odb.read(&head).unwrap().kind, Kind::Commit);

    // Этот pack сменился другим: прежний прочитан только до оглавления.
    let mut repo = Repo::open(&root).unwrap();
    assert!(repo.odb.exists(&head));
    git(&root, &["commit", "-q", "--allow-empty", "-m", "четыре"]);
    git(&root, &["repack", "-adq"]);
    assert_eq!(repo.odb.info(&head).unwrap().0, Kind::Commit);
    assert_eq!(repo.odb.read(&head).unwrap().kind, Kind::Commit);

    // Новый коммит находится и по началу имени.
    let new = git(&root, &["rev-parse", "HEAD"]);
    let mut old = Repo::open(&root).unwrap();
    git(&root, &["commit", "-q", "--allow-empty", "-m", "пять"]);
    git(&root, &["repack", "-adq"]);
    let fresh = git(&root, &["rev-parse", "HEAD"]);
    assert_eq!(old.odb.with_prefix(&new[..12]).len(), 1);
    assert_eq!(old.odb.with_prefix(&fresh[..12]).len(), 1);
}

#[test]
fn refs_are_found_after_git_packs_them() {
    let folder = Folder::new("races_refs");
    let root = project(&folder);
    git(&root, &["branch", "side"]);
    let mut repo = Repo::open(&root).unwrap();
    // `packed-refs` прочитан, когда ссылок в нём ещё нет.
    assert!(repo.refs.resolve("refs/heads/none").is_none());
    git(&root, &["pack-refs", "--all"]);
    assert!(repo.refs.resolve("HEAD").is_some());
    let first = repo.refs.resolve("refs/heads/side").unwrap().1;

    git(&root, &["branch", "-f", "side", "HEAD~1"]);
    git(&root, &["pack-refs", "--all"]);
    let second = repo.refs.resolve("refs/heads/side").unwrap().1;
    assert_ne!(first, second);
}
