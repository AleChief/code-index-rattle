//! Писатель и читатель индекса: что доходит до диска и как это видит другой процесс.

mod common;

use ci_base::index::Index;
use ci_daemon::changes::{changes_file, index_file, load, stamp};
use ci_daemon::follower::Follower;
use ci_daemon::keeper::Keeper;
use ci_daemon::lock::acquire_index;
use ci_index::default_options;
use common::{age, date, folder, wait_old, write};

fn writer(root: &str) -> Keeper {
    Keeper::new(root, default_options(), Some(acquire_index(root).unwrap()))
}

fn paths(index: &Index) -> Vec<&str> {
    index.files.iter().map(|file| file.path.as_str()).collect()
}

fn functions(index: &Index) -> Vec<String> {
    let mut out = Vec::new();
    for file in 0..index.files.len() {
        for function in &index.rows(file).functions {
            out.push(function.name.clone());
        }
    }
    out.sort();
    out
}

/// Сверка, обновление и запись, как это делает поток папки.
fn sync(keeper: &mut Keeper) -> usize {
    let pending = keeper.check().unwrap();
    if !pending.is_empty() {
        keeper.refresh().unwrap();
        keeper.publish();
    }
    pending.files.len()
}

fn python(name: &str) -> String {
    format!("def {name}():\n    pass\n")
}

#[test]
fn changes_reach_a_reader_without_rewriting_the_index() {
    let root = folder("changes");
    for (path, name) in [("a.py", "one"), ("b.py", "two"), ("dir/c.py", "three")] {
        write(&root, path, &python(name));
        age(&root, path, 60);
    }
    let mut keeper = writer(&root);
    assert!(keeper.start().unwrap());
    let index_stamp = stamp(&index_file(&root));
    let mut follower = Follower::new(&root);
    let (index, is_changed) = follower.follow().unwrap();
    assert!(is_changed);
    assert_eq!(paths(&index), ["a.py", "b.py", "dir/c.py"]);
    drop(index);
    assert_eq!(sync(&mut keeper), 0);
    assert!(!follower.follow().unwrap().1);

    // Правка, новый файл, удаление, переименование — по одному и вместе.
    write(&root, "a.py", &python("uno"));
    assert_eq!(sync(&mut keeper), 1);
    let (index, is_changed) = follower.follow().unwrap();
    assert!(is_changed);
    assert_eq!(functions(&index), ["three", "two", "uno"]);
    drop(index);

    write(&root, "d.py", &python("four"));
    std::fs::remove_file(format!("{root}/b.py")).unwrap();
    std::fs::rename(format!("{root}/dir/c.py"), format!("{root}/dir/z.py")).unwrap();
    assert_eq!(sync(&mut keeper), 4);
    let (index, _) = follower.follow().unwrap();
    assert_eq!(paths(&index), ["a.py", "d.py", "dir/z.py"]);
    assert_eq!(functions(&index), ["four", "three", "uno"]);
    assert_eq!(stamp(&index_file(&root)), index_stamp);

    // Новый читатель видит то же, что и давний.
    let fresh = load(&root).unwrap();
    assert_eq!(fresh.index.files, index.files);
    let changes = fresh.index.changes(Vec::new(), &[]).unwrap();
    let files: Vec<&str> = changes.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(files, ["a.py", "d.py", "dir/z.py"]);
    assert_eq!(changes.removed, ["b.py", "dir/c.py"]);
    keeper.finish().unwrap();
}

#[test]
fn a_full_save_does_not_make_an_up_to_date_reader_reread() {
    let root = folder("rebase");
    write(&root, "a.py", &python("one"));
    let mut keeper = writer(&root);
    keeper.start().unwrap();
    let mut follower = Follower::new(&root);
    follower.follow().unwrap();
    let mut late = Follower::new(&root);
    late.follow().unwrap();
    write(&root, "b.py", &python("two"));
    sync(&mut keeper);
    follower.follow().unwrap();
    let before = stamp(&index_file(&root));
    assert!(keeper.has_changes_file());
    keeper.flush().unwrap();
    assert!(!keeper.has_changes_file());
    assert_ne!(stamp(&index_file(&root)), before);
    // Содержимое прежнее, и читатель об этом знает.
    assert!(!follower.follow().unwrap().1);
    // Отставший читатель перечитывает индекс.
    let (index, is_changed) = late.follow().unwrap();
    assert!(is_changed);
    assert_eq!(functions(&index), ["one", "two"]);
    // Дальше оба идут по файлу изменений, в том числе через шаг.
    write(&root, "c.py", &python("three"));
    sync(&mut keeper);
    for reader in [&mut follower, &mut late] {
        let (index, _) = reader.follow().unwrap();
        assert_eq!(functions(&index), ["one", "three", "two"]);
    }
    keeper.finish().unwrap();
}

#[test]
fn an_interrupted_writer_loses_nothing() {
    let root = folder("crash");
    write(&root, "a.py", &python("one"));
    age(&root, "a.py", 60);
    let mut keeper = writer(&root);
    keeper.start().unwrap();
    write(&root, "b.py", &python("two"));
    age(&root, "b.py", 50);
    sync(&mut keeper);
    // Процесс убит: ни `flush`, ни `release`.
    drop(keeper);
    let mut keeper = writer(&root);
    assert!(!keeper.start().unwrap());
    let index = keeper.index().unwrap();
    assert_eq!(functions(&index), ["one", "two"]);
    drop(index);
    write(&root, "a.py", &python("uno"));
    sync(&mut keeper);
    let mut follower = Follower::new(&root);
    let (index, _) = follower.follow().unwrap();
    assert_eq!(functions(&index), ["two", "uno"]);
    keeper.finish().unwrap();
}

#[test]
fn a_foreign_changes_file_is_ignored_and_a_broken_one_is_an_error() {
    let root = folder("broken");
    write(&root, "a.py", &python("one"));
    let mut keeper = writer(&root);
    keeper.start().unwrap();
    write(&root, "b.py", &python("two"));
    sync(&mut keeper);
    let changes = std::fs::read(changes_file(&root)).unwrap();
    keeper.finish().unwrap();
    // Файл изменений от прежнего индекса.
    std::fs::write(changes_file(&root), &changes).unwrap();
    assert_eq!(functions(&load(&root).unwrap().index), ["one", "two"]);
    for damage in [&changes[..changes.len() / 2], b"", b"x"] {
        std::fs::write(changes_file(&root), damage).unwrap();
        // Без изменений ответ был бы по старому индексу, а не верным.
        assert!(load(&root).is_err());
        assert!(Follower::new(&root).follow().is_err());
    }
    let mut keeper = writer(&root);
    keeper.start().unwrap();
    write(&root, "c.py", &python("three"));
    sync(&mut keeper);
    assert_eq!(
        functions(&load(&root).unwrap().index),
        ["one", "three", "two"]
    );
    keeper.finish().unwrap();
}

#[test]
fn a_broken_index_is_rebuilt() {
    let root = folder("rebuild");
    write(&root, "a.py", &python("one"));
    std::fs::create_dir_all(format!("{root}/.code-index")).unwrap();
    std::fs::write(index_file(&root), "не индекс").unwrap();
    let mut keeper = writer(&root);
    assert!(keeper.start().unwrap());
    assert_eq!(functions(&load(&root).unwrap().index), ["one"]);
    keeper.finish().unwrap();
}

/// Испорченная страница видна не при открытии, а когда до неё доходит чтение.
#[test]
fn a_damaged_page_is_reported_and_repaired() {
    let root = folder("page");
    write(
        &root,
        "a.py",
        &format!("# {}\n{}", "x".repeat(40_000), python("one")),
    );
    let mut keeper = writer(&root);
    keeper.start().unwrap();
    keeper.finish().unwrap();
    let mut follower = Follower::new(&root);
    let (old, _) = follower.follow().unwrap();
    let mut bytes = std::fs::read(index_file(&root)).unwrap();
    bytes[9000] ^= 1;
    // Файл подменяется, а не правится на месте: прежний читатель держит свой.
    let other = format!("{root}/damaged");
    std::fs::write(&other, &bytes).unwrap();
    std::fs::rename(&other, index_file(&root)).unwrap();
    let mut bad = Follower::new(&root);
    let (index, _) = bad.follow().unwrap();
    assert_eq!(index.text(0).as_str(), "");
    assert!(index.problem().is_some());
    assert!(old.text(0).len() > 40_000);
    assert_eq!(old.problem(), None);
    let mut keeper = writer(&root);
    assert!(keeper.start().unwrap(), "писатель строит индекс заново");
    let (index, _) = bad.follow().unwrap();
    assert!(index.text(0).len() > 40_000);
    assert_eq!(index.problem(), None);
    keeper.finish().unwrap();
}

/// Повторное чтение недавнего файла не должно переписывать индекс и будить читателей.
#[test]
fn a_confirmed_file_does_not_touch_the_disk() {
    let root = folder("confirm");
    write(&root, "a.py", &python("one"));
    let mut keeper = writer(&root);
    keeper.start().unwrap();
    let before = (stamp(&index_file(&root)), stamp(&changes_file(&root)));
    assert_eq!(keeper.check().unwrap().doubtful, 1);
    keeper.refresh().unwrap();
    keeper.publish();
    assert_eq!(
        before,
        (stamp(&index_file(&root)), stamp(&changes_file(&root)))
    );
    assert!(!keeper.has_changes_file());
    keeper.finish().unwrap();
}

#[test]
fn a_resting_writer_reads_its_index_back() {
    let root = folder("rest");
    write(&root, "a.py", &python("one"));
    age(&root, "a.py", 60);
    let mut keeper = writer(&root);
    keeper.start().unwrap();
    write(&root, "b.py", &python("two"));
    age(&root, "b.py", 50);
    sync(&mut keeper);
    wait_old();
    sync(&mut keeper);
    keeper.rest();
    assert!(!keeper.is_loaded());
    assert_eq!(sync(&mut keeper), 0);
    assert!(!keeper.is_loaded());
    write(&root, "c.py", &python("three"));
    assert_eq!(sync(&mut keeper), 1);
    assert_eq!(
        functions(&load(&root).unwrap().index),
        ["one", "three", "two"]
    );
    keeper.finish().unwrap();
}

#[test]
fn an_edit_that_keeps_size_and_time_is_still_noticed() {
    let root = folder("racy");
    write(&root, "a.py", &python("one"));
    let mut keeper = writer(&root);
    keeper.start().unwrap();
    // Та же длина в ту же секунду: заметить можно только перечитав недавний файл.
    write(&root, "a.py", &python("uno"));
    let pending = keeper.check().unwrap();
    assert!(!pending.is_empty());
    keeper.refresh().unwrap();
    assert_eq!(functions(&keeper.index().unwrap()), ["uno"]);
    keeper.finish().unwrap();
}

#[test]
fn binary_files_do_not_look_new_forever() {
    let root = folder("binary");
    write(&root, "a.py", &python("one"));
    write(&root, "data.txt", "x\0y");
    age(&root, "a.py", 60);
    age(&root, "data.txt", 60);
    wait_old();
    let mut keeper = writer(&root);
    keeper.start().unwrap();
    assert!(keeper.check().unwrap().is_empty());
    // Двоичный файл стал текстом.
    write(&root, "data.txt", "text");
    assert_eq!(sync(&mut keeper), 1);
    assert_eq!(paths(&keeper.index().unwrap()), ["a.py", "data.txt"]);
    keeper.finish().unwrap();
}

/// Время файла впереди часов: сомнение не пройдёт само, но покою папки оно не мешает.
#[test]
fn a_file_from_the_future_does_not_keep_the_folder_busy() {
    let root = folder("future");
    let future = |path: &str| {
        let file = std::fs::File::options()
            .write(true)
            .open(format!("{root}/{path}"))
            .unwrap();
        let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(4_000_000_000);
        file.set_modified(time).unwrap();
    };
    write(&root, "a.py", &python("one"));
    write(&root, "data.txt", "x\0y");
    future("a.py");
    future("data.txt");
    wait_old();
    let mut keeper = writer(&root);
    keeper.start().unwrap();
    assert!(keeper.check().unwrap().is_empty());
    // Правка, которая не меняет ни размера, ни времени.
    write(&root, "a.py", &python("uno"));
    future("a.py");
    assert_eq!(sync(&mut keeper), 1);
    assert_eq!(functions(&keeper.index().unwrap()), ["uno"]);
    assert!(keeper.check().unwrap().is_empty());
    write(&root, "data.txt", "x y");
    future("data.txt");
    assert_eq!(sync(&mut keeper), 1);
    assert_eq!(paths(&keeper.index().unwrap()), ["a.py", "data.txt"]);
    assert!(keeper.check().unwrap().is_empty());
    keeper.finish().unwrap();
}

/// Права на файл меняются, не трогая ни его размера, ни времени.
///
/// Администратор читает всё, поэтому под ним проверять нечего.
#[test]
fn a_file_that_becomes_readable_is_indexed() {
    use std::os::unix::fs::PermissionsExt;
    let root = folder("rights");
    let allow = |path: &str, mode: u32| {
        let rights = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(format!("{root}/{path}"), rights).unwrap();
    };
    for (path, name) in [("a.py", "one"), ("b.py", "two")] {
        write(&root, path, &python(name));
        age(&root, path, 3600);
    }
    allow("b.py", 0);
    if std::fs::read(format!("{root}/b.py")).is_ok() {
        common::skipped(
            "a_file_that_becomes_readable_is_indexed",
            "запущено от root, права файлов не действуют",
        );
        return;
    }
    let mut keeper = writer(&root);
    keeper.start().unwrap();
    assert_eq!(keeper.problems().len(), 1);
    assert_eq!(keeper.skipped(), 0);
    // Пока файл закрыт, папка спокойна.
    assert_eq!(sync(&mut keeper), 0);
    assert_eq!(paths(&keeper.index().unwrap()), ["a.py"]);
    allow("b.py", 0o644);
    assert_eq!(sync(&mut keeper), 1);
    assert_eq!(paths(&keeper.index().unwrap()), ["a.py", "b.py"]);
    assert_eq!(keeper.problems(), []);
    // Известный файл изменился и закрылся: в индексе остаётся прежний, пока не откроют.
    write(&root, "b.py", &python("other"));
    allow("b.py", 0);
    assert_eq!(sync(&mut keeper), 1);
    assert_eq!(sync(&mut keeper), 0);
    assert_eq!(functions(&keeper.index().unwrap()), ["one", "two"]);
    allow("b.py", 0o644);
    assert_eq!(sync(&mut keeper), 1);
    assert_eq!(functions(&keeper.index().unwrap()), ["one", "other"]);
    keeper.finish().unwrap();
}

/// Об удалённом файле серверам говорят, только когда индекс обновлён.
#[test]
fn a_removed_file_is_not_present() {
    let root = folder("present");
    write(&root, "a.py", &python("one"));
    write(&root, "b.py", &python("two"));
    age(&root, "b.py", 60);
    let mut keeper = writer(&root);
    keeper.start().unwrap();
    std::fs::remove_file(format!("{root}/a.py")).unwrap();
    write(&root, "c.py", &python("three"));
    let pending = keeper.check().unwrap();
    let touched: Vec<&str> = pending.files.iter().map(|file| file.0.as_str()).collect();
    assert_eq!(touched, ["a.py", "c.py"]);
    let present = pending.present();
    assert_eq!(present.len(), 1);
    assert_eq!(present[0].0, "c.py");
    keeper.finish().unwrap();
}

/// Обычная форма, у которой не разобран модуль, в индекс не попадает, но в данных 1С она есть. Когда её
/// папку удаляют, данные нужно пересчитать, а ни одного изменённого файла в индексе нет.
#[test]
fn a_removed_file_outside_the_index_is_noticed() {
    let root = folder("outside");
    write(&root, "a.py", &python("one"));
    write(&root, "Catalogs/Т/Forms/Ф/Ext/Form.bin", "");
    let form = format!("{root}/Catalogs/Т/Forms/Ф/Ext/Form.bin");
    std::fs::write(form.as_str(), [0u8, 1, 2, 0xff]).unwrap();
    age(&root, "a.py", 3600);
    age(&root, "Catalogs/Т/Forms/Ф/Ext/Form.bin", 3600);
    let mut keeper = writer(&root);
    keeper.start().unwrap();
    assert_eq!(paths(&keeper.index().unwrap()), ["a.py"]);
    assert_eq!(keeper.skipped(), 1);
    assert!(!keeper.check().unwrap().is_extra);
    std::fs::remove_dir_all(format!("{root}/Catalogs/Т/Forms/Ф/Ext")).unwrap();
    let pending = keeper.check().unwrap();
    assert!(pending.is_extra && pending.files.is_empty());
    keeper.refresh().unwrap();
    assert!(!keeper.check().unwrap().is_extra);
    assert_eq!(keeper.skipped(), 0);
    keeper.finish().unwrap();
}

#[test]
fn a_changed_project_configuration_is_applied() {
    let root = folder("config");
    write(&root, "a.py", &python("one"));
    write(&root, "vendored/b.py", &python("two"));
    let mut keeper = writer(&root);
    keeper.start().unwrap();
    let config = ".code-index/config.json";
    write(&root, config, r#"{"exclude_dirs": ["vendored"]}"#);
    let pending = keeper.check().unwrap();
    assert!(pending.is_forced);
    sync(&mut keeper);
    assert_eq!(paths(&keeper.index().unwrap()), ["a.py"]);
    // Испорченная настройка не применяется, а правки по прежней идут дальше.
    for broken in [r#"{"exclude_dirs": "#, "", r#"{"exclude_dirs": 1}"#] {
        write(&root, config, broken);
        assert!(!keeper.check().unwrap().is_forced);
        write(&root, "a.py", &python("changed"));
        write(
            &root,
            "vendored/b.py",
            &python(&format!("n{}", broken.len())),
        );
        assert_eq!(sync(&mut keeper), 1, "{broken}");
        assert_eq!(functions(&load(&root).unwrap().index), ["changed"]);
        write(&root, "a.py", &python("one"));
        sync(&mut keeper);
    }
    // А запуститься с ней нельзя: прежних настроек никто не помнит.
    drop(keeper);
    let mut keeper = writer(&root);
    let error = keeper.start().unwrap_err();
    assert!(error.starts_with("Загрузка IndexConfig: "), "{error}");
    std::fs::remove_file(format!("{root}/{config}")).unwrap();
    keeper.start().unwrap();
    sync(&mut keeper);
    assert_eq!(paths(&keeper.index().unwrap()), ["a.py", "vendored/b.py"]);
    keeper.finish().unwrap();
}

/// Счёт, который печатает команда `index`.
#[test]
fn every_pass_counts_what_it_did() {
    let root = folder("counts");
    for name in ["a.py", "b.py", "c.py"] {
        write(&root, name, &python("one"));
    }
    write(&root, "data.txt", "x\0y");
    let count = |keeper: &Keeper| {
        let stats = keeper.stats();
        (stats.added, stats.changed, stats.removed, stats.unchanged)
    };
    let mut keeper = writer(&root);
    keeper.start().unwrap();
    assert_eq!(count(&keeper), (3, 0, 0, 0));
    assert_eq!(keeper.skipped(), 1);
    assert_eq!(keeper.problems(), []);

    write(&root, "a.py", &python("other"));
    write(&root, "d.py", &python("four"));
    std::fs::remove_file(format!("{root}/b.py")).unwrap();
    keeper.refresh().unwrap();
    assert_eq!(count(&keeper), (1, 1, 1, 1));
    keeper.refresh().unwrap();
    assert_eq!(count(&keeper), (0, 0, 0, 3));

    // Принудительное построение считает новыми все файлы, хотя ни один не менялся.
    keeper.rebuild().unwrap();
    assert_eq!(count(&keeper), (3, 0, 0, 0));
    keeper.finish().unwrap();
}

#[test]
fn a_reader_knows_whether_the_disk_has_something_newer() {
    let root = folder("fresh");
    write(&root, "a.py", &python("one"));
    let mut keeper = writer(&root);
    keeper.start().unwrap();
    let mut follower = Follower::new(&root);
    assert!(follower.follow().unwrap().1, "ещё ничего не прочитано");
    assert!(!follower.follow().unwrap().1);
    write(&root, "a.py", &python("another"));
    assert_eq!(sync(&mut keeper), 1);
    assert!(follower.follow().unwrap().1);
    assert!(!follower.follow().unwrap().1);
    keeper.finish().unwrap();
}

#[test]
fn a_keeper_without_the_lock_writes_nothing() {
    let root = folder("reader");
    write(&root, "a.py", &python("one"));
    let mut keeper = Keeper::new(&root, default_options(), None);
    assert!(keeper.start().unwrap());
    write(&root, "b.py", &python("two"));
    sync(&mut keeper);
    keeper.flush().unwrap();
    assert_eq!(functions(&keeper.index().unwrap()), ["one", "two"]);
    assert!(!std::fs::exists(index_file(&root)).unwrap());
    // Право писать досталось позже: индекс сохраняется целиком.
    keeper.become_writer(acquire_index(&root).unwrap());
    keeper.publish();
    assert_eq!(functions(&load(&root).unwrap().index), ["one", "two"]);
    keeper.finish().unwrap();
}

#[test]
fn a_reader_survives_any_interleaving_with_the_writer() {
    let root = folder("race");
    for i in 0..30 {
        write(&root, &format!("f{i:02}.py"), &python(&format!("f{i}")));
    }
    let mut keeper = writer(&root);
    keeper.start().unwrap();
    let is_done = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let mut follower = Follower::new(&root);
            let mut last = 0;
            let mut count = 0;
            while !is_done.load(std::sync::atomic::Ordering::Relaxed) {
                let (index, _) = follower.follow().unwrap();
                // Номер правки только растёт.
                let entry = index.file("counter.txt");
                assert_eq!(index.files.len(), 30 + usize::from(entry.is_some()));
                let now = match index.find("counter.txt") {
                    Some(file) => index.text(file).parse::<usize>().unwrap(),
                    None => 0,
                };
                assert_eq!(index.problem(), None);
                assert!(now >= last, "{now} после {last}");
                last = now;
                count += 1;
            }
            assert!(count > 0);
        });
        for i in 1..=120 {
            write(&root, "counter.txt", &i.to_string());
            sync(&mut keeper);
            if i % 7 == 0 {
                keeper.flush().unwrap();
            }
        }
        is_done.store(true, std::sync::atomic::Ordering::Relaxed);
    });
    let (index, _) = Follower::new(&root).follow().unwrap();
    let file = index.find("counter.txt").unwrap();
    assert_eq!(index.text(file).as_str(), "120");
    keeper.finish().unwrap();
}

/// Замена с прежними размером и временем: `cp -p`, `tar`, `rsync -t`. Видна только по ctime.
#[test]
fn a_replacement_with_the_same_size_and_time_is_noticed() {
    let root = folder("replaced");
    for (path, name) in [("a.py", "one"), ("b.py", "two")] {
        write(&root, path, &python(name));
        date(&root, path, 1_000_000);
    }
    write(&root, "data.txt", "x\0y");
    date(&root, "data.txt", 1_000_000);
    wait_old();
    let mut keeper = writer(&root);
    keeper.start().unwrap();
    assert!(keeper.check().unwrap().is_empty());

    write(&root, "a.py", &python("uno"));
    write(&root, "data.txt", "x y");
    for path in ["a.py", "data.txt"] {
        date(&root, path, 1_000_000);
    }
    sync(&mut keeper);
    let index = keeper.index().unwrap();
    assert_eq!(functions(&index), ["two", "uno"]);
    assert_eq!(paths(&index), ["a.py", "b.py", "data.txt"]);
    let mut follower = Follower::new(&root);
    assert_eq!(functions(&follower.follow().unwrap().0), ["two", "uno"]);

    // Замена другим файлом через переименование.
    write(&root, "c/new.py", &python("dos"));
    date(&root, "c/new.py", 1_000_000);
    std::fs::rename(format!("{root}/c/new.py"), format!("{root}/b.py")).unwrap();
    sync(&mut keeper);
    assert_eq!(functions(&keeper.index().unwrap()), ["dos", "uno"]);

    // Простой закончился: ту же замену, пока писателя не было, находит запуск.
    wait_old();
    keeper.finish().unwrap();
    write(&root, "a.py", &python("ein"));
    date(&root, "a.py", 1_000_000);
    let mut keeper = writer(&root);
    assert!(!keeper.start().unwrap());
    assert_eq!(functions(&keeper.index().unwrap()), ["dos", "ein"]);
    keeper.finish().unwrap();
}

/// Права и жёсткие ссылки меняют ctime, но не содержимое: индекс остаётся прежним до байта, и
/// `indexed_at` тоже.
#[test]
fn a_changed_mode_does_not_change_the_index() {
    use std::os::unix::fs::PermissionsExt;
    let root = folder("mode");
    for number in 0..100 {
        let path = format!("f{number}.py");
        write(&root, &path, &python(&format!("f{number}")));
        date(&root, &path, 1_000_000);
    }
    wait_old();
    let mut keeper = writer(&root);
    keeper.start().unwrap();
    assert!(keeper.check().unwrap().is_empty());
    let files = keeper.index().unwrap().files.clone();
    let before = (stamp(&index_file(&root)), stamp(&changes_file(&root)));
    let touch = || {
        for number in 0..100 {
            let rights = std::fs::Permissions::from_mode(0o600);
            std::fs::set_permissions(format!("{root}/f{number}.py"), rights).unwrap();
        }
    };
    // Иначе время чтения совпало бы с прежним.
    wait_old();
    touch();
    let pending = keeper.check().unwrap();
    assert_eq!((pending.files.len(), pending.doubtful), (0, 100));
    let stats = keeper.refresh().unwrap();
    keeper.publish();
    assert_eq!((stats.changed, stats.unchanged), (0, 100));
    assert_eq!(keeper.index().unwrap().files, files);
    wait_old();
    sync(&mut keeper);
    // Второй раз те же файлы не читаются.
    assert!(keeper.check().unwrap().is_empty());
    keeper.finish().unwrap();

    // Пока писателя не было, права сменили всей папке. Перечитывать её целиком не из-за чего, и
    // потому подмена с прежними размером и временем здесь не видна, как и у оригинала.
    touch();
    write(&root, "f0.py", &python("g0"));
    date(&root, "f0.py", 1_000_000);
    wait_old();
    let mut keeper = writer(&root);
    assert!(!keeper.start().unwrap());
    assert!(keeper.check().unwrap().is_empty());
    assert_eq!(keeper.index().unwrap().files, files);
    assert_eq!(
        before,
        (stamp(&index_file(&root)), stamp(&changes_file(&root)))
    );
    keeper.finish().unwrap();
}

/// Репозиторий удалили: сохранение не возвращает его, даже если индекс новее диска.
#[test]
fn a_removed_repository_does_not_come_back() {
    let root = folder("gone");
    write(&root, "a.py", &python("one"));
    let mut keeper = writer(&root);
    keeper.start().unwrap();
    write(&root, "b.py", &python("two"));
    sync(&mut keeper);
    assert!(keeper.has_changes_file());
    std::fs::remove_dir_all(&root).unwrap();
    assert!(keeper.flush().is_err());
    assert!(keeper.check().is_err());
    assert!(keeper.is_displaced());
    keeper.finish().unwrap();
    assert!(!std::path::Path::new(&root).exists());
}

/// На месте удалённого репозитория появился другой, и писать в него может уже другой процесс.
#[test]
fn a_foreign_repository_gets_nothing_from_the_old_one() {
    let root = folder("foreign");
    // Осталась от прогона, который упал до уборки.
    let _ = std::fs::remove_dir_all(format!("{root}-old"));
    write(&root, "a.py", &python("one"));
    let mut keeper = writer(&root);
    keeper.start().unwrap();
    write(&root, "b.py", &python("two"));
    sync(&mut keeper);
    std::fs::rename(&root, format!("{root}-old")).unwrap();
    write(&root, "z.py", &python("other"));
    let mut owner = writer(&root);
    owner.start().unwrap();
    let pid_file = format!("{root}/.code-index/index.rattle.lock");
    let _ = keeper.check();
    keeper.publish();
    let _ = keeper.finish();
    assert_eq!(functions(&load(&root).unwrap().index), ["other"]);
    assert!(std::path::Path::new(&pid_file).exists(), "PID чужой");
    owner.finish().unwrap();
    std::fs::remove_dir_all(format!("{root}-old")).unwrap();
}

/// Файлы индекса удалили или урезали при работающем писателе. Он восстанавливает их сам.
#[test]
fn lost_index_files_are_written_again() {
    let root = folder("lost");
    for number in 0..300 {
        let path = format!("f{number}.py");
        write(&root, &path, &python(&format!("f{number}")));
        age(&root, &path, 60);
    }
    let mut keeper = writer(&root);
    keeper.start().unwrap();
    write(&root, "b.py", &python("two"));
    sync(&mut keeper);
    let expected = functions(&keeper.index().unwrap());
    let (index, changes) = (index_file(&root), changes_file(&root));
    let cut = |path: &str| {
        let file = std::fs::File::options().write(true).open(path).unwrap();
        file.set_len(4096).unwrap();
    };
    for case in 0..6 {
        match case {
            0 => std::fs::remove_file(&index).unwrap(),
            1 => std::fs::remove_file(&changes).unwrap(),
            2 => cut(&index),
            3 => std::fs::write(&changes, "мусор").unwrap(),
            4 => {
                std::fs::remove_file(&index).unwrap();
                std::fs::remove_file(&changes).unwrap();
            }
            _ => {
                // Индекс уже выгружен из памяти.
                keeper.rest();
                assert!(!keeper.is_loaded());
                std::fs::remove_file(&index).unwrap();
            }
        }
        let _ = keeper.check().unwrap();
        keeper.store().unwrap();
        assert!(!keeper.is_displaced(), "{case}");
        let loaded = load(&root).unwrap().index;
        loaded.verify().unwrap();
        assert_eq!(functions(&loaded), expected, "{case}");
        assert_eq!(functions(&keeper.index().unwrap()), expected, "{case}");
    }
    keeper.finish().unwrap();
}

/// Записать не вышло: писатель говорит об этом, а когда причина исчезает, дописывает сам.
#[test]
fn a_failed_save_is_reported_and_repeated() {
    let root = folder("unsaved");
    write(&root, "a.py", &python("one"));
    let mut keeper = writer(&root);
    keeper.start().unwrap();
    // На месте файлов стоят непустые папки: переименовать поверх них нельзя, как и дописать
    // на переполненный диск.
    let blocks = [index_file(&root), changes_file(&root)];
    for path in &blocks {
        std::fs::remove_file(path).unwrap();
        write(path, "x", "");
    }
    write(&root, "a.py", &python("uno"));
    keeper.check().unwrap();
    keeper.refresh().unwrap();
    let error = keeper.store().unwrap_err();
    assert!(error.contains("не сохран"), "{error}");
    // Сразу повторять незачем, но и забывать об ошибке нельзя.
    assert_eq!(keeper.store().unwrap_err(), error);
    assert!(keeper.flush().is_err());
    assert_eq!(functions(&keeper.index().unwrap()), ["uno"]);
    for path in &blocks {
        std::fs::remove_dir_all(path).unwrap();
    }
    while keeper.store().is_err() {
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    assert_eq!(functions(&load(&root).unwrap().index), ["uno"]);
    keeper.finish().unwrap();
}
