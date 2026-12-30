//! Данные 1С зависят и от мест, куда обход папки не заходит: от исключённых папок и ссылок.

mod common;

use ci_daemon::changes::index_file;
use ci_daemon::extra::Extra;
use ci_daemon::keeper::Keeper;
use ci_daemon::lock::acquire_index;
use ci_index::default_options;
use common::{age, folder, wait_old, write};

const LANGUAGE: Option<&str> = Some("bsl");
const CATALOG: &str = "src/Catalogs/А/А.mdo";
const ROOT: &str = r#"<mdclass:Configuration uuid="1"><name>К</name></mdclass:Configuration>"#;

fn catalog(kind: &str) -> String {
    format!(
        r#"<mdclass:Catalog xmlns:mdclass="http://g5.1c.ru/v8/dt/metadata/mdclass" uuid="А"><name>А</name><attributes uuid="1"><name>Р</name><type><types>{kind}</types></type></attributes></mdclass:Catalog>"#
    )
}

/// Проект EDT, папка справочников которого исключена.
fn project(name: &str) -> String {
    let root = folder(name);
    write(
        &root,
        ".code-index/config.json",
        r#"{"exclude_dirs":["Catalogs"]}"#,
    );
    write(&root, "src/Configuration/Configuration.mdo", ROOT);
    write(&root, CATALOG, &catalog("String"));
    age(&root, "src/Configuration/Configuration.mdo", 60);
    age(&root, CATALOG, 60);
    wait_old();
    root
}

fn start(root: &str) -> (Keeper, Extra) {
    let lock = acquire_index(root).unwrap();
    let mut keeper = Keeper::new(root, default_options(), Some(lock));
    keeper.start().unwrap();
    let index = keeper.index().unwrap();
    let extra = Extra::open(&index, root, LANGUAGE).unwrap();
    keeper.watch_extra(&extra, &index);
    (keeper, extra)
}

/// Обновляет данные, как это делают демон и сервер. `None` — прежние подошли.
fn renew(keeper: &mut Keeper, extra: &Extra) -> Option<Extra> {
    keeper.refresh().unwrap();
    let index = keeper.index().unwrap();
    let renewed = extra.refreshed(&index, LANGUAGE).unwrap();
    match &renewed {
        Some(extra) => keeper.watch_extra(extra, &index),
        None => keeper.confirm_extra(extra, &index),
    }
    renewed
}

#[test]
fn an_edit_in_an_excluded_folder_is_noticed_once() {
    let root = project("excluded");
    let (mut keeper, extra) = start(&root);
    assert!(keeper.check().unwrap().is_empty());
    write(&root, CATALOG, &catalog("Number"));
    let pending = keeper.check().unwrap();
    assert!(pending.is_extra && pending.files.is_empty());
    let extra = renew(&mut keeper, &extra).unwrap();
    assert!(keeper.check().unwrap().is_empty());
    // Новое время при том же содержимом: данные прежние, и больше о нём не напоминают.
    age(&root, CATALOG, 30);
    assert!(keeper.check().unwrap().is_extra);
    assert!(renew(&mut keeper, &extra).is_none());
    assert!(keeper.check().unwrap().is_empty());
    std::fs::remove_file(format!("{root}/{CATALOG}")).unwrap();
    assert!(keeper.check().unwrap().is_extra);
    renew(&mut keeper, &extra).unwrap();
    assert!(keeper.check().unwrap().is_empty());
}

/// Данные считались, пока файл менялся: их считают ещё раз, а не ждут следующей правки.
#[test]
fn data_mixed_from_two_states_is_counted_again() {
    let root = project("mixed");
    let lock = acquire_index(&root).unwrap();
    let mut keeper = Keeper::new(&root, default_options(), Some(lock));
    keeper.start().unwrap();
    let index = keeper.index().unwrap();
    // Файл новее индекса, по которому строятся данные.
    let source = "src/Configuration/Configuration.mdo";
    write(&root, source, &format!("{ROOT}\n"));
    let extra = Extra::open(&index, &root, LANGUAGE).unwrap();
    assert!(!extra.is_settled());
    write(&root, source, ROOT);
    age(&root, source, 60);
    keeper.watch_extra(&extra, &index);
    assert!(keeper.check().unwrap().is_extra);
    keeper.confirm_extra(&extra, &index);
    assert!(!keeper.check().unwrap().is_extra);
}

#[test]
fn a_folder_can_become_a_dump_and_stop_being_one() {
    let root = folder("becomes");
    write(&root, "notes.txt", "заметки");
    age(&root, "notes.txt", 60);
    let lock = acquire_index(&root).unwrap();
    let mut keeper = Keeper::new(&root, default_options(), Some(lock));
    keeper.start().unwrap();
    let index = keeper.index().unwrap();
    let extra = Extra::open(&index, &root, None).unwrap();
    assert!(!extra.is_used());
    assert!(extra.refreshed(&index, None).unwrap().is_none());
    write(&root, "Configuration.xml", "<MetaDataObject/>");
    keeper.check().unwrap();
    keeper.refresh().unwrap();
    let index = keeper.index().unwrap();
    let extra = extra.refreshed(&index, None).unwrap().unwrap();
    assert!(extra.is_used());
    std::fs::remove_file(format!("{root}/Configuration.xml")).unwrap();
    keeper.check().unwrap();
    keeper.refresh().unwrap();
    let index = keeper.index().unwrap();
    let extra = extra.refreshed(&index, None).unwrap().unwrap();
    assert!(!extra.is_used());
}

/// Файлы прежней версии программы: и индекс, и данные 1С строятся заново при первом запуске.
#[test]
fn files_of_another_version_are_built_again() {
    let root = project("versions");
    let (mut keeper, mut extra) = start(&root);
    let index = keeper.index().unwrap();
    extra.save(&index).unwrap();
    drop(index);
    drop(extra);
    keeper.finish().unwrap();
    let files = [index_file(&root), format!("{root}/.code-index/bsl.rattle")];
    for file in &files {
        // За подписью из восьми байтов лежит номер версии.
        let mut bytes = std::fs::read(file).unwrap();
        bytes[8] -= 1;
        std::fs::write(file, bytes).unwrap();
    }
    let lock = acquire_index(&root).unwrap();
    let mut keeper = Keeper::new(&root, default_options(), Some(lock));
    assert!(keeper.start().unwrap());
    let index = keeper.index().unwrap();
    let mut extra = Extra::open(&index, &root, LANGUAGE).unwrap();
    extra.save(&index).unwrap();
    drop(index);
    keeper.finish().unwrap();
    let lock = acquire_index(&root).unwrap();
    let mut keeper = Keeper::new(&root, default_options(), Some(lock));
    assert!(!keeper.start().unwrap());
}
