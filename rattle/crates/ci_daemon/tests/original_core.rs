//! Поведение, которое проверяют собственные тесты оригинала (`watcher.rs`, `worker.rs`).

mod common;

use ci_daemon::keeper::Keeper;
use ci_daemon::lock::acquire_index;
use ci_index::default_options;
use common::{age, folder, write};
use std::os::unix::fs::PermissionsExt;

#[test]
fn a_new_file_is_read_as_soon_as_it_becomes_readable() {
    let root = folder("becomes-readable");
    write(&root, "a.py", "def one():\n    pass\n");
    let lock = acquire_index(&root).unwrap();
    let mut keeper = Keeper::new(&root, default_options(), Some(lock));
    keeper.start().unwrap();

    write(&root, "closed.py", "def two():\n    pass\n");
    // Время у файла давнее: права его не меняют, и сверка не должна на него полагаться.
    age(&root, "closed.py", 60);
    let closed = format!("{root}/closed.py");
    let mode = |bits| {
        std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(bits)).unwrap();
    };
    mode(0);
    if std::fs::read(&closed).is_ok() {
        common::skipped(
            "a_new_file_is_read_as_soon_as_it_becomes_readable",
            "запущено от root, права файлов не действуют",
        );
        return;
    }
    assert!(!keeper.check().unwrap().is_empty());
    keeper.refresh().unwrap();
    assert_eq!(keeper.problems().len(), 1);
    // Непрочитанное — ошибка, а не файл, который индексировать не нужно.
    assert_eq!(keeper.skipped(), 0);

    mode(0o644);
    assert!(!keeper.check().unwrap().is_empty());
    keeper.refresh().unwrap();
    assert!(keeper.index().unwrap().file("closed.py").is_some());
    keeper.finish().unwrap();
}
