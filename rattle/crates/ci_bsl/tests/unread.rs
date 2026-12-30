//! Слова от модели стоят денег: при любой порче файла и любом порядке записи они либо
//! остаются в данных, либо прежний файл цел и о нём сказано.

use ci_base::index::Index;
use ci_base::paths::{BSL_CHANGES_FILE, BSL_FILE, repo_file};
use ci_bsl::{Bsl, ProcedureTerms};
use ci_bsl_store::Tables;
use common::{Folder, MODULE, open, sample_text};
use std::path::Path;

mod common;

const NAMES: [&str; 2] = ["ProcessOrder", "SaveOrder"];
/// Суммы в файле — на каждые столько байт.
const PAGE: usize = 4096;

fn key(name: &str) -> String {
    format!("{MODULE}::{name}")
}

/// Те же данные, где у процедуры `name` слова от модели.
fn enrich(bsl: &Bsl, name: &str, terms: &str) -> Bsl {
    let mut all = bsl.terms().to_vec();
    let key = key(name);
    all.retain(|row| row.proc_key.as_str() != key);
    all.push(ProcedureTerms {
        proc_key: key.as_str().into(),
        terms: terms.into(),
        signature: "openai:m".into(),
    });
    bsl.with_terms(&all).unwrap()
}

/// Слова от модели: процедура и слова.
fn words(bsl: &Bsl) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for row in bsl.terms() {
        if row.is_enriched() {
            let name = row.proc_key.rsplit_once("::").unwrap().1;
            out.push((name.to_string(), row.terms.to_string()));
        }
    }
    out.sort();
    out
}

fn pairs(rows: &[(&str, &str)]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (name, terms) in rows {
        out.push((name.to_string(), terms.to_string()));
    }
    out
}

fn refresh(index: Index) -> Index {
    ci_index::refresh(index, &ci_index::default_options())
        .unwrap()
        .0
}

/// Конфигурация со словами от модели у двух процедур, уже записанными.
fn stored() -> (Folder, Index, Bsl, String) {
    let folder = Folder::sample();
    // Маленькая правка должна уйти в файл изменений.
    for number in 0..40 {
        let text = format!("Процедура Дело{number}() Экспорт\nКонецПроцедуры\n");
        let name = format!("CommonModules/Постоянный{number}/Ext/Module.bsl");
        folder.write(name.as_str(), text.repeat(3).as_bytes());
        folder.date(name.as_str(), 1_600_000_000);
    }
    let index = folder.index();
    let mut bsl = open(&index, &index.root);
    for name in NAMES {
        bsl = enrich(&bsl, name, "заказ");
    }
    bsl.save(&index).unwrap();
    let file = repo_file(&index.root, BSL_FILE);
    (folder, index, bsl, file)
}

fn edited(folder: &Folder, index: Index) -> Index {
    let text = format!("{}\n// Правка\n\n", sample_text(MODULE));
    folder.write(MODULE, text.as_bytes());
    refresh(index)
}

fn aside(file: &str, number: usize) -> String {
    format!("{file}.unread-{number}")
}

/// Новый файл: прежний могут ещё читать данные, открытые раньше.
fn put(file: &str, bytes: &[u8]) {
    let _ = std::fs::remove_file(file);
    std::fs::write(file, bytes).unwrap();
}

/// Портит по байту на каждой странице. Возвращает, сколько раз слова остались в данных и
/// сколько раз отложен прежний файл.
fn damage_everywhere(index: &Index, file: &str) -> (usize, usize) {
    let whole = std::fs::read(file).unwrap();
    let changes = repo_file(&index.root, BSL_CHANGES_FILE);
    let rest = std::fs::read(&changes).ok();
    let expected = pairs(&[("ProcessOrder", "заказ"), ("SaveOrder", "заказ")]);
    let (mut kept, mut put_aside) = (0, 0);
    let mut at = 12;
    while at < whole.len() {
        let mut bytes = whole.clone();
        bytes[at] ^= 1;
        put(file, &bytes);
        if let Some(rest) = &rest {
            std::fs::write(&changes, rest).unwrap();
        }
        let mut bsl = open(index, &index.root);
        assert!(!bsl.is_stored(), "байт {at}");
        bsl.save(index).unwrap();
        let copy = aside(file, 1);
        match bsl.take_warning() {
            Some(text) => {
                assert!(text.contains(copy.as_str()), "{text}");
                assert!(std::fs::read(&copy).unwrap() == bytes, "байт {at}");
                std::fs::remove_file(&copy).unwrap();
                put_aside += 1;
            }
            None => {
                assert_eq!(words(&bsl), expected, "байт {at}");
                assert!(!Path::new(&copy).exists(), "байт {at}");
                kept += 1;
            }
        }
        assert!(bsl.take_warning().is_none());
        let again = open(index, &index.root);
        assert!(again.is_stored(), "байт {at}");
        assert_eq!(words(&again), words(&bsl), "байт {at}");
        // Последний байт файла тоже страница: в нём концовка.
        at = if at + 1 == whole.len() {
            whole.len()
        } else {
            (at + PAGE / 2).min(whole.len() - 1)
        };
    }
    (kept, put_aside)
}

#[test]
fn any_damaged_byte_keeps_the_words_or_the_file() {
    let (_folder, index, _, file) = stored();
    let (kept, put_aside) = damage_everywhere(&index, &file);
    assert!(kept > 5 && put_aside > 0, "{kept} {put_aside}");

    // То же, когда рядом лежат изменения.
    let (folder, index, bsl, file) = stored();
    let index = edited(&folder, index);
    let mut bsl = bsl.refreshed(&index).unwrap().unwrap();
    bsl.save(&index).unwrap();
    assert!(Path::new(&repo_file(&index.root, BSL_CHANGES_FILE)).exists());
    let (kept, put_aside) = damage_everywhere(&index, &file);
    assert!(kept > 5 && put_aside > 0, "{kept} {put_aside}");
}

/// Файл с испорченным оглавлением: слова в нём не найти.
fn break_file(file: &str) -> Vec<u8> {
    let mut bytes = std::fs::read(file).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    std::fs::write(file, &bytes).unwrap();
    bytes
}

#[test]
fn the_next_failure_leaves_the_kept_file_alone() {
    let (_folder, index, _, file) = stored();
    let first = break_file(&file);
    let mut bsl = open(&index, &index.root);
    // Пока новое не записано, прежнее на месте.
    assert!(std::fs::read(&file).unwrap() == first);
    bsl.save(&index).unwrap();
    assert!(bsl.take_warning().is_some());

    // Слова получены снова и снова испорчены.
    let mut bsl = enrich(&bsl, "SaveOrder", "другие");
    bsl.save(&index).unwrap();
    assert!(bsl.take_warning().is_none());
    let second = break_file(&file);
    let mut bsl = open(&index, &index.root);
    bsl.save(&index).unwrap();
    assert!(bsl.take_warning().unwrap().contains(&aside(&file, 2)));
    assert!(std::fs::read(aside(&file, 1)).unwrap() == first);
    assert!(std::fs::read(aside(&file, 2)).unwrap() == second);
}

/// Процесс прервали, когда прежний файл уже отложен, а нового ещё нет.
#[test]
fn an_interrupted_save_is_reported_later() {
    let (_folder, index, _, file) = stored();
    let bytes = break_file(&file);
    std::fs::rename(&file, aside(&file, 1)).unwrap();
    let mut bsl = open(&index, &index.root);
    bsl.save(&index).unwrap();
    assert!(bsl.take_warning().unwrap().contains(&aside(&file, 1)));
    assert!(std::fs::read(aside(&file, 1)).unwrap() == bytes);
    assert!(!Path::new(&aside(&file, 2)).exists());
    assert!(open(&index, &index.root).is_stored());
}

/// Слова пережили и правку, и возвращение целой копии файла.
#[test]
fn a_restored_copy_gives_the_words_back() {
    let (folder, index, _, file) = stored();
    let whole = std::fs::read(&file).unwrap();
    break_file(&file);
    let mut bsl = open(&index, &index.root);
    bsl.save(&index).unwrap();
    std::fs::write(&file, &whole).unwrap();
    let index = edited(&folder, index);
    let mut bsl = bsl.refreshed(&index).unwrap().unwrap();
    bsl.save(&index).unwrap();
    assert_eq!(words(&open(&index, &index.root)).len(), 2);
}

/// Раздел слов прочесть нельзя, хотя суммы страниц верны, а отпечаток прежний.
#[test]
fn data_with_a_bad_section_are_not_fresh() {
    let (_folder, index, _, file) = stored();
    let bytes = common::forged(&file, |body, _| body[12] = 0xFF);
    std::fs::write(&file, &bytes).unwrap();
    let mut bsl = open(&index, &index.root);
    assert!(!bsl.is_stored());
    bsl.save(&index).unwrap();
    // Те же слова есть в строках таблицы, откладывать файл незачем.
    assert!(bsl.take_warning().is_none());
    let again = open(&index, &index.root);
    assert!(again.is_stored());
    assert_eq!(words(&again).len(), 2);
    assert_eq!(Tables::enriched_in(&file).unwrap().len(), 2);
}

/// Сервер без демона запустили во время `enrich`: он держит в памяти прежние слова, а писать
/// начнёт, когда команда закончится.
#[test]
fn words_of_another_process_are_not_overwritten() {
    for is_saved in [true, false] {
        let (folder, index, bsl, file) = stored();
        let waiting = if is_saved {
            bsl
        } else {
            // Данные читателя построены в памяти: файла ещё не было.
            std::fs::remove_file(&file).unwrap();
            open(&index, &index.root)
        };
        let mut other = enrich(&open(&index, &index.root), "SaveOrder", "новые");
        other = enrich(&other, "OnOrderWrite", "оплачено");
        other.save(&index).unwrap();
        let index = edited(&folder, index);
        let mut waiting = waiting.refreshed(&index).unwrap().unwrap();
        waiting.save(&index).unwrap();
        let mut expected = vec![("OnOrderWrite", "оплачено"), ("SaveOrder", "новые")];
        if is_saved {
            expected.insert(1, ("ProcessOrder", "заказ"));
        }
        assert_eq!(words(&waiting), pairs(&expected));
        assert_eq!(words(&open(&index, &index.root)), pairs(&expected));
    }
}

/// Свои ещё не записанные слова новее тех, что в файле.
#[test]
fn own_new_words_win() {
    let (folder, index, bsl, file) = stored();
    let new = enrich(&bsl, "SaveOrder", "новые");
    let index = edited(&folder, index);
    let mut new = new.refreshed(&index).unwrap().unwrap();
    new.save(&index).unwrap();
    let expected = pairs(&[("ProcessOrder", "заказ"), ("SaveOrder", "новые")]);
    assert_eq!(words(&open(&index, &index.root)), expected);

    // Файл удалили, а данные ещё в памяти.
    std::fs::remove_file(&file).unwrap();
    folder.write("A.md", b"x");
    folder.write(MODULE, sample_text(MODULE).as_bytes());
    let index = refresh(index);
    let mut new = new.refreshed(&index).unwrap().unwrap();
    new.save(&index).unwrap();
    assert_eq!(words(&open(&index, &index.root)), expected);
}
