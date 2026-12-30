//! Словарь и имена против простого перебора.

mod common;

use ci_words::bytes::{Reader, put_number, put_size, put_text};
use ci_words::dictionary::{Dictionary, DictionaryWriter};
use ci_words::names::{NamesWriter, Place, name_key, places, select, spellings};
use ci_words::pages::{PageWriter, Pages};
use ci_words::unicode::nfc;
use common::{Random, print};
use std::collections::BTreeMap;

fn reopened(words: &Dictionary, pages: PageWriter) -> (Dictionary, Pages) {
    let mut head = Vec::new();
    words.put(&mut head);
    let bytes = pages.finish(&head, print).unwrap().1;
    let pages = Pages::from_memory(bytes).unwrap();
    let head = pages.head().unwrap();
    let mut reader = Reader::new(&head);
    let words = Dictionary::take(&mut reader, pages.len()).unwrap();
    assert!(reader.is_done());
    (words, pages)
}

#[test]
fn dictionary_answers_as_a_map() {
    let mut random = Random(4);
    for size in [0, 1, 2, 50, 5000] {
        let mut map: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        for _ in 0..size {
            let mut value = Vec::new();
            for _ in 0..random.below(40) {
                value.push(random.next() as u8);
            }
            map.insert(random.text(5), value);
        }
        let mut pages = PageWriter::to_memory();
        pages.put(b"before").unwrap();
        let mut words = DictionaryWriter::new(&pages);
        for (key, value) in &map {
            words.add(&mut pages, key, value).unwrap();
        }
        let words = words.finish(&mut pages).unwrap();
        let (words, pages) = reopened(&words, pages);
        for (key, value) in &map {
            assert_eq!(words.find(&pages, key).unwrap().as_ref(), Some(value));
        }
        for _ in 0..2000 {
            let key = random.text(4);
            assert_eq!(words.find(&pages, &key).unwrap().as_ref(), map.get(&key));
            let found = words.with_prefix(&pages, &key).unwrap();
            let mut at = 0;
            for (have, value) in &map {
                if have.starts_with(&key) {
                    assert_eq!(found.get(at), value);
                    at += 1;
                }
            }
            assert_eq!(found.len(), at);
        }
    }
}

type Block = (String, u64, u64);

/// Оглавление словаря: места и длины ключей и значений, затем блоки.
fn head_of(numbers: &[u64], blocks: &[Block]) -> Vec<u8> {
    let mut out = Vec::new();
    for number in numbers {
        put_number(&mut out, *number);
    }
    put_size(&mut out, blocks.len());
    for (first, keys, values) in blocks {
        put_text(&mut out, first);
        put_number(&mut out, *keys);
        put_number(&mut out, *values);
    }
    out
}

/// Ни одно число оглавления не заставит прочитать больше, чем есть в файле, а каждый блок —
/// работать дольше, чем стоит его длина.
#[test]
fn a_forged_dictionary_is_refused() {
    let mut pages = PageWriter::to_memory();
    let mut words = DictionaryWriter::new(&pages);
    for number in 0..3000 {
        let key = format!("ключ{number:05}");
        words.add(&mut pages, &key, b"value").unwrap();
    }
    let mut head = Vec::new();
    words.finish(&mut pages).unwrap().put(&mut head);
    let pages = Pages::from_memory(pages.finish(&[], print).unwrap().1).unwrap();
    let mut reader = Reader::new(&head);
    let mut numbers = [0; 4];
    for number in &mut numbers {
        *number = reader.number().unwrap();
    }
    let mut blocks: Vec<Block> = Vec::new();
    for _ in 0..reader.count(3).unwrap() {
        let first = reader.string().unwrap();
        blocks.push((first, reader.number().unwrap(), reader.number().unwrap()));
    }
    assert!(blocks.len() > 3 && head_of(&numbers, &blocks) == head);
    let take = |numbers: &[u64], blocks: &[Block]| {
        Dictionary::take(&mut Reader::new(&head_of(numbers, blocks)), pages.len())
    };
    let find = |blocks: &[Block], key: &str| {
        take(&numbers, blocks)
            .unwrap()
            .find(&pages, key)
            .map_err(|error| error.to_string())
    };
    assert_eq!(find(&blocks, "ключ02999"), Ok(Some(b"value".to_vec())));
    for at in 0..numbers.len() {
        for value in [u64::MAX, u64::MAX / 2, pages.len() + 1] {
            let mut forged = numbers;
            forged[at] = value;
            assert!(take(&forged, &blocks).is_err(), "{at} {value}");
        }
    }
    let long = Err("блок словаря слишком длинный".to_string());
    assert_eq!(find(&blocks[..1], "ключ02999"), long);
    let mut shared = blocks.clone();
    shared[1].2 = shared[0].2;
    let outside = Err("значение словаря за пределами блока".to_string());
    assert_eq!(find(&shared, "ключ00000"), outside);
}

#[test]
fn names_remember_their_places() {
    let mut random = Random(5);
    let mut map: BTreeMap<String, Vec<Place>> = BTreeMap::new();
    let mut names = NamesWriter::default();
    for file in 0..60 {
        for item in 0..40 {
            if random.below(3) > 0 {
                let name = random.text(2);
                let at = Place { file, item };
                names.add(&name, at);
                map.entry(name).or_default().push(at);
            }
        }
    }
    let mut pages = PageWriter::to_memory();
    let names = names.finish(&mut pages).unwrap();
    let (names, pages) = reopened(&names, pages);
    for (name, wanted) in &map {
        assert_eq!(&places(&names, &pages, name).unwrap(), wanted);
        let mut same: Vec<&String> = map.keys().collect();
        same.retain(|have| name_key(have) == name_key(name));
        let found = spellings(&names, &pages, name).unwrap();
        assert_eq!(found.len(), same.len());
        for (found, name) in found.iter().zip(same) {
            assert_eq!(&found.name, name);
            assert_eq!(found.places, map[name]);
        }
    }
    assert!(places(&names, &pages, "нет такого").unwrap().is_empty());
    for name in map.keys() {
        // Отбор по началу ключа отдаёт те же имена, что и просмотр всего словаря.
        let start: String = name_key(name).chars().take(2).collect();
        let found = select(&names, &pages, start.as_str(), &|_| true).unwrap();
        let mut wanted: Vec<&String> = map.keys().collect();
        wanted.retain(|have| name_key(have).starts_with(start.as_str()));
        let mut found: Vec<&String> = found.iter().map(|spelling| &spelling.name).collect();
        found.sort_by(|a, b| a.cmp(b));
        assert_eq!(found, wanted);
    }
    let mut all = select(&names, &pages, "", &|_| true).unwrap();
    all.sort_by(|a, b| a.name.cmp(&b.name));
    assert_eq!(all.len(), map.len());
    for (found, (name, places)) in all.iter().zip(&map) {
        assert_eq!((&found.name, &found.places), (name, places));
    }
}

/// Равенство в NFC или без учёта регистра обязано давать один ключ: иначе поиск пропустит
/// имя, которое находил перебором.
#[test]
fn equal_names_share_a_key() {
    let mut code = 0;
    // Дальше третьей плоскости нет ни букв с регистром, ни составных символов.
    while code < 0x30000 {
        if let Some(c) = char::from_u32(code) {
            for text in [c.to_string(), format!("Σ{c}"), format!("a{c}Σ{c}б")] {
                let key = name_key(&text);
                assert_eq!(key, name_key(&nfc(&text)), "{code:x}");
                assert_eq!(key, name_key(&text.to_lowercase()), "{code:x}");
                assert_eq!(key, name_key(&nfc(&text).to_lowercase()), "{code:x}");
                assert_eq!(key, name_key(&ci_words::unicode::nfd(&text)), "{code:x}");
            }
        }
        code += 1;
    }
    let mut random = Random(6);
    for _ in 0..200_000 {
        let text = random.text(6);
        let key = name_key(&text);
        assert_eq!(key, name_key(&nfc(&text)), "{text:?}");
        assert_eq!(key, name_key(&text.to_lowercase()), "{text:?}");
        assert_eq!(key, name_key(&nfc(&text).to_lowercase()), "{text:?}");
        assert_eq!(key, name_key(&ci_words::unicode::nfd(&text)), "{text:?}");
    }
}

/// Знаков над одной буквой бывает сколько угодно: время не растёт с квадратом их числа.
#[test]
fn long_run_of_marks_is_ordered_fast() {
    let run = 200_000;
    let text = format!("я{}", "\u{301}\u{323}".repeat(run));
    let wanted = format!("я{}{}", "\u{323}".repeat(run), "\u{301}".repeat(run));
    let start = std::time::Instant::now();
    assert!(nfc(&text) == wanted);
    let spent = start.elapsed();
    assert!(spent < std::time::Duration::from_secs(5), "{spent:?}");
}

/// Знаки и буквы Unicode 16-18: крейт оригинала их уже знает.
#[test]
fn recent_letters_are_composed() {
    for (parts, whole) in [
        ("\u{105d2}\u{307}", "\u{105c9}"),
        ("\u{11382}\u{113c9}", "\u{11383}"),
        ("\u{16d63}\u{16d67}", "\u{16d69}"),
        ("\u{16d63}\u{16d67}\u{16d67}", "\u{16d6a}"),
        ("я\u{301}\u{1add}", "я\u{1add}\u{301}"),
    ] {
        assert_eq!(nfc(parts), whole, "{parts:?}");
        assert_eq!(nfc(whole), whole);
    }
}
