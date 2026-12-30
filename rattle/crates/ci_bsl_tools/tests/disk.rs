//! Модуль, которого нет в индексе или который там без текста, читается с диска — но
//! только обычный файл внутри репозитория.
#![cfg(unix)]

mod support;

use ci_bsl_tools::execute;
use ci_json::Json;
use ci_tools::Limits;
use std::fs;
use std::os::unix::fs::symlink;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use support::{Loader, Tables};

const CODE: &str = "Процедура П()\n\tТайна();\nКонецПроцедуры\n";
const BIG: &str = "CommonModules/Большой/Ext/Module.bsl";

struct Folder(PathBuf);

impl Folder {
    /// `repo` — репозиторий, рядом с ним чужие файлы.
    fn new(name: &str) -> Folder {
        let root = std::env::temp_dir().join(format!("ci_bsl_tools-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("repo/CommonModules/Большой/Ext")).unwrap();
        fs::create_dir_all(root.join("away")).unwrap();
        Folder(root)
    }

    fn full(&self, path: &str) -> String {
        self.0.join(path).to_str().unwrap().to_string()
    }

    fn write(&self, path: &str, text: &str) {
        fs::write(self.0.join(path), text).unwrap();
    }

    fn tables(&self, root: &str) -> Tables {
        let mut loader = Loader::default();
        let files = format!(r#"[[1,"{BIG}","bsl"]]"#);
        loader.rows("files", "id path language", &files);
        loader.rows("file_contents", "file_id oversize", "[[1,1]]");
        loader.finish(self.full(root).as_str())
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn ask(tables: &Tables, tool: &str, path: &str) -> Json {
    let args = Json::Object(vec![
        ("path".to_string(), Json::text(path)),
        ("line".to_string(), Json::Int(2)),
    ]);
    execute(&tables.repo(), tool, &args, &Limits::standard()).unwrap()
}

fn is_read(tables: &Tables, path: &str) -> bool {
    let sites = ask(tables, "query_call_sites", path);
    let context = ask(tables, "get_line_context", path);
    let is_read = sites.get("count").unwrap() == &Json::Int(1);
    assert_eq!(context.get("error").is_none(), is_read, "{path}");
    is_read
}

fn without_name(answer: Json, path: &str) -> String {
    answer.to_text().replace(&format!("«{path}»"), "")
}

/// Ответ на `path` не отличить от ответа на файл, которого нет.
fn check_unknown(tables: &Tables, path: &str) {
    for tool in ["query_call_sites", "get_line_context"] {
        let missing = "CommonModules/НетТакого/Ext/Module.bsl";
        assert_eq!(
            without_name(ask(tables, tool, path), path),
            without_name(ask(tables, tool, missing), missing),
            "{tool}: {path}"
        );
    }
}

#[test]
fn file_of_the_repository_is_read() {
    let folder = Folder::new("own");
    folder.write("repo/new.bsl", CODE);
    fs::create_dir_all(folder.0.join("repo/dir")).unwrap();
    symlink("../new.bsl", folder.0.join("repo/dir/link.bsl")).unwrap();
    symlink("repo", folder.0.join("alias")).unwrap();
    for root in ["repo", "alias"] {
        let tables = folder.tables(root);
        for path in ["new.bsl", "./new.bsl", "dir/link.bsl"] {
            assert!(is_read(&tables, path), "{root}: {path}");
        }
    }
}

#[test]
fn file_outside_the_repository_looks_missing() {
    let folder = Folder::new("away");
    folder.write("away/secret.bsl", CODE);
    folder.write("repo/new.bsl", CODE);
    symlink("../away/secret.bsl", folder.0.join("repo/file.bsl")).unwrap();
    symlink("../away", folder.0.join("repo/dir")).unwrap();
    let tables = folder.tables("repo");
    for path in [
        "../away/secret.bsl",
        "CommonModules/../../away/secret.bsl",
        "../repo/new.bsl",
        "file.bsl",
        "dir/secret.bsl",
        "",
        ".",
        "/dev/zero",
    ] {
        check_unknown(&tables, path);
    }
    check_unknown(&tables, folder.full("away/secret.bsl").as_str());
    check_unknown(&tables, folder.full("repo/new.bsl").as_str());
}

#[test]
fn only_regular_files_are_opened() {
    let folder = Folder::new("kinds");
    let tables = folder.tables("repo");
    symlink("/dev/zero", folder.0.join("repo/zero.bsl")).unwrap();
    let _socket = UnixListener::bind(folder.0.join("repo/socket.bsl")).unwrap();
    for path in ["zero.bsl", "socket.bsl", "CommonModules"] {
        check_unknown(&tables, path);
    }
}

/// Размер ограничен только у файла, которого нет в индексе: большой модуль из него
/// иначе остался бы без ответа.
#[test]
fn size_is_limited_for_unknown_files() {
    let folder = Folder::new("size");
    let tables = folder.tables("repo");
    let limit = 5 * 1024 * 1024;
    let mut text = String::from(CODE);
    text.push_str("//".repeat((limit - CODE.len()) / 2).as_str());
    folder.write("repo/fits.bsl", &text);
    assert!(is_read(&tables, "fits.bsl"));
    text.push_str("//");
    folder.write("repo/more.bsl", &text);
    check_unknown(&tables, "more.bsl");
    folder.write(&format!("repo/{BIG}"), &text);
    assert!(is_read(&tables, BIG));
}
