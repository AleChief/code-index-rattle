//! Поведение `Regex` вне таблиц: границы, пределы, память, время.

use ci_match::{Regex, escape};

fn regex(pattern: &str) -> Regex {
    match Regex::new(pattern) {
        Ok(regex) => regex,
        Err(error) => panic!("{pattern:?}: {error}"),
    }
}

fn error(pattern: &str) -> String {
    match Regex::new(pattern) {
        Ok(_) => panic!("{pattern:?} принят"),
        Err(error) => error,
    }
}

#[test]
fn escape_is_literal() {
    assert_eq!(escape("Модуль.Метод("), r"Модуль\.Метод\(");
    assert_eq!(
        escape(r"\.+*?()|[]{}^$#&-~"),
        r"\\\.\+\*\?\(\)\|\[\]\{\}\^\$\#\&\-\~"
    );
    assert_eq!(escape("a b/c_d:e\"'<>%\n"), "a b/c_d:e\"'<>%\n");
    let text = "Итого*2 = Значение(а[1]) & ~б - #в {г}";
    let pattern = escape(text);
    assert_eq!(
        regex(pattern.as_str()).find_at(text, 0),
        Some((0, text.len()))
    );
    let strict = format!("(?x){pattern}");
    // `escape` пробелы не экранирует, поэтому в режиме `x` они выпадают
    assert!(!regex(strict.as_str()).is_match(text));
}

#[test]
fn modes_come_from_options() {
    let text = "host\nPORT: 1";
    let find = |multi_line: bool, ignore_case: bool| match Regex::with_options(
        "^port",
        multi_line,
        ignore_case,
    ) {
        Ok(regex) => regex.find_at(text, 0),
        Err(error) => panic!("{error}"),
    };
    assert_eq!(find(false, true), None);
    assert_eq!(find(true, false), None);
    assert_eq!(find(true, true), Some((5, 9)));
    assert_eq!(regex("(?mi)^port").as_str(), "(?mi)^port");
}

#[test]
fn find_at_sees_text_before_start() {
    // `find_at` не отрезает начало: `^` и `\b` видят то, что левее
    assert_eq!(regex("^б").find_at("аб", 2), None);
    assert_eq!(regex(r"\bб").find_at("аб б", 2), Some((5, 7)));
    assert_eq!(regex("$").find_at("аб", 4), Some((4, 4)));
}

#[test]
fn find_at_outside_boundaries() {
    // середина символа — ищем со следующего, за концом текста — ничего
    assert_eq!(regex("").find_at("жж", 1), Some((2, 2)));
    assert_eq!(regex("ж").find_at("жж", 3), None);
    assert_eq!(regex("").find_at("ж", 3), None);
    assert_eq!(regex("ж").find_at("ж", usize::MAX), None);
}

#[test]
fn size_limit() {
    let expected = "Compiled regex exceeds size limit of 10485760 bytes.";
    for pattern in [
        "(a{1000}){1000}",
        "((a{100}){100}){100}",
        "(((((((((a{99}){99}){99}){99}){99}){99}){99}){99}){99})",
        r"\w{4294967295}",
        r"(\w{1000}|\pL{1000}){1000}",
        "a{1000}{328}",
    ] {
        assert_eq!(error(pattern), expected, "{pattern}");
    }
    // последний принимаемый размер — как у крейта
    assert!(Regex::new("a{1000}{327}").is_ok());
    assert!(Regex::new("(a{1000}){327}").is_ok());
}

#[test]
fn many_classes_do_not_eat_memory() {
    let pattern = r"\w".repeat(20_000);
    assert!(error(pattern.as_str()).contains("size limit"));
    let pattern = format!("[{}]", r"\W\pL".repeat(1_000));
    assert!(regex(pattern.as_str()).is_match("а"));
}

#[test]
fn nesting_limit() {
    let nested = |open: &str, close: &str, depth: usize| {
        format!("{}а{}", open.repeat(depth), close.repeat(depth))
    };
    assert!(Regex::new(nested("(", ")", 200).as_str()).is_ok());
    for (open, close) in [("(", ")"), ("(?:", ")"), ("[", "]"), ("(а|", ")")] {
        let message = error(nested(open, close, 300).as_str());
        assert!(
            message.contains("exceed the maximum number of nested parentheses/brackets (250)"),
            "{message}"
        );
        assert!(Regex::new(nested(open, close, 100_000).as_str()).is_err());
    }
    let repeats = format!("а{}", "*".repeat(100_000));
    assert!(Regex::new(repeats.as_str()).is_err());
}

#[test]
fn properties() {
    let all = "aЖжλאع1٣²_ .\n中";
    for (pattern, expected) in [
        (r"\pL+", "aЖжλאع"),
        (r"\p{Lu}", "Ж"),
        (r"[\p{Ll}--a]", "ж"),
        (r"\p{Cyrillic}+", "Жж"),
        (r"\p{Greek}", "λ"),
        (r"\p{Latin}", "a"),
        (r"\p{Hebrew}", "א"),
        (r"\p{Arabic}", "ع"),
        (r"\p{Han}", "中"),
        (r"\p{N}+", "1٣²"),
        (r"\p{Nd}+", "1٣"),
        (r"\p{P}", "_"),
        (r"\P{L}+", "1٣²_ .\n"),
        (r"\p{script=cyrl}+", "Жж"),
        (r"\p{White_Space}", " "),
    ] {
        let found = regex(pattern)
            .find_at(all, 0)
            .map(|(start, end): (usize, usize)| &all[start..end]);
        assert_eq!(found, Some(expected), "{pattern}");
    }
    for pattern in [
        r"\p{Alphabetic}",
        r"\p{Thai}",
        r"\p{Foo}",
        r"\p{age=6.0}",
        r"[\p{Emoji}а]",
    ] {
        assert!(
            error(pattern).contains("Unicode property not found (supported:"),
            "{pattern}"
        );
    }
}

#[test]
fn time_is_linear() {
    // каждый из этих шаблонов вешает движок с возвратом; `[^аг]` — чтобы поиск
    // не отсеялся заранее по обязательной букве
    let text = format!("{}г", "а".repeat(30_000));
    for pattern in [
        "(а*)*[^аг]",
        "(а|а)*[^аг]",
        "(а|аа)+$[^аг]",
        "(.*)(.*)(.*)(.*)[^аг]",
        "а*а*а*а*а*[^аг]",
        "(а?){30}а{30}[^аг]",
    ] {
        assert!(!regex(pattern).is_match(text.as_str()), "{pattern}");
        assert_eq!(regex(pattern).find_at(text.as_str(), 0), None, "{pattern}");
    }
}

/// Повторы набора: цепочка в тысячу мест не сверяется заново с каждого символа.
#[test]
fn long_repeat_of_a_class_is_fast() {
    let text = "ab".repeat(500_000);
    let start = std::time::Instant::now();
    for pattern in [
        "[ab]{1000}c",
        "[ab]{1000}",
        "[ab]{1000}[cd]",
        "x?[ab]{1000}c",
    ] {
        let found = regex(pattern).find_at(&text, 0);
        let wanted = if pattern.ends_with('}') {
            Some((0, 1000))
        } else {
            None
        };
        assert_eq!(found, wanted, "{pattern}");
    }
    let spent = start.elapsed();
    assert!(spent < std::time::Duration::from_secs(2), "{spent:?}");
}

#[test]
fn dfa_overflow_falls_back() {
    // у этого шаблона 2^17 состояний ДКА: таблица переполняется, отвечает НКА
    let mut text = String::new();
    let mut seed: u32 = 1;
    for _ in 0..200_000 {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        text.push(if seed >> 16 & 1 == 0 { 'а' } else { 'б' });
    }
    let end = text.len();
    // «б» должна стоять ровно за 17 букв до «в», а там одни «а»
    text.push_str(format!("{}в", "а".repeat(18)).as_str());
    let regex = regex("б[аб]{17}в");
    let mut searcher = regex.searcher();
    assert!(!searcher.is_match(text.as_str()));
    text.truncate(end);
    text.push_str(format!("б{}в", "а".repeat(17)).as_str());
    assert!(searcher.is_match(text.as_str()));
    assert_eq!(searcher.find_at(text.as_str(), 0), Some((end, text.len())));
    assert_eq!(regex.find_at(text.as_str(), 0), Some((end, text.len())));
}

#[test]
fn searcher_answers_do_not_depend_on_history() {
    let regex = regex(r"(?i)^\s*процедура\s+(\w+)$");
    let mut searcher = regex.searcher();
    let long = "Процедура ".repeat(100);
    let texts = [
        long.as_str(),
        "ПРОЦЕДУРА А",
        "",
        "Процедура",
        "процедура бв",
        "х процедура б",
        "\nпроцедура\tг",
    ];
    for _ in 0..3 {
        for text in texts {
            assert_eq!(searcher.is_match(text), regex.is_match(text), "{text:?}");
            assert_eq!(
                searcher.find_at(text, 0),
                regex.find_at(text, 0),
                "{text:?}"
            );
        }
    }
}

/// Ожидания — ответы крейта `regex` 1.13.1.
#[test]
fn comment_after_a_dash_in_a_class() {
    for pattern in ["(?x)[+-##]\n/]", "(?x)[+- #c\n/]"] {
        assert_eq!(regex(pattern).find_at(",", 0), Some((0, 1)), "{pattern:?}");
    }
    assert_eq!(regex("(?x)[+- ]").find_at("-", 0), Some((0, 1)));
    for pattern in ["(?x)[+-#c\n]", "(?x)[+-##\n]"] {
        let error = Regex::new(pattern).err().unwrap();
        assert!(
            error.ends_with("error: unclosed character class"),
            "{error}"
        );
    }
}

/// Отметка под ошибкой — ровно под тем местом, которое не разобрано.
#[test]
fn error_marks_cover_the_wrong_part() {
    let digit = "invalid hexadecimal digit";
    let repeat = "unclosed counted repetition";
    for (pattern, marks, message) in [
        ("a\\xG1", "   ^", digit),
        ("\\x{4G}", "    ^", digit),
        ("\\u12G4", "    ^", digit),
        ("a{2", " ^^", repeat),
        ("a{2x}", " ^^", repeat),
        ("a{2,3", " ^^^^", repeat),
        ("a{2,3x}", " ^^^^", repeat),
        (
            "a{2,x}",
            "    ^",
            "repetition quantifier expects a valid decimal",
        ),
    ] {
        let expected = format!("regex parse error:\n    {pattern}\n    {marks}\nerror: {message}");
        assert_eq!(Regex::new(pattern).err(), Some(expected), "{pattern}");
    }
}
