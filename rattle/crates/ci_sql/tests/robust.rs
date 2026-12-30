//! Никакой текст запроса не роняет разбор и выполнение.

mod common;

use ci_json::Json;
use common::{in_thread, run_with};
use std::time::Duration;

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/answers.jsonl");

/// Линейный конгруэнтный генератор: проверка повторяется слово в слово.
struct Dice(u64);

impl Dice {
    fn below(&mut self, limit: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % limit.max(1)
    }
}

const PIECES: [&str; 40] = [
    "(",
    ")",
    ",",
    "'",
    "\"",
    "[",
    "]",
    "`",
    ";",
    "--",
    "/*",
    "*/",
    "\0",
    "Ё",
    "\u{1F600}",
    "0x",
    "1e",
    "1e999",
    "-9223372036854775808",
    "9223372036854775807",
    "?",
    "?1",
    "?99999",
    ":a",
    "@",
    "$",
    "||",
    "->>",
    "SELECT",
    " FROM files ",
    " UNION ALL ",
    " OVER ()",
    " COLLATE NOCASE",
    " IN (",
    " NOT ",
    " AS ",
    "*",
    ".",
    " NULL ",
    " LIMIT -1 ",
];

fn mutate(text: &str, other: &str, dice: &mut Dice) -> String {
    let mut chars: Vec<char> = text.chars().collect();
    for _ in 0..1 + dice.below(3) {
        let from = dice.below(chars.len() + 1);
        let to = (from + dice.below(12)).min(chars.len());
        let new: Vec<char> = match dice.below(5) {
            0 => Vec::new(),
            1 => PIECES[dice.below(PIECES.len())].chars().collect(),
            2 => chars[from..to].iter().rev().copied().collect(),
            3 => {
                let all: Vec<char> = other.chars().collect();
                let start = dice.below(all.len());
                all[start..(start + dice.below(30)).min(all.len())].to_vec()
            }
            _ => chars[from..to]
                .iter()
                .chain(&chars[from..to])
                .copied()
                .collect(),
        };
        chars.splice(from..to, new);
    }
    chars.into_iter().collect()
}

fn mutants() {
    let text = std::fs::read_to_string(FIXTURE).expect("снимок ответов");
    let mut queries = Vec::new();
    for line in text.lines() {
        let case = Json::parse(line).expect("строка снимка");
        queries.push(
            case.get("sql")
                .and_then(|sql| sql.as_str())
                .expect("sql")
                .to_string(),
        );
    }
    let mut dice = Dice(20_260_101);
    let mut answered = 0;
    for _ in 0..12_000 {
        let base = &queries[dice.below(queries.len())];
        let other = &queries[dice.below(queries.len())];
        let sql = mutate(base, other, &mut dice);
        if run_with(&sql, Vec::new(), 100, Duration::from_millis(200)).is_ok() {
            answered += 1;
        }
    }
    // Иначе правки грубы настолько, что проверяется один разбор.
    assert!(answered > 300, "после правок выполнилось только {answered}");
}

#[test]
fn damaged_queries_never_panic() {
    in_thread(mutants);
}

fn noise() {
    let mut dice = Dice(7);
    for _ in 0..20_000 {
        let mut sql = String::from("SELECT ");
        for _ in 0..dice.below(12) {
            sql.push_str(PIECES[dice.below(PIECES.len())]);
        }
        let _ = run_with(&sql, Vec::new(), 100, Duration::from_millis(200));
    }
}

#[test]
fn noise_never_panics() {
    in_thread(noise);
}
