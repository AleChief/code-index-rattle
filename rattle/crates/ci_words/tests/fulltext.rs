//! Обратный индекс против перебора документов.

mod common;

use ci_words::bytes::{Reader, put_number};
use ci_words::fulltext::{COLUMNS, Fulltext, FulltextWriter, Match};
use ci_words::pages::{PageWriter, Pages};
use ci_words::tokens::{Tokenizer, tokenize};
use ci_words::unicode::{fold_token_char, is_diacritic, is_token_char};
use common::{Random, print};

/// Прежний разбор без таблицы.
fn plain_tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut inside = false;
    for c in text.chars() {
        if is_token_char(c) || (inside && is_diacritic(c)) {
            inside = true;
            if let Some(folded) = fold_token_char(c) {
                current.push(folded);
            }
        } else if inside {
            out.push(current);
            current = String::new();
            inside = false;
        }
    }
    if inside {
        out.push(current);
    }
    out
}

fn quick_tokens(tokenizer: &Tokenizer, text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut tokens = tokenizer.start(text);
    let mut word = String::new();
    while tokenizer.next(&mut tokens, &mut word) {
        out.push(word.clone());
    }
    out
}

#[test]
fn the_table_changes_no_token() {
    let tokenizer = Tokenizer::new();
    let mut code = 0;
    while code <= 0x10FFFF {
        if let Some(c) = char::from_u32(code) {
            let text = format!("{c}a{c}\u{301}{c} {c}");
            assert_eq!(
                quick_tokens(&tokenizer, &text),
                plain_tokens(&text),
                "{code:x}"
            );
        }
        code += 1;
    }
    let mut random = Random(7);
    for _ in 0..100_000 {
        let text = random.text(12);
        assert_eq!(quick_tokens(&tokenizer, &text), plain_tokens(&text));
        assert_eq!(tokenize(&text), plain_tokens(&text));
    }
}

/// Прежний счёт вхождений.
fn phrase_count(tokens: &[String], phrase: &[String], prefix: bool) -> u32 {
    let size = phrase.len();
    let mut count = 0;
    let mut at = 0;
    while size > 0 && at + size <= tokens.len() {
        let same = (0..size).all(|part| {
            if prefix && part + 1 == size {
                tokens[at + part].starts_with(phrase[part].as_str())
            } else {
                tokens[at + part] == phrase[part]
            }
        });
        count += same as u32;
        at += 1;
    }
    count
}

fn text(random: &mut Random, words: usize) -> String {
    const WORDS: [&str; 12] = [
        "а",
        "аб",
        "абв",
        "Б",
        "ба",
        "c_d",
        "cd",
        "c",
        "Об",
        "Общего",
        "x1",
        "x",
    ];
    let mut out = String::new();
    for _ in 0..random.below(words + 1) {
        out.push_str(WORDS[random.below(WORDS.len())]);
        out.push([' ', '.', '_', '\n'][random.below(4)]);
    }
    out
}

fn reopened(index: Fulltext, pages: PageWriter) -> (Fulltext, Pages) {
    let mut head = Vec::new();
    index.put(&mut head);
    let pages = Pages::from_memory(pages.finish(&head, print).unwrap().1).unwrap();
    let head = pages.head().unwrap();
    let index = Fulltext::take(&mut Reader::new(&head), pages.len()).unwrap();
    (index, pages)
}

#[test]
fn phrases_are_found_as_by_reading_every_document() {
    let mut random = Random(8);
    for columns in 1..=COLUMNS {
        let mut docs = Vec::new();
        let mut index = FulltextWriter::new(columns);
        for _ in 0..300 {
            let doc: Vec<String> = (0..columns).map(|_| text(&mut random, 12)).collect();
            let size = index.add(&doc.iter().map(|text| text.as_str()).collect::<Vec<_>>());
            let tokens: Vec<Vec<String>> = doc.iter().map(|text| tokenize(text)).collect();
            assert_eq!(
                size as usize,
                tokens.iter().map(|list| list.len()).sum::<usize>()
            );
            docs.push(tokens);
        }
        let mut pages = PageWriter::to_memory();
        let index = index.finish(&mut pages).unwrap();
        let (index, pages) = reopened(index, pages);
        assert_eq!(index.docs(), 300);
        let sizes = index.sizes(&pages).unwrap();
        let mut total = 0;
        for (doc, size) in docs.iter().zip(&sizes) {
            assert_eq!(
                doc.iter().map(|list| list.len()).sum::<usize>(),
                *size as usize
            );
            total += *size as u64;
        }
        assert_eq!(index.tokens(), total);
        for _ in 0..1500 {
            let phrase = tokenize(&text(&mut random, 4));
            let prefix = random.below(2) == 0;
            let mut wanted = Vec::new();
            for (at, doc) in docs.iter().enumerate() {
                let mut found = Match {
                    doc: at as u32,
                    counts: [0; COLUMNS],
                };
                for (column, tokens) in doc.iter().enumerate() {
                    found.counts[column] = phrase_count(tokens, &phrase, prefix);
                }
                if found.counts != [0; COLUMNS] {
                    wanted.push(found);
                }
            }
            assert_eq!(
                index.matches(&pages, &phrase, prefix).unwrap(),
                wanted,
                "{phrase:?}"
            );
        }
    }
}

#[test]
fn damaged_lists_are_refused() {
    let mut random = Random(9);
    let mut refused = 0;
    for _ in 0..3000 {
        let mut index = FulltextWriter::new(3);
        for _ in 0..5 {
            let doc: Vec<String> = (0..3).map(|_| text(&mut random, 6)).collect();
            index.add(&[doc[0].as_str(), doc[1].as_str(), doc[2].as_str()]);
        }
        let mut pages = PageWriter::to_memory();
        let index = index.finish(&mut pages).unwrap();
        let mut head = Vec::new();
        index.put(&mut head);
        // Верные суммы над негодными данными.
        let pages = Pages::from_memory(pages.finish(&[], print).unwrap().1).unwrap();
        let mut data = pages.read(0, pages.len() as usize).unwrap();
        for _ in 0..1 + random.below(4) {
            let broken = if random.below(2) == 0 {
                &mut data
            } else {
                &mut head
            };
            let at = random.below(broken.len());
            broken[at] = [0, 1, 0x7F, 0x80, 0xFF][random.below(5)];
        }
        let mut pages = PageWriter::to_memory();
        pages.put(&data).unwrap();
        let pages = Pages::from_memory(pages.finish(&[], print).unwrap().1).unwrap();
        let Ok(index) = Fulltext::take(&mut Reader::new(&head), pages.len()) else {
            refused += 1;
            continue;
        };
        let is_refused = index.sizes(&pages).is_err()
            | index.matches(&pages, &["а".to_string()], true).is_err()
            | index.matches(&pages, &tokenize("c_d"), true).is_err();
        refused += is_refused as usize;
    }
    println!("отвергнуто {refused} из 3000");
    assert!(refused > 500);
}

/// Числа оглавления сверяются с длиной файла до выделения памяти.
#[test]
fn a_forged_head_is_refused() {
    let mut pages = PageWriter::to_memory();
    let mut index = FulltextWriter::new(1);
    index.add(&["одно слово"]);
    let mut head = Vec::new();
    index.finish(&mut pages).unwrap().put(&mut head);
    let len = pages.position();
    let take = |head: &[u8]| Fulltext::take(&mut Reader::new(head), len).is_ok();
    assert!(take(&head));
    // В конце — место длин документов, число документов и число токенов.
    let start = head.len() - 3;
    for at in start..head.len() {
        for value in [u64::MAX, u32::MAX as u64 * 2, u32::MAX as u64] {
            let mut forged = head[..at].to_vec();
            put_number(&mut forged, value);
            forged.extend_from_slice(&head[at + 1..]);
            // Токенов в одном документе бывает и столько.
            let is_possible = at + 1 == head.len() && value == u32::MAX as u64;
            assert_eq!(take(&forged), is_possible, "{at} {value}");
        }
    }
}
