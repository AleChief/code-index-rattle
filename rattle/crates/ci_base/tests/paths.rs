//! Имена папок индексов вне репозиториев (`CODE_INDEX_DATA_DIR`, Р81).

use ci_base::paths::{folder_key, repo_file};

#[test]
fn folder_key_writes_slash_and_percent_as_codes() {
    assert_eq!(folder_key("/repos/erp"), "%2Frepos%2Ferp");
    assert_eq!(folder_key("/repos/erp/"), "%2Frepos%2Ferp");
    assert_eq!(folder_key("/a%2Fb"), "%2Fa%252Fb");
    assert_eq!(folder_key("/srv/Склад 1"), "%2Fsrv%2FСклад 1");
}

#[test]
fn folder_key_keeps_different_paths_apart() {
    // Без замены `%` эти два пути дали бы одно имя.
    let names = ["/a/b", "/a%2Fb", "/a%b", "/a%25b", "/a", "/a/", "/ab"];
    let keys: Vec<String> = names.iter().map(|name| folder_key(name)).collect();
    for (i, left) in keys.iter().enumerate() {
        for (j, right) in keys.iter().enumerate() {
            let same_path = names[i].trim_end_matches('/') == names[j].trim_end_matches('/');
            assert_eq!(left == right, same_path, "{} и {}", names[i], names[j]);
        }
    }
    // В имени нет `/`: это одна папка, а не путь.
    assert!(keys.iter().all(|key| !key.contains('/')));
}

#[test]
fn repo_file_stays_inside_the_repository() {
    assert_eq!(
        repo_file("/repos/erp/", "index.rattle"),
        "/repos/erp/.code-index/index.rattle"
    );
}
