//! О словах от модели, которые не прочитались, говорит журнал: один раз и с именем файла,
//! куда отложен прежний.

mod common;

use ci_daemon::extra::Extra;
use ci_daemon::log;
use common::{folder, write};
use std::fs;

#[test]
fn the_journal_names_the_kept_file() {
    let root = folder("unread-words");
    let module = "Процедура Начать() Экспорт\nКонецПроцедуры\n";
    write(&root, "CommonModules/Общий/Ext/Module.bsl", module);
    write(&root, ".code-index/journal.log", "");
    let journal = format!("{root}/.code-index/journal.log");
    let file = format!("{root}/.code-index/bsl.rattle");
    log::start(Some(&journal), "info").unwrap();
    let index = ci_index::build_index(&root, &ci_index::default_options()).unwrap();
    let open = || Extra::open(&index, &root, Some("bsl")).unwrap();

    open().save(&index).unwrap();
    assert_eq!(fs::read_to_string(&journal).unwrap(), "");
    fs::write(&file, b"x").unwrap();
    let mut extra = open();
    extra.save(&index).unwrap();
    extra.save(&index).unwrap();
    open().save(&index).unwrap();
    let told = fs::read_to_string(&journal).unwrap();
    assert_eq!(told.lines().count(), 1, "{told}");
    let kept = format!("{file}.unread-1");
    assert!(told.contains(&kept), "{told}");
    assert_eq!(fs::read(&kept).unwrap(), b"x");
}
