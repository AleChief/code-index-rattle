//! Короткие отрывки, на которых прежняя версия порта ошибалась: найдены на
//! новых проектах при сверке. В `cases/fixes.*.snippets` отрывки разделены
//! строкой `---`, после строки `=>` стоит разбор, напечатанный оригиналом
//! (`rattle/compare/ci_lang_c/expected.py`). В `cases/better.*.snippets` —
//! отрывки, где оригинал отвечает неверно, и там стоит разбор порта;
//! каждое такое место описано в `DIFFERENCES.md`.

mod common;

use common::check;

fn check_all(language: &str, extension: &str, text: &str, least: usize) {
    let mut count = 0;
    for part in text.split("\n---\n") {
        let Some(middle) = part.find("\n=>\n") else {
            panic!("нет строки «=>»: {part}");
        };
        let source = &part[..middle + 1];
        let expected = part[middle + 4..].trim_end_matches('\n');
        let name = format!("отрывок.{extension}: {source}");
        check(language, name.as_str(), source, expected);
        count += 1;
    }
    assert!(count >= least, "отрывков {count}");
}

#[test]
fn c_snippets_match_the_original() {
    check_all("c", "c", include_str!("cases/fixes.c.snippets"), 120);
}

#[test]
fn cpp_snippets_match_the_original() {
    check_all("cpp", "cpp", include_str!("cases/fixes.cpp.snippets"), 280);
}

#[test]
fn csharp_snippets_match_the_original() {
    check_all("csharp", "cs", include_str!("cases/fixes.cs.snippets"), 25);
}

#[test]
fn ruby_snippets_match_the_original() {
    check_all("ruby", "rb", include_str!("cases/fixes.rb.snippets"), 30);
}

#[test]
fn php_snippets_match_the_original() {
    check_all("php", "php", include_str!("cases/fixes.php.snippets"), 30);
}

/// Числа Ruby, строки C# с выражениями внутри, вызов макроса с приведением типа: поломки в этих местах прочие примеры
/// не замечали.
#[test]
fn edge_snippets_match_the_original() {
    check_all("cpp", "cpp", include_str!("cases/edges.cpp.snippets"), 1);
    check_all("ruby", "rb", include_str!("cases/edges.rb.snippets"), 1);
    check_all("csharp", "cs", include_str!("cases/edges.cs.snippets"), 3);
}

#[test]
fn swift_snippets_match_the_original() {
    check_all(
        "swift",
        "swift",
        include_str!("cases/fixes.swift.snippets"),
        345,
    );
}

/// Начала и концы отрывков: порт не падает ни на одном.
#[test]
fn cut_snippets_do_not_panic() {
    let files = [
        ("c", include_str!("cases/fixes.c.snippets")),
        ("cpp", include_str!("cases/fixes.cpp.snippets")),
        ("csharp", include_str!("cases/fixes.cs.snippets")),
        ("ruby", include_str!("cases/fixes.rb.snippets")),
        ("php", include_str!("cases/fixes.php.snippets")),
        ("swift", include_str!("cases/fixes.swift.snippets")),
        ("c", include_str!("cases/better.c.snippets")),
        ("cpp", include_str!("cases/better.cpp.snippets")),
        ("csharp", include_str!("cases/better.cs.snippets")),
        ("ruby", include_str!("cases/better.rb.snippets")),
        ("php", include_str!("cases/better.php.snippets")),
        ("swift", include_str!("cases/better.swift.snippets")),
    ];
    for (language, text) in files {
        for part in text.split("\n---\n") {
            let Some(end) = part.find("\n=>\n") else {
                continue;
            };
            let source = &part[..end];
            for i in 0..source.len() {
                if source.is_char_boundary(i) {
                    assert!(ci_lang_c::parse(language, &source[..i], "a").is_some());
                    assert!(ci_lang_c::parse(language, &source[i..], "a").is_some());
                }
            }
        }
    }
}

#[test]
fn the_port_is_right_where_the_original_is_not() {
    check_all("c", "c", include_str!("cases/better.c.snippets"), 15);
    check_all("cpp", "cpp", include_str!("cases/better.cpp.snippets"), 166);
    check_all("csharp", "cs", include_str!("cases/better.cs.snippets"), 10);
    check_all("ruby", "rb", include_str!("cases/better.rb.snippets"), 55);
    check_all("php", "php", include_str!("cases/better.php.snippets"), 2);
    check_all(
        "swift",
        "swift",
        include_str!("cases/better.swift.snippets"),
        48,
    );
}
