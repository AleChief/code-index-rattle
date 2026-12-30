//! Какие строки git считает правкой, если в файлах много одинаковых. Ожидания — ответы `git diff -U0` версии 2.43.

use ci_git::clock::Clock;
use ci_git::xdiff::{Algorithm, Options, changes};

/// Точка — строка, которой больше нигде нет, остальные знаки — строки из одного этого знака.
fn text(marks: &str, side: char) -> String {
    let mut out = String::new();
    for (index, mark) in marks.chars().enumerate() {
        match mark {
            '.' => out.push_str(&format!("{side}{index}\n")),
            _ => out.push_str(&format!("{mark}\n")),
        }
    }
    out
}

/// Сторона заголовка `@@`: пустая указывает на строку перед правкой.
fn range(sign: char, at: usize, len: usize) -> String {
    match len {
        0 => format!("{sign}{at},0"),
        1 => format!("{sign}{}", at + 1),
        _ => format!("{sign}{},{len}", at + 1),
    }
}

#[test]
fn repeated_lines_among_unique_ones() {
    let options = Options {
        algorithm: Algorithm::Myers,
        indent: true,
        context: 0,
        between: 0,
        bare_blank: false,
        clock: Clock::default(),
    };
    let cases = [
        ("}.", ".}}", "-0,0 +1,2 -2 +3,0"),
        ("}}.", ".}", "-0,0 +1 -2,2 +2,0"),
        (
            ".}.}}.}............",
            "}}}}}}}}",
            "-1 +0,0 -3 +1,0 -6 +3,0 -8,12 +5,4",
        ),
        (
            "}}}}}}}}}}}}}}}}",
            "....}................................}}.}.}}....}...}..}.}...}..}.}..}}}}.......}}.}......}..}.}}.....}.",
            "-0,0 +1,102 -2,15 +104",
        ),
        (
            "}.}}}...}}.}.}}.}..}....}.........}}}}..}..}..}......}......}......}...........}.........}}.............",
            ".}}}}}}}}}}}}}}}}",
            "-0,0 +1,15 -2 +16,0 -4,101 +17,0",
        ),
        (
            ".}..............................................................",
            "}}}}}}}}}}}}}}}}",
            "-1,64 +1,16",
        ),
        ("}}}}", ".}......", "-1,4 +1,8"),
        ("..}.............", "}}}}", "-1,2 +0,0 -4,13 +2,3"),
    ];
    for (old, new, expected) in cases {
        let found: Vec<String> = changes(
            text(old, 'a').as_bytes(),
            text(new, 'b').as_bytes(),
            &options,
        )
        .iter()
        .map(|change| {
            let old = range('-', change.at1, change.len1);
            format!("{old} {}", range('+', change.at2, change.len2))
        })
        .collect();
        assert_eq!(found.join(" "), expected, "{old} / {new}");
    }
}
