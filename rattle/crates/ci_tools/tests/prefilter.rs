//! Отбор файлов по словам не теряет совпадений.

use ci_base::index::{Category, FileEntry, Index, Ref};
use ci_base::segment::Texts;
use ci_base::types::{ParsedClass, ParsedFunction};
use ci_match::{Regex, needed};
use ci_words::pieces::Pieces;

struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(0x5851_F42D_4C95_7F2D)
            .wrapping_add(0x1405_7B7E_F767_814F);
        (self.0 >> 33) as usize % limit
    }

    fn one<'a>(&mut self, of: &[&'a str]) -> &'a str {
        of[self.below(of.len())]
    }
}

/// Буквы, на которых расходятся регистр выражения и токены: `K` — кельвин, `ᲂ` — буква,
/// которой нет в таблицах SQLite, `ё` из двух символов, соединение букв.
const PARTS: [&str; 26] = [
    "а",
    "О",
    "о",
    "ᲂ",
    "т",
    "ё",
    "е\u{308}",
    "k",
    "K",
    "\u{212A}",
    "s",
    "ſ",
    "ß",
    "İ",
    "ı",
    "7",
    "_",
    " ",
    ".",
    "\n",
    "\r\n",
    "ﬁ",
    "\u{301}",
    "x",
    "é",
    "日",
];

fn text(random: &mut Random, longest: usize) -> String {
    let mut out = String::new();
    for _ in 0..random.below(longest) + 1 {
        out.push_str(random.one(&PARTS));
    }
    out
}

fn pattern(random: &mut Random) -> String {
    let mut out = String::from(random.one(&["", "(?i)", "(?i)", "^"]));
    for _ in 0..random.below(4) + 1 {
        let part = text(random, 4).replace(['.', '\n', '\r'], "x");
        match random.below(7) {
            0 => out.push_str(format!("(?:{part}|{})", random.one(&PARTS[..12])).as_str()),
            1 => out.push_str(format!("(?:{part})+").as_str()),
            2 => out.push_str(format!("(?:{part})?").as_str()),
            3 => out.push_str(r"\s*"),
            4 => out.push_str(r"\b"),
            _ => out.push_str(part.as_str()),
        }
    }
    out
}

/// Файл, где функции и классы — куски текста; границы бывают и посреди слова.
fn entry(random: &mut Random, path: String) -> FileEntry {
    let is_code = random.below(4) > 0;
    let mut entry = FileEntry {
        path,
        category: if is_code {
            Category::Code
        } else {
            Category::Text
        },
        ..FileEntry::default()
    };
    for number in 0..random.below(6) {
        let body = text(random, 12);
        let line_start = entry.content.matches('\n').count() + 1;
        entry.content.push_str(body.as_str());
        if !is_code {
            continue;
        }
        // Тело, которого в тексте нет, хранится отдельно.
        let body = if random.below(5) == 0 {
            text(random, 12)
        } else {
            body
        };
        match random.below(3) {
            0 => {}
            1 => entry.parsed.classes.push(ParsedClass {
                name: format!("C{number}"),
                line_start,
                body,
                ..ParsedClass::default()
            }),
            _ => entry.parsed.functions.push(ParsedFunction {
                name: format!("f{number}"),
                line_start,
                body,
                ..ParsedFunction::default()
            }),
        }
    }
    entry
}

fn has(places: &Option<Vec<Ref>>, file: usize, item: usize) -> bool {
    match places {
        Some(places) => places.contains(&Ref { file, item }),
        None => true,
    }
}

/// Проверяет одно выражение; возвращает, сколько файлов отбор отсеял.
fn check(index: &Index, files: &[FileEntry], pattern: &str) -> usize {
    let Ok(regex) = Regex::with_options(pattern, true, false) else {
        return 0;
    };
    let Some(pieces) = Pieces::of(&needed(pattern, true, false)) else {
        return 0;
    };
    let functions = index.refs_with(Texts::Functions, &pieces);
    let classes = index.refs_with(Texts::Classes, &pieces);
    let mut dropped = 0;
    for category in [Category::Code, Category::Text] {
        let likely = index.files_with(category, &pieces).unwrap();
        for (file, entry) in files.iter().enumerate() {
            if entry.category != category {
                continue;
            }
            let normal = entry.content.replace("\r\n", "\n");
            let is_found = regex.is_match(&entry.content) || regex.is_match(&normal);
            assert!(
                likely[file] || !is_found,
                "{pattern:?} в {:?}",
                entry.content
            );
            dropped += usize::from(!likely[file]);
            for (item, row) in entry.parsed.functions.iter().enumerate() {
                assert!(
                    has(&functions, file, item) || !regex.is_match(&row.body),
                    "{pattern:?}"
                );
            }
            for (item, row) in entry.parsed.classes.iter().enumerate() {
                assert!(
                    has(&classes, file, item) || !regex.is_match(&row.body),
                    "{pattern:?}"
                );
            }
        }
    }
    assert_eq!(index.problem(), None);
    dropped
}

#[test]
fn no_match_is_lost() {
    let mut random = Random(5);
    let mut dropped = 0;
    for _ in 0..60 {
        let mut files = Vec::new();
        for number in 0..20 {
            files.push(entry(&mut random, format!("{number:02}")));
        }
        let mut index = Index::build(String::new(), files.clone());
        for step in 0..3 {
            for _ in 0..200 {
                dropped += check(&index, &files, &pattern(&mut random));
            }
            // То же с файлом изменений: правка, новый и удалённый файл.
            let at = random.below(files.len());
            files[at] = entry(&mut random, files[at].path.clone());
            let new = vec![files[at].clone(), entry(&mut random, format!("5{step}"))];
            let gone = files.remove(at + usize::from(at == 0)).path;
            let new: Vec<FileEntry> = new.into_iter().filter(|file| file.path != gone).collect();
            for file in &new {
                files.retain(|have| have.path != file.path);
                files.push(file.clone());
            }
            files.sort_by(|a, b| a.path.cmp(&b.path));
            let changes = index.changes(new, &[gone]).unwrap();
            index = index.with_changes(changes.build("").unwrap(), &changes.removed);
        }
    }
    println!("отсеяно {dropped}");
    assert!(dropped > 10_000);
}
