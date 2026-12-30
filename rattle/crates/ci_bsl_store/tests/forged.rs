//! Подделанные `bsl.rattle` и `bsl.rattle.changes` с верными суммами: оба приходят и с чужим
//! репозиторием. Любое число в них может оказаться огромным, а чтение обязано ответить
//! ошибкой и не упасть.

mod common;

use ci_bsl_base::{CallGraphEdge, ExportedProc, ProcedureTerms};
use ci_bsl_store::{Patch, Tables, build, changes_file};
use ci_words::bytes::put_number;
use ci_words::pages::Pages;
use common::{DIGEST, Folder, load, put, rows, saved, sealed, side, words};

const NEW: [u8; 32] = [8; 32];

/// Данные и оглавление файла.
fn parts(file: &str) -> (Vec<u8>, Vec<u8>) {
    let pages = Pages::from_file(std::fs::File::open(file).unwrap()).unwrap();
    let head = pages.head().unwrap();
    let body = pages.read(0, pages.len() as usize - head.len()).unwrap();
    (body, head)
}

/// Новое состояние: одна строка заменена, одна добавлена.
fn patched(tables: &Tables) -> std::io::Result<Tables> {
    let mut patch = Patch::new(tables);
    let edges = tables.count::<CallGraphEdge>();
    patch.keep::<CallGraphEdge>(0, edges);
    patch.put(edges, 0, vec![CallGraphEdge::default()])?;
    patch.keep::<ExportedProc>(0, tables.count::<ExportedProc>());
    let mut terms = words();
    terms[1].terms = "другие слова".into();
    patch.put(0, tables.count::<ProcedureTerms>(), terms)?;
    patch.finish(&NEW, &[side("a")])
}

/// Все способы чтения и продолжение правок поверх прочитанного.
fn ask(file: &str) -> bool {
    let is_read = load(file).is_ok();
    if let Ok(tables) = Tables::open(file) {
        tables.synonyms().ok();
        tables.sorted_direct_edges();
        tables.trigrams_count();
        let _ = tables.slice::<CallGraphEdge>(usize::MAX - 1, usize::MAX);
        if let Ok(next) = patched(&tables) {
            next.whole().ok();
        }
    }
    is_read
}

/// Ставит на каждое место `own` огромные числа в том виде, в каком их пишет формат: LEB128
/// вместо прежнего числа целиком и четыре или восемь байтов подряд.
fn forge(own: &[u8], from: usize, check: &mut dyn FnMut(&[u8])) {
    let large = [
        u64::MAX,
        u64::MAX / 2,
        1 << 40,
        u32::MAX as u64,
        1 << 20,
        300,
    ];
    for at in from..own.len() {
        let mut end = at;
        while end + 1 < own.len() && own[end] & 0x80 != 0 {
            end += 1;
        }
        for value in large {
            let mut number = Vec::new();
            put_number(&mut number, value);
            let mut forged = own.to_vec();
            forged.splice(at..end + 1, number);
            check(&forged);
        }
        for width in [4, 8] {
            if at % width == from % width && at + width <= own.len() {
                for value in large {
                    let mut forged = own.to_vec();
                    forged[at..at + width].copy_from_slice(&value.to_le_bytes()[..width]);
                    check(&forged);
                }
            }
        }
    }
}

/// Проверяет один файл из двух: `file` читается, а подделывается `target`.
fn check_file(file: &str, target: &str) {
    let (body, head) = parts(target);
    let (mut accepted, mut refused) = (0, 0);
    let mut count = |bytes: Vec<u8>| {
        put(target, &bytes);
        if ask(file) {
            accepted += 1;
        } else {
            refused += 1;
        }
    };
    forge(&head, 0, &mut |head| count(sealed(&body, head)));
    forge(&body, 12, &mut |body| count(sealed(body, &head)));
    println!("прочитано {accepted}, отвергнуто {refused}");
    assert!(accepted > 100 && refused > 100);
}

#[test]
fn no_number_in_the_main_file_breaks_reading() {
    let folder = Folder::new();
    let file = folder.path("bsl");
    saved(&file);
    check_file(&file, &file);
}

#[test]
fn no_number_in_the_changes_breaks_reading() {
    let folder = Folder::new();
    let file = folder.path("bsl");
    // Основа побольше, чтобы изменения не слились с ней.
    let mut data = rows::data();
    for _ in 0..200 {
        data.call_graph.push(CallGraphEdge::default());
    }
    let tables = build(&data, &words(), &DIGEST, &[]).unwrap();
    let mut patch = Patch::new(&tables);
    patch.keep::<CallGraphEdge>(0, 100);
    patch.put(100, 1, data.call_graph[..3].to_vec()).unwrap();
    patch.keep::<CallGraphEdge>(101, data.call_graph.len() - 101);
    patch.keep::<ExportedProc>(0, 1);
    let mut terms = words();
    terms[1].terms = "заказчик".into();
    patch.put(0, terms.len(), terms).unwrap();
    patch
        .finish(&NEW, &[side("a"), side("б")])
        .unwrap()
        .save(&file)
        .unwrap();
    let changes = changes_file(&file);
    assert!(std::path::Path::new(&changes).exists() && ask(&file));
    assert_eq!(Tables::open(&file).unwrap().digest(), NEW);
    check_file(&file, &changes);
}
