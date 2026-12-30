//! Индекс из двух слоёв отвечает так же, как построенный целиком, а испорченный не врёт.

use ci_base::hash::sha256_hex;
use ci_base::index::{Category, FileEntry, Index, Ref};
use ci_base::marks::Marks;
use ci_base::segment::{FORMAT_VERSION, Names, Segment, SegmentWriter, Texts};
use ci_base::types::*;
use std::collections::BTreeMap;
use std::sync::Arc;

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(0x5851_F42D_4C95_7F2D)
            .wrapping_add(0x1405_7B7E_F767_814F);
        self.0 >> 33
    }

    fn below(&mut self, limit: usize) -> usize {
        self.next() as usize % limit
    }

    fn word(&mut self) -> &'static str {
        const WORDS: [&str; 14] = [
            "Найти",
            "найти",
            "НАЙТИ",
            "й",
            "и\u{306}",
            "И\u{306}",
            "Объект",
            "a_b",
            "a",
            "b",
            "",
            "x1",
            "Σας",
            "ΣΑΣ",
        ];
        WORDS[self.below(WORDS.len())]
    }

    fn maybe(&mut self) -> Option<String> {
        match self.below(3) {
            0 => None,
            _ => Some(self.word().to_string()),
        }
    }

    fn text(&mut self, words: usize) -> String {
        let mut out = String::new();
        for _ in 0..self.below(words + 1) {
            out.push_str(self.word());
            out.push([' ', '\n', '.', '_'][self.below(4)]);
        }
        out
    }

    fn parsed(&mut self, content: &str) -> ParseResult {
        let mut out = ParseResult::default();
        let starts: Vec<usize> = content.char_indices().map(|(at, _)| at).collect();
        for _ in 0..self.below(5) {
            let mut item = ParsedFunction {
                name: self.word().to_string(),
                qualified_name: self.maybe(),
                line_start: 1 + self.below(9),
                line_end: self.below(300),
                args: self.maybe(),
                return_type: self.maybe(),
                docstring: self.maybe(),
                body: self.text(6),
                is_async: self.below(2) == 0,
                node_hash: self.word().to_string(),
                override_type: self.maybe(),
                override_target: self.maybe(),
            };
            if !starts.is_empty() && self.below(4) > 0 {
                let from = self.below(starts.len());
                let to = from + self.below(starts.len() - from);
                item.body = content[starts[from]..starts[to]].to_string();
                item.line_start = content[..starts[from]].matches('\n').count() + 1;
                item.node_hash = sha256_hex(item.body.as_bytes());
            }
            out.functions.push(item);
        }
        for _ in 0..self.below(3) {
            out.classes.push(ParsedClass {
                name: self.word().to_string(),
                line_start: self.below(3),
                line_end: self.below(300),
                bases: self.maybe(),
                docstring: self.maybe(),
                body: self.text(4),
                node_hash: self.word().to_string(),
            });
        }
        for _ in 0..self.below(4) {
            out.imports.push(ParsedImport {
                module: self.maybe(),
                name: self.maybe(),
                alias: self.maybe(),
                line: self.below(300),
                kind: self.word().to_string(),
            });
        }
        for _ in 0..self.below(12) {
            out.calls.push(ParsedCall {
                caller: ["", "Найти", "a"][self.below(3)].to_string(),
                callee: self.word().to_string(),
                line: self.below(70_000),
            });
        }
        for _ in 0..self.below(3) {
            out.variables.push(ParsedVariable {
                name: self.word().to_string(),
                value: self.maybe(),
                line: self.below(300),
            });
        }
        out.lines_total = self.below(300);
        if self.below(3) == 0 {
            out.incomplete = Some(ParseIncomplete {
                reason: self.word().to_string(),
                line: if self.below(2) == 0 {
                    None
                } else {
                    Some(self.below(300))
                },
                missing: vec![self.word().to_string(), self.word().to_string()],
            });
        }
        out
    }

    fn entry(&mut self, path: String) -> FileEntry {
        let content = self.text(30);
        let language = ["bsl", "python", "text"][self.below(3)];
        FileEntry {
            path,
            language: language.to_string(),
            category: if self.below(3) == 0 {
                Category::Text
            } else {
                Category::Code
            },
            also_text: self.below(4) == 0,
            content_hash: sha256_hex(content.as_bytes()),
            size: self.below(1000) as i64 - 3,
            mtime: -(self.below(1000) as i64),
            indexed_at: self.word().to_string(),
            lines_total: self.below(300),
            oversize: self.below(5) == 0,
            parsed: self.parsed(&content),
            // Непустой текст проверяется сам, у пустого признаки приходят готовыми.
            marks: if content.is_empty() {
                Marks {
                    derived_line: self.below(3),
                    derived_phrase: ["", "do not edit", "автоизвлечение"][self.below(3)],
                    is_lossy: self.below(2) == 0,
                }
            } else {
                Marks::of(content.as_str(), language)
            },
            content,
        }
    }
}

fn segment(files: &BTreeMap<String, FileEntry>, note: &str) -> Vec<u8> {
    let mut writer = SegmentWriter::to_memory().unwrap();
    for entry in files.values() {
        writer.add(entry).unwrap();
    }
    writer.finish(note).unwrap().1
}

const KINDS: [Names; 9] = [
    Names::Functions,
    Names::Qualified,
    Names::Classes,
    Names::Variables,
    Names::Imports,
    Names::Modules,
    Names::Callees,
    Names::Callers,
    Names::Overriders,
];

/// Имя записи `item` вида `kind` в файле.
fn has_name(entry: &FileEntry, kind: Names, item: usize, name: &str) -> Option<bool> {
    let parsed = &entry.parsed;
    let is = |value: &Option<String>| value.as_deref() == Some(name);
    Some(match kind {
        Names::Functions => parsed.functions.get(item)?.name == name,
        Names::Qualified => is(&parsed.functions.get(item)?.qualified_name),
        Names::Classes => parsed.classes.get(item)?.name == name,
        Names::Variables => parsed.variables.get(item)?.name == name,
        Names::Imports => {
            let row = parsed.imports.get(item)?;
            is(&row.name) || is(&row.alias)
        }
        Names::Modules => is(&parsed.imports.get(item)?.module),
        Names::Callees => parsed.calls.get(item)?.callee == name,
        Names::Callers => parsed.calls.get(item)?.caller == name,
        Names::Overriders => {
            let row = parsed.functions.get(item)?;
            row.override_type.is_some() && is(&row.override_target)
        }
    })
}

fn places(files: &[&FileEntry], kind: Names, name: &str) -> Vec<Ref> {
    let mut out = Vec::new();
    for (file, entry) in files.iter().enumerate() {
        let mut item = 0;
        while let Some(is_named) = has_name(entry, kind, item, name) {
            if is_named {
                out.push(Ref { file, item });
            }
            item += 1;
        }
    }
    out
}

fn assert_same(index: &Index, live: &BTreeMap<String, FileEntry>, random: &mut Random) {
    let files: Vec<&FileEntry> = live.values().collect();
    let whole = Index::build(String::new(), live.values().cloned().collect());
    assert_eq!(index.files.len(), files.len());
    for (at, entry) in files.iter().enumerate() {
        assert_eq!(&index.entry(at).unwrap(), *entry);
        assert_eq!(index.find(&entry.path), Some(at));
        assert_eq!(*index.text(at), entry.content);
        assert_eq!(index.files[at].text_len, entry.content.len());
        assert_eq!(
            index.files[at].is_text(),
            entry.category == Category::Text || entry.also_text
        );
        let rows = index.rows(at);
        for (row, wanted) in rows.functions.iter().zip(&entry.parsed.functions) {
            assert_eq!(index.body(at, &row.body), wanted.body);
        }
        let calls = index.calls(at);
        assert_eq!(calls.len(), entry.parsed.calls.len());
        for (item, wanted) in entry.parsed.calls.iter().enumerate() {
            let call = calls.get(item).unwrap();
            assert_eq!(
                (call.caller, call.callee, call.line),
                (&*wanted.caller, &*wanted.callee, wanted.line)
            );
        }
        assert!(calls.get(calls.len()).is_none());
    }
    assert_eq!(index.find("нет"), None);
    for kind in KINDS {
        let mut names = Vec::new();
        for _ in 0..12 {
            let name = random.word();
            assert_eq!(
                index.places(kind, name),
                places(&files, kind, name),
                "{kind:?} {name}"
            );
            assert_eq!(index.spellings(kind, name), whole.spellings(kind, name));
            for (have, refs) in index.spellings(kind, name) {
                assert_eq!(refs, places(&files, kind, &have));
            }
            names.push(name.to_string());
        }
        let all = index.select(kind, "", &|_| true);
        assert_eq!(all, whole.select(kind, "", &|_| true));
        for name in names {
            let is_known = all.iter().any(|(have, _)| *have == name);
            assert_eq!(is_known, !places(&files, kind, &name).is_empty());
        }
    }
    for kind in [Texts::Functions, Texts::Classes, Texts::Files] {
        assert_eq!(index.totals(kind), whole.totals(kind));
        for _ in 0..10 {
            let phrase = ci_words::tokens::tokenize(&random.text(3));
            for prefix in [true, false] {
                assert_eq!(
                    index.matches(kind, &phrase, prefix),
                    whole.matches(kind, &phrase, prefix)
                );
            }
        }
    }
    assert_eq!(index.problem(), None);
}

#[test]
fn two_layers_answer_as_one_index() {
    let mut random = Random(1);
    for round in 0..60 {
        let mut live = BTreeMap::new();
        for _ in 0..random.below(12) {
            let path = format!("{}/файл{}", random.below(3), random.below(9));
            live.insert(path.clone(), random.entry(path));
        }
        let base = Arc::new(Segment::from_memory(segment(&live, "")).unwrap());
        assert_same(
            &Index::new(String::new(), base.clone(), None, &[]),
            &live,
            &mut random,
        );
        let mut changes = BTreeMap::new();
        let mut removed = Vec::new();
        for _ in 0..random.below(8) {
            let path = format!("{}/файл{}", random.below(3), random.below(9));
            changes.insert(path.clone(), random.entry(path));
        }
        for path in live.keys() {
            if random.below(4) == 0 && !changes.contains_key(path) {
                removed.push(path.clone());
            }
        }
        // Удалённый файл, которого в индексе и не было.
        removed.push("0/нет".to_string());
        for path in &removed {
            live.remove(path);
        }
        for (path, entry) in &changes {
            live.insert(path.clone(), entry.clone());
        }
        let note = format!("пометка {round}");
        let layer = Segment::from_memory(segment(&changes, &note)).unwrap();
        assert_eq!(layer.note(), note);
        let index = Index::new(String::new(), base, Some(Arc::new(layer)), &removed);
        assert_same(&index, &live, &mut random);
    }
}

fn sample(seed: u64) -> BTreeMap<String, FileEntry> {
    let mut random = Random(seed);
    let mut files = BTreeMap::new();
    for at in 0..6 {
        let path = format!("файл{at}");
        files.insert(path.clone(), random.entry(path));
    }
    files
}

#[test]
fn files_out_of_order_are_refused() {
    let files = sample(2);
    let mut writer = SegmentWriter::to_memory().unwrap();
    writer.add(&files["файл3"]).unwrap();
    assert!(writer.add(&files["файл3"]).is_err());
    assert!(writer.add(&files["файл1"]).is_err());
    assert!(writer.add(&FileEntry::default()).is_err());
}

/// Обходит весь индекс, как это делали бы запросы.
fn read_everything(index: &Index) {
    for at in 0..index.files.len() {
        index.text(at);
        for row in &index.rows(at).functions {
            index.body(at, &row.body);
        }
        index.calls(at);
        let _ = index.entry(at);
    }
    for kind in KINDS {
        index.spellings(kind, "найти");
        index.places(kind, "a");
        index.select(kind, "", &|_| true);
    }
    for kind in [Texts::Functions, Texts::Classes, Texts::Files] {
        index.totals(kind);
        index.matches(kind, &["найти".to_string()], true);
        index.matches(kind, &["a".to_string(), "b".to_string()], true);
    }
}

#[test]
fn any_changed_byte_is_noticed() {
    let bytes = segment(&sample(3), "пометка");
    let mut random = Random(4);
    for at in 0..bytes.len() {
        let mut broken = bytes.clone();
        broken[at] ^= 1 + random.below(255) as u8;
        if let Ok(segment) = Segment::from_memory(broken) {
            assert!(segment.verify().is_err(), "байт {at}");
            let index = Index::new(String::new(), Arc::new(segment), None, &[]);
            read_everything(&index);
            assert!(index.problem().is_some(), "байт {at}");
        }
    }
    for len in 0..bytes.len() {
        assert!(
            Segment::from_memory(bytes[..len].to_vec()).is_err(),
            "длина {len}"
        );
    }
}

/// Верные суммы над негодными данными: проверяется сам разбор.
#[test]
fn damage_under_valid_sums_never_panics() {
    let mut random = Random(5);
    let (mut opened, mut noticed) = (0, 0);
    for round in 0..4000 {
        let bytes = segment(&sample(10 + round % 20), "");
        let pages = ci_words::pages::Pages::from_memory(bytes).unwrap();
        let mut data = pages.read(0, pages.len() as usize).unwrap();
        let mut head = pages.head().unwrap();
        data.truncate(data.len() - head.len());
        for _ in 0..1 + random.below(3) {
            let broken = if random.below(2) == 0 {
                &mut data
            } else {
                &mut head
            };
            let at = random.below(broken.len()).max(12).min(broken.len() - 1);
            match random.below(4) {
                0 => broken[at] = random.next() as u8,
                1 => broken[at] = [0, 1, 0x7F, 0x80, 0xFF][random.below(5)],
                2 => broken.insert(at, random.next() as u8),
                _ => drop(broken.remove(at)),
            }
        }
        let mut writer = ci_words::pages::PageWriter::to_memory();
        writer.put(&data).unwrap();
        let bytes = writer.finish(&head, ci_base::hash::sha256).unwrap().1;
        if let Ok(segment) = Segment::from_memory(bytes) {
            opened += 1;
            let index = Index::new(String::new(), Arc::new(segment), None, &[]);
            read_everything(&index);
            noticed += index.problem().is_some() as usize;
        }
    }
    println!("открыто {opened} из 4000, порча замечена в {noticed}");
    assert!(opened > 500 && noticed > 100);
}

#[test]
fn foreign_files_are_named() {
    let bytes = segment(&sample(6), "");
    let message = |bytes: Vec<u8>| match Segment::from_memory(bytes) {
        Ok(_) => panic!("открыт чужой файл"),
        Err(error) => error.to_string(),
    };
    assert_eq!(message(Vec::new()), "это не файл индекса");
    assert_eq!(
        message(b"SQLite format 3\0".to_vec()),
        "это не файл индекса"
    );
    assert_eq!(message(bytes[..9].to_vec()), "файл индекса оборван");
    let mut old = bytes;
    old[8] = 1;
    assert_eq!(
        message(old),
        format!("версия индекса 1, а нужна {FORMAT_VERSION}")
    );
}
