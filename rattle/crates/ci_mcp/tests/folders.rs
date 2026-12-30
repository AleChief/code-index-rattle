//! Состояние папки под демоном: что бы ни случилось с её настройками и файлами, оно обязано
//! прийти к правде само.

mod common;

use common::text;
use common::web::{Client, Home, wait};

const CONFIG: &str = "[daemon]\nhttp_port = 0\n[mcp]\ndedup_enabled = false";

fn exists(path: &str) -> bool {
    std::fs::metadata(path).is_ok()
}

fn function(name: &str) -> String {
    format!("def {name}():\n    pass\n")
}

/// Папка `r` с двумя функциями под демоном и сервер к ней.
fn start(name: &str) -> (Home, usize, Client, String) {
    let mut home = Home::new(name);
    let files = [
        ("a.py", function("first")),
        ("vendored/b.py", function("second")),
    ];
    let files = [
        (files[0].0, files[0].1.as_str()),
        (files[1].0, files[1].1.as_str()),
    ];
    let dir = home.repo("r", &files);
    home.configure(CONFIG, &["r"]);
    let daemon = home.start_daemon();
    let port = home.start_serve(&[]);
    (home, daemon, Client::connect(port), dir)
}

/// Сколько функций с таким именем; `None` — вместо ответа отказ.
fn count(client: &Client, name: &str) -> Option<usize> {
    let arguments = format!(r#"{{"repo":"r","name":"{name}"}}"#);
    let answer = client.call("get_function", &arguments);
    Some(answer.get("result")?.as_array()?.len())
}

fn wait_count(client: &Client, name: &str, expected: usize) {
    wait(&format!("{name}: {expected}"), || {
        if count(client, name) == Some(expected) {
            Some(())
        } else {
            None
        }
    });
}

fn status(home: &Home) -> String {
    home.statuses().unwrap()[0].1.clone()
}

/// Демон готовит папку заново. Сервер в это время уже отвечает по своему индексу, поэтому
/// ответ с новыми данными о готовности демона не говорит.
fn wait_ready(home: &Home) {
    wait("демон снова готов", || {
        if status(home) == "ready" {
            Some(())
        } else {
            None
        }
    });
}

fn reload(home: &Home) -> String {
    let output = home.run(&["daemon", "reload"]);
    format!("{}{}", text(&output.stdout), text(&output.stderr))
}

fn write_config(dir: &str, content: &str) {
    std::fs::write(format!("{dir}/.code-index/config.json"), content).unwrap();
}

#[test]
fn a_reload_never_leaves_the_folder_waiting() {
    let (home, _, client, dir) = start("reload-state");
    let exclude = r#"{"exclude_dirs":["vendored"]}"#;
    // Демон применил настройки раньше, чем его об этом попросили.
    write_config(&dir, exclude);
    wait_count(&client, "second", 0);
    assert!(reload(&home).contains(&dir));
    assert_eq!(status(&home), "ready");
    assert_eq!(count(&client, "first"), Some(1));
    // Наоборот: сразу после правки. Ответ `reload` относится уже к новым настройкам.
    write_config(&dir, "{}");
    reload(&home);
    reload(&home);
    wait_count(&client, "second", 1);
    assert_eq!(status(&home), "ready");
    // Настройки сменились и вернулись раньше, чем их увидели.
    for _ in 0..5 {
        write_config(&dir, exclude);
        reload(&home);
        write_config(&dir, "{}");
        reload(&home);
    }
    write_config(&dir, exclude);
    write_config(&dir, "{}");
    reload(&home);
    wait_count(&client, "second", 1);
    assert_eq!(status(&home), "ready");
    // Любая правка `daemon.toml` тоже перечитывает настройки проекта.
    write_config(&dir, exclude);
    wait_count(&client, "second", 0);
    home.configure(&format!("# правка\n{CONFIG}"), &["r"]);
    std::thread::sleep(std::time::Duration::from_millis(1500));
    assert_eq!(status(&home), "ready");
    assert_eq!(count(&client, "second"), Some(0));
}

#[test]
fn a_broken_project_config_leaves_the_old_settings_in_force() {
    let (home, _, client, dir) = start("broken-config");
    write_config(&dir, r#"{"exclude_dirs":["vendored"]}"#);
    wait_count(&client, "second", 0);
    reload(&home);
    write_config(&dir, r#"{"exclude_dirs":["#);
    assert!(reload(&home).contains("действуют прежние настройки"));
    std::fs::write(format!("{dir}/c.py"), function("third")).unwrap();
    wait_count(&client, "third", 1);
    assert_eq!(count(&client, "second"), Some(0));
    assert_eq!(status(&home), "ready");
    write_config(&dir, "{}");
    wait_count(&client, "second", 1);
}

#[test]
fn a_deleted_repository_stays_deleted() {
    let (home, _, client, dir) = start("deleted");
    // Правка оставляет индекс, который ещё предстоит записать целиком.
    std::fs::write(format!("{dir}/a.py"), function("edited")).unwrap();
    wait_count(&client, "edited", 1);
    std::fs::remove_dir_all(&dir).unwrap();
    wait("папки нет", || {
        if status(&home) == "error" {
            Some(())
        } else {
            None
        }
    });
    // На её месте появилась другая: чужого индекса в ней быть не должно.
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(format!("{dir}/z.py"), function("foreign")).unwrap();
    wait_count(&client, "foreign", 1);
    assert_eq!(count(&client, "edited"), Some(0));
    wait_ready(&home);
    assert_eq!(count(&client, "edited"), Some(0));
    std::fs::write(format!("{dir}/z.py"), function("latest")).unwrap();
    wait_count(&client, "latest", 1);
    std::fs::remove_dir_all(&dir).unwrap();
    home.configure(CONFIG, &[]);
    wait("папка убрана", || {
        if home.statuses()?.is_empty() {
            Some(())
        } else {
            None
        }
    });
    std::thread::sleep(std::time::Duration::from_millis(300));
    home.run(&["daemon", "stop"]);
    assert!(!exists(&dir));
}

/// Так делают `git clean -fdx` и тот, кто хочет построить индекс заново.
#[test]
fn a_deleted_index_folder_is_built_again() {
    let (home, _, client, dir) = start("cleaned");
    std::fs::remove_dir_all(format!("{dir}/.code-index")).unwrap();
    std::fs::write(format!("{dir}/a.py"), function("edited")).unwrap();
    wait_count(&client, "edited", 1);
    assert_eq!(count(&client, "second"), Some(1));
    wait_ready(&home);
    assert!(exists(&format!("{dir}/.code-index/index.rattle")));
}

#[test]
fn an_unsaved_index_is_an_error_until_it_is_saved() {
    let (home, _, client, dir) = start("unsaved");
    let file = format!("{dir}/.code-index/index.rattle");
    // Поверх непустой папки индекс не переименовать: запись не удаётся, как и при полном диске.
    for path in [file.clone(), format!("{file}.changes")] {
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir_all(format!("{path}/x")).unwrap();
    }
    std::fs::write(format!("{dir}/a.py"), function("edited")).unwrap();
    wait(
        "демон говорит, что индекс не записан",
        || {
            let answer = client.call("get_function", r#"{"repo":"r","name":"first"}"#);
            let answer = answer.to_text();
            if answer.contains("не сохран") {
                Some(())
            } else {
                None
            }
        },
    );
    assert_eq!(status(&home), "error");
    for path in [file.clone(), format!("{file}.changes")] {
        std::fs::remove_dir_all(&path).unwrap();
    }
    wait_count(&client, "edited", 1);
    assert_eq!(count(&client, "first"), Some(0));
    assert_eq!(status(&home), "ready");
    // Удалённый или урезанный файл демон записывает заново.
    std::fs::remove_file(&file).unwrap();
    wait_count(&client, "edited", 1);
    let opened = std::fs::File::options().write(true).open(&file).unwrap();
    opened.set_len(100).unwrap();
    wait_count(&client, "edited", 1);
    wait(
        "урезанный файл записан заново",
        || {
            if std::fs::metadata(&file).ok()?.len() > 100 {
                Some(())
            } else {
                None
            }
        },
    );
    assert_eq!(status(&home), "ready");
}

#[test]
fn the_index_command_fails_when_nothing_is_saved() {
    let dir = common::folder("index-unsaved");
    std::fs::create_dir_all(format!("{dir}/.code-index/index.rattle/x")).unwrap();
    let output = common::run(&["index", &dir]);
    assert_eq!(output.status.code(), Some(1));
    let message = text(&output.stderr);
    assert!(message.contains("не сохран"), "{message}");
}

#[test]
fn late_commands_do_not_delay_the_stop() {
    let (mut home, daemon, _, _) = start("stops");
    let mut stops = Vec::new();
    for _ in 0..3 {
        stops.push(home.start(&["daemon", "stop"]));
    }
    let started = std::time::Instant::now();
    for number in stops {
        wait("команда ответила", || {
            home.has_exited(number)
        });
    }
    let code = wait("демон остановился", || {
        home.has_exited(daemon)
    });
    assert_eq!(code, 0);
    assert!(started.elapsed() < std::time::Duration::from_secs(4));
}

fn catalog(kind: &str) -> String {
    format!(
        r#"<mdclass:Catalog xmlns:mdclass="http://g5.1c.ru/v8/dt/metadata/mdclass" uuid="А"><name>А</name><attributes uuid="1"><name>Р</name><type><types>{kind}</types></type></attributes></mdclass:Catalog>"#
    )
}

fn schema(name: &str) -> String {
    format!(
        r#"<DataCompositionSchema xmlns:xsi="x"><dataSet xsi:type="DataSetQuery"><name>{name}</name><query>ВЫБРАТЬ 1</query></dataSet></DataCompositionSchema>"#
    )
}

/// Ждёт, пока в ответе инструмента не появится слово.
fn wait_word(client: &Client, tool: &str, arguments: &str, word: &str) {
    wait(word, || {
        if client.call(tool, arguments).to_text().contains(word) {
            Some(())
        } else {
            None
        }
    });
}

/// В исключённую папку и по ссылке обход не заходит, а данные 1С берутся и оттуда.
#[test]
fn edits_outside_the_walk_reach_the_answers() {
    let mut home = Home::new("outside");
    let configuration = r#"<mdclass:Configuration uuid="1"><name>К</name></mdclass:Configuration>"#;
    let edt = home.repo(
        "e",
        &[
            (
                ".code-index/config.json",
                r#"{"exclude_dirs":["Catalogs"]}"#,
            ),
            ("src/Configuration/Configuration.mdo", configuration),
            ("src/Catalogs/А/А.mdo", &catalog("String")),
        ],
    );
    let configuration = "<MetaDataObject><Configuration uuid=\"1\"><Properties><Name>К</Name></Properties><ChildObjects><CommonTemplate>М</CommonTemplate></ChildObjects></Configuration></MetaDataObject>";
    let dump = home.repo("c", &[("Configuration.xml", configuration)]);
    let target = home.repo("templates", &[("М/Ext/Template.xml", &schema("Первый"))]);
    std::os::unix::fs::symlink(&target, format!("{dump}/CommonTemplates")).unwrap();
    home.configure(CONFIG, &["e=bsl", "c=bsl"]);
    home.start_daemon();
    let client = Client::connect(home.start_serve(&[]));
    let object = r#"{"repo":"e","full_name":"Catalog.А"}"#;
    let template = r#"{"repo":"c","full_name":"CommonTemplate.М"}"#;
    wait_word(&client, "get_object_structure", object, "Строка");
    wait_word(&client, "get_dcs_schema", template, "Первый");
    // Недавно записанное сверяется и без повода: сомнения должны пройти.
    std::thread::sleep(std::time::Duration::from_secs(4));
    std::fs::write(format!("{edt}/src/Catalogs/А/А.mdo"), catalog("Number")).unwrap();
    wait_word(&client, "get_object_structure", object, "Число");
    let file = format!("{target}/М/Ext/Template.xml");
    std::fs::write(file, schema("Второй")).unwrap();
    wait_word(&client, "get_dcs_schema", template, "Второй");
}

/// Чтение канала ждёт того, кто в него напишет, то есть вечно.
#[test]
fn a_pipe_instead_of_the_project_config_does_not_stop_the_folder() {
    let (home, _, client, dir) = start("pipe-config");
    let file = format!("{dir}/.code-index/config.json");
    let made = std::process::Command::new("mkfifo").arg(&file).status();
    assert!(made.unwrap().success());
    std::fs::write(format!("{dir}/c.py"), function("third")).unwrap();
    wait_count(&client, "third", 1);
    assert!(reload(&home).contains("действуют прежние настройки"));
    assert_eq!(status(&home), "ready");
    std::fs::remove_file(&file).unwrap();
    write_config(&dir, r#"{"exclude_dirs":["vendored"]}"#);
    wait_count(&client, "second", 0);
    assert_eq!(status(&home), "ready");
}
