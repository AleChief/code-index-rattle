//! `sqlite_glob` через доказанную `ci_proved::glob` (Р82) отвечает так же, как прежний перебор с возвратом к последней
//! звёздочке, который сверялся с SQLite. Прежний код лежит здесь как эталон.

use ci_tools::sqlite_glob;

/// Место после набора `[...]` и ответ, входит ли в него символ. `None` — набор не закрыт.
fn match_set(pattern: &[char], start: usize, c: char) -> Option<(usize, bool)> {
    let mut at = start;
    let mut seen = false;
    let mut invert = false;
    if pattern.get(at) == Some(&'^') {
        invert = true;
        at += 1;
    }
    if pattern.get(at) == Some(&']') {
        if c == ']' {
            seen = true;
        }
        at += 1;
    }
    let mut prior: Option<char> = None;
    loop {
        let current = *pattern.get(at)?;
        at += 1;
        if current == ']' {
            break;
        }
        let next = pattern.get(at).copied();
        if current == '-' && next.is_some() && next != Some(']') && prior.is_some() {
            let high = next?;
            at += 1;
            if let Some(low) = prior {
                if c >= low && c <= high {
                    seen = true;
                }
            }
            prior = None;
        } else {
            if c == current {
                seen = true;
            }
            prior = Some(current);
        }
    }
    Some((at, seen != invert))
}

/// Прежний `sqlite_glob`.
fn greedy(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let mut p = 0;
    let mut t = 0;
    let mut star: Option<(usize, usize)> = None;
    loop {
        let mut step = false;
        if p < pattern.len() && pattern[p] == '*' {
            star = Some((p + 1, t));
            p += 1;
            continue;
        }
        if t < text.len() && p < pattern.len() {
            if pattern[p] == '?' {
                p += 1;
                t += 1;
                step = true;
            } else if pattern[p] == '[' {
                match match_set(&pattern, p + 1, text[t]) {
                    Some((after, true)) => {
                        p = after;
                        t += 1;
                        step = true;
                    }
                    Some((_, false)) => {}
                    None => return false,
                }
            } else if pattern[p] == text[t] {
                p += 1;
                t += 1;
                step = true;
            }
        }
        if step {
            continue;
        }
        if t == text.len() && p == pattern.len() {
            return true;
        }
        match star {
            Some((after, from)) if from < text.len() => {
                star = Some((after, from + 1));
                p = after;
                t = from + 1;
            }
            _ => return false,
        }
    }
}

/// Простой генератор: тесту не нужна криптостойкость.
struct Dice(u64);

impl Dice {
    fn next(&mut self, below: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % below as u64) as usize
    }
}

#[test]
fn same_answers_as_the_backtracking_glob() {
    let pattern_signs = [
        'a', 'b', 'я', '/', '.', '*', '*', '?', '[', ']', '^', '-', 'c',
    ];
    let text_signs = ['a', 'b', 'c', 'я', '/', '.', ']', '-', '^', '*', '?', '['];
    let mut dice = Dice(0x9e37_79b9_7f4a_7c15);
    let mut matched = 0;
    for _ in 0..300_000 {
        let pattern: String = (0..dice.next(9))
            .map(|_| pattern_signs[dice.next(pattern_signs.len())])
            .collect();
        let text: String = (0..dice.next(12))
            .map(|_| text_signs[dice.next(text_signs.len())])
            .collect();
        let want = greedy(&pattern, &text);
        assert_eq!(
            sqlite_glob(&pattern, &text),
            want,
            "маска {pattern:?}, текст {text:?}"
        );
        matched += usize::from(want);
    }
    // Проверка не пустая: совпадений хватает.
    assert!(matched > 10_000, "совпадений {matched}");
}

#[test]
fn known_answers() {
    for (pattern, text, want) in [
        ("*.py", "src/a.py", true),
        ("src/*", "src/a/b.rs", true),
        ("*/test_*.py", "tests/test_x.py", true),
        ("[a-c]x", "bx", true),
        ("[^a-c]x", "bx", false),
        ("[]]", "]", true),
        ("[a", "a", false),
        ("", "", true),
        ("*", "", true),
        ("?", "", false),
        ("a*b*c", "aXbYc", true),
        ("a*b*c", "aXbY", false),
        ("Модули/*", "Модули/Общий.bsl", true),
    ] {
        assert_eq!(sqlite_glob(pattern, text), want, "{pattern:?} {text:?}");
    }
}
