//! Подделанный индекс с верными суммами: файл приходит и с чужим репозиторием. Любое число
//! в нём может оказаться огромным, а чтение обязано ответить ошибкой, не упасть и не занять
//! памяти больше, чем стоит сам файл.

use ci_base::hash::sha256;
use ci_base::index::{Category, FileEntry, Index, Ref};
use ci_base::segment::{Names, Segment, SegmentWriter, Texts};
use ci_base::types::*;
use ci_words::bytes::put_number;
use ci_words::pages::{PageWriter, Pages};
use ci_words::pieces::Pieces;
use std::sync::Arc;

fn entry(path: &str, content: &str) -> FileEntry {
    let mut entry = FileEntry {
        path: path.to_string(),
        language: "python".to_string(),
        category: Category::Code,
        also_text: true,
        content_hash: "хеш".to_string(),
        size: content.len() as i64,
        lines_total: 3,
        content: content.to_string(),
        ..FileEntry::default()
    };
    let parsed = &mut entry.parsed;
    parsed.functions.push(ParsedFunction {
        name: "find_it".to_string(),
        line_start: 1,
        line_end: 2,
        body: content.to_string(),
        ..ParsedFunction::default()
    });
    parsed.classes.push(ParsedClass {
        name: "Holder".to_string(),
        line_start: 1,
        body: content[..4].to_string(),
        ..ParsedClass::default()
    });
    parsed.imports.push(ParsedImport {
        module: Some("json".to_string()),
        line: 1,
        ..ParsedImport::default()
    });
    parsed.variables.push(ParsedVariable {
        name: "limit".to_string(),
        line: 2,
        ..ParsedVariable::default()
    });
    parsed.calls.push(ParsedCall {
        caller: "find_it".to_string(),
        callee: "print".to_string(),
        line: 2,
    });
    entry
}

/// Данные и оглавление двух файлов.
fn sample() -> (Vec<u8>, Vec<u8>) {
    let mut writer = SegmentWriter::to_memory().unwrap();
    writer.add(&entry("a.py", "def find_it(): print")).unwrap();
    writer.add(&entry("b.py", "limit = find_it(1)")).unwrap();
    let pages = Pages::from_memory(writer.finish("/x").unwrap().1).unwrap();
    let head = pages.head().unwrap();
    let body = pages.read(0, pages.len() as usize - head.len()).unwrap();
    (body, head)
}

fn opened(body: &[u8], head: &[u8]) -> Option<Index> {
    let mut pages = PageWriter::to_memory();
    pages.put(body).unwrap();
    let bytes = pages.finish(head, sha256).unwrap().1;
    let segment = Segment::from_memory(bytes).ok()?;
    let root = segment.note().to_string();
    Some(Index::new(root, Arc::new(segment), None, &[]))
}

/// Спрашивает у индекса всё, что можно, и складывает числа, как это делают команды.
fn ask(index: &Index) {
    let mut sums = [0usize; 6];
    for (at, info) in index.files.iter().enumerate() {
        for (sum, value) in sums.iter_mut().zip([
            info.functions,
            info.classes,
            info.imports,
            info.calls,
            info.variables,
            info.text_len,
        ]) {
            *sum = sum.checked_add(value).unwrap();
        }
        let rows = index.rows(at);
        for row in &rows.functions {
            assert!(row.line_start.checked_add(1 << 32).is_some() && row.line_end >> 32 == 0);
            index.body(at, &row.body);
        }
        for row in &rows.classes {
            index.body(at, &row.body);
        }
        index.calls(at);
        index.whole(at);
        index.function(Ref { file: at, item: 0 });
    }
    // В настоящем индексе из килобайта столько не набрать.
    assert!(sums.iter().all(|sum| *sum < 10_000), "{sums:?}");
    for kind in [Texts::Functions, Texts::Classes, Texts::Files] {
        index.totals(kind);
        index.matches(kind, &["find".to_string(), "it".to_string()], true);
        index.matches(kind, &["p".to_string()], true);
    }
    index.places(Names::Functions, "find_it");
    index.select(Names::Callees, "", &|_| true);
    let piece: Vec<Vec<char>> = "find".chars().map(|c| vec![c]).collect();
    index.files_with(Category::Code, &Pieces::of(&[piece]).unwrap());
}

#[test]
fn no_number_in_the_file_breaks_reading() {
    let (body, head) = sample();
    assert_eq!(opened(&body, &head).unwrap().files.len(), 2);
    let (mut accepted, mut refused) = (0, 0);
    for value in [
        u64::MAX,
        u64::MAX / 2,
        u64::MAX / 400,
        1 << 40,
        u32::MAX as u64,
        1 << 20,
        300,
    ] {
        let mut number = Vec::new();
        put_number(&mut number, value);
        for part in 0..2 {
            let own = if part == 0 { &body } else { &head };
            let from = if part == 0 { 12 } else { 0 };
            for at in from..own.len() {
                // Вместо прежнего числа целиком, сколько бы байтов оно ни занимало.
                let mut end = at;
                while end + 1 < own.len() && own[end] & 0x80 != 0 {
                    end += 1;
                }
                let mut forged = own.clone();
                forged.splice(at..end + 1, number.iter().copied());
                let found = if part == 0 {
                    opened(&forged, &head)
                } else {
                    opened(&body, &forged)
                };
                match found {
                    Some(index) => {
                        ask(&index);
                        accepted += 1;
                    }
                    None => refused += 1,
                }
            }
        }
    }
    println!("открылось {accepted}, отвергнуто {refused}");
    assert!(accepted > 100 && refused > 100);
}

/// Файлы индекса не делят байтов: иначе короткий файл отвечал бы за сколько угодно текста.
#[test]
fn files_do_not_share_their_bytes() {
    let (body, head) = sample();
    let (first, second) = {
        let index = opened(&body, &head).unwrap();
        (index.text(0).to_string(), index.text(1).to_string())
    };
    let start = body
        .windows(first.len())
        .position(|part| part == first.as_bytes())
        .unwrap() as u8;
    let mut refused = 0;
    for at in 0..head.len() {
        // Одно из чисел — место второго файла, и оно становится местом первого.
        let len = 1 + (head[at] & 0x80 != 0) as usize;
        let mut forged = head.clone();
        forged.splice(at..head.len().min(at + len), [start]);
        match opened(&body, &forged) {
            Some(index) if index.files.len() == 2 => {
                let text = index.text(1);
                assert!(second.starts_with(text.as_str()), "{at}: {text}");
            }
            _ => refused += 1,
        }
    }
    assert!(refused > 0);
}
