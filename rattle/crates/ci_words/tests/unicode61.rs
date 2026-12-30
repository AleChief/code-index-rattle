//! Все коды против самого FTS5. Эталоны снимает `compare/unicode-tables/unicode61.c`.

use ci_words::tokens::tokenize;
use ci_words::unicode::{fold_case, fold_token_char, is_diacritic, is_token_char};

fn hex(text: &str) -> u32 {
    u32::from_str_radix(text, 16).unwrap()
}

/// Строка эталона: первый и последний код, вид и сдвиг кода в токене.
struct Rule {
    first: u32,
    last: u32,
    kind: char,
    shift: i64,
}

fn rules() -> Vec<Rule> {
    let mut out = Vec::new();
    for line in include_str!("unicode61.txt").lines() {
        let parts: Vec<&str> = line.split(' ').collect();
        out.push(Rule {
            first: hex(parts[0]),
            last: hex(parts[1]),
            kind: parts[2].chars().next().unwrap(),
            shift: parts[3].parse().unwrap(),
        });
    }
    out
}

#[test]
fn every_code_is_treated_as_by_fts5() {
    let mut checked = 0;
    for rule in rules() {
        for code in rule.first..=rule.last {
            let c = char::from_u32(code).unwrap();
            assert_eq!(is_token_char(c), rule.kind == '+', "{code:x}");
            assert_eq!(is_diacritic(c), rule.kind == '~', "{code:x}");
            let alone = tokenize(&c.to_string());
            let joined = tokenize(&format!("a{c}b"));
            if rule.kind == '+' {
                let folded = char::from_u32((code as i64 + rule.shift) as u32).unwrap();
                assert_eq!(fold_token_char(c), Some(folded), "{code:x}");
                assert_eq!(alone, [folded.to_string()], "{code:x}");
                assert_eq!(joined, [format!("a{folded}b")], "{code:x}");
            } else if rule.kind == '~' {
                assert!(alone.is_empty(), "{code:x}");
                assert_eq!(joined, ["ab"], "{code:x}");
            } else {
                assert!(alone.is_empty(), "{code:x}");
                assert_eq!(joined, ["a", "b"], "{code:x}");
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 0x110000 - 0x800);
}

#[test]
fn case_is_folded_as_by_the_trigram_tokenizer() {
    let mut expected: Vec<u32> = (0..0x110000).collect();
    for line in include_str!("case.txt").lines() {
        let (code, folded) = line.split_once(' ').unwrap();
        expected[hex(code) as usize] = hex(folded);
    }
    for (code, folded) in expected.iter().enumerate() {
        if let Some(c) = char::from_u32(code as u32) {
            assert_eq!(fold_case(c) as u32, *folded, "{code:x}");
        }
    }
}

#[test]
fn ideographs_and_hangul_make_words() {
    assert_eq!(
        tokenize("計算する、結果 = 값을_계산"),
        ["計算する", "結果", "값을", "계산"]
    );
}
