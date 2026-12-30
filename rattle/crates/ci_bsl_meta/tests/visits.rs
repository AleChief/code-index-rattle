//! Места, которых обход папки не видит, а разбор выгрузки читает.

mod support;

use ci_bsl_meta::files::{Place, Repo};
use support::Fixture;

fn names(repo: &Repo) -> Vec<String> {
    let mut names = Vec::new();
    for (path, _) in repo.visits() {
        names.push(path);
    }
    names
}

#[test]
fn only_places_beyond_the_walk_are_noted() {
    let fixture = Fixture::new("visits");
    fixture.write("Catalogs/А.xml", "<x/>");
    fixture.write("build/б.xml", "<x/>");
    fixture.write("Roles/вне/В.xml", "<xy/>");
    let link = format!("{}/Catalogs/ссылка", fixture.root);
    std::os::unix::fs::symlink("../Roles/вне", link).unwrap();
    let repo = fixture.repo();
    assert_eq!(repo.walk("", false), ["Catalogs/А.xml", "Roles/вне/В.xml"]);
    assert!(repo.read("Catalogs/А.xml").is_ok() && !repo.is_file("Catalogs/нет/Б.xml"));
    assert!(repo.list("Catalogs").is_ok() && repo.size("Roles/вне/В.xml") == Some(5));
    // Сама ссылка обходу видна.
    assert!(repo.is_dir("Catalogs/ссылка") && !repo.is_outside("Catalogs/ссылка"));
    assert!(repo.visits().is_empty());

    // Копия помнит то же.
    let copy = repo.clone();
    assert!(copy.read("build/б.xml").is_ok() && copy.is_dir("build"));
    assert!(copy.head("build/нет/Б.xml", 9).is_empty());
    assert!(copy.exists("Catalogs/ссылка/В.xml") && copy.list("Catalogs/ссылка/нет").is_err());
    let expected = [
        "Catalogs/ссылка/В.xml",
        "Catalogs/ссылка/нет",
        "build",
        "build/б.xml",
        "build/нет/Б.xml",
    ];
    assert_eq!(names(&repo), expected);
    let visits = repo.visits();
    assert!(matches!(visits[0].1, Place::File(5, _)));
    assert_eq!(visits[1].1, Place::Missing);
    assert!(matches!(visits[2].1, Place::Folder(_)));

    // Помнится то, что было при первом обращении.
    fixture.write("Roles/вне/В.xml", "<xyz/>");
    assert!(copy.read("Catalogs/ссылка/В.xml").is_ok());
    assert!(repo.visits() == visits && repo.look("Catalogs/ссылка/В.xml") != visits[0].1);
}

/// Чтение канала ждало бы вечно.
#[test]
fn a_pipe_is_not_read() {
    let fixture = Fixture::new("pipe");
    fixture.write(".code-index/x", "");
    fixture.write("build/x", "");
    for name in [".code-index/config.json", "build/Т.xml"] {
        let pipe = format!("{}/{name}", fixture.root);
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
    }
    let repo = fixture.repo();
    assert!(repo.is_excluded("build"));
    assert_eq!(repo.look("build/Т.xml"), Place::Missing);
}
