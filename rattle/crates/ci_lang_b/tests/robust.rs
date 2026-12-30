//! Любой ввод: ни паники, ни зависания, а границы записей остаются внутри файла.

use ci_base::types::ParseResult;

/// Язык, путь и пример кода, который портят тесты.
const SAMPLES: [(&str, &str, &str); 6] = [
    ("rust", "a.rs", include_str!("cases/rust.txt")),
    ("javascript", "a.js", include_str!("cases/javascript.txt")),
    (
        "javascript",
        "a.js",
        include_str!("cases/flow.javascript.txt"),
    ),
    ("typescript", "a.ts", include_str!("cases/typescript.txt")),
    ("typescript", "a.tsx", include_str!("cases/tsx.txt")),
    ("html", "a.html", include_str!("cases/html.txt")),
];

const JUNK: [&str; 48] = [
    "(", ")", "{", "}", "[", "]", "<", ">", "\"", "'", "`", "${", "/", "//", "/*", "*/", "\\",
    "=>", "=", ">=", ">>", "?", ":", ";", ",", "?.", "!", "#", "@", "r#\"", "\"#", "'a", "\n",
    "\r\n", "\u{0}", "\u{feff}", "é", "漢", "😀", "\u{2028}", "</", "/>", "<!--", "-->",
    "<script>", "async ", "fn ", "|",
];

/// Случайные числа без внешних крейтов (xorshift).
struct Random {
    state: u64,
}

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 7;
        self.state ^= self.state << 17;
        (self.state % (limit.max(1) as u64)) as usize
    }
}

fn sane(result: &ParseResult, source: &str) {
    let last = source.split('\n').count();
    assert_eq!(result.lines_total, source.lines().count());
    for f in &result.functions {
        assert!(
            f.line_start >= 1 && f.line_start <= f.line_end && f.line_end <= last,
            "{}",
            f.name
        );
        assert!(source.contains(f.body.as_str()));
    }
    for c in &result.classes {
        assert!(
            c.line_start >= 1 && c.line_start <= c.line_end && c.line_end <= last,
            "{}",
            c.name
        );
        assert!(source.contains(c.body.as_str()));
    }
    for c in &result.calls {
        assert!(c.line >= 1 && c.line <= last && !c.callee.is_empty());
    }
}

fn parse(language: &str, path: &str, source: &str) {
    match ci_lang_b::parse(language, source, path) {
        Some(result) => sane(&result, source),
        None => panic!("{language}"),
    }
}

fn boundary(source: &str, at: usize) -> usize {
    let mut i = at.min(source.len());
    while !source.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// Каждый кусок примера, оборванный в любом месте с любой стороны.
#[test]
fn truncated_files() {
    for (language, path, sample) in SAMPLES {
        for piece in sample.split("\n----\n") {
            for i in 0..=piece.len() {
                if piece.is_char_boundary(i) {
                    parse(language, path, &piece[..i]);
                    parse(language, path, &piece[i..]);
                }
            }
        }
    }
}

#[test]
fn damaged_files() {
    let mut random = Random {
        state: 0x9E37_79B9_7F4A_7C15,
    };
    for (language, path, sample) in SAMPLES {
        for _ in 0..400 {
            let mut text = sample.to_string();
            for _ in 0..1 + random.below(6) {
                let from = boundary(text.as_str(), random.below(text.len() + 1));
                let to = boundary(text.as_str(), from + random.below(40)).max(from);
                let insert = JUNK[random.below(JUNK.len())];
                text = format!("{}{}{}", &text[..from], insert, &text[to..]);
            }
            parse(language, path, text.as_str());
        }
    }
}

#[test]
fn other_line_ends_and_marks() {
    for (language, path, sample) in SAMPLES {
        parse(language, path, sample.replace('\n', "\r\n").as_str());
        parse(language, path, sample.replace('\n', "\r").as_str());
        parse(language, path, sample.replace('\n', " ").as_str());
        parse(language, path, format!("\u{feff}{sample}").as_str());
        for text in ["", "\u{0}", "\n\n\n", "\\", "\u{2028}", "é"] {
            parse(language, path, text);
        }
    }
}

/// Глубокая вложенность и длинные однообразные куски: у теста стек 2 МБ, разбор
/// обязан уложиться и закончиться. Полный перебор — `rattle/compare/ci_lang_b`, `deep`.
#[test]
fn deep_and_long_input() {
    let pieces = [
        "(",
        ")",
        "{",
        "}",
        "[",
        "<",
        ">",
        "a(",
        "a<",
        "a ",
        "a.b",
        "a::",
        "a?b:",
        "a?(b):",
        "x=>",
        "()=>{",
        "!",
        "- ",
        "await ",
        "new ",
        "if(a){}else ",
        "do ",
        "`${",
        "\"",
        "'",
        "/",
        "/*",
        "//\n",
        "<a>",
        "<a b={",
        "<a ",
        "</a>",
        "<li><ul>",
        "<script>",
        "<!--",
        "function f(){",
        "class A{m(){",
        "class A extends ",
        "type A=",
        "type A=B<",
        "A extends B?",
        "let a:()=>",
        "({a:",
        "fn f(){",
        "match a{b=>",
        "impl A{",
        "mod a{",
        "|a|",
        "&mut ",
        "dyn ",
        "a!{",
        "r#\"",
        "'a:",
        "where A:",
        "@a(",
        "import{",
    ];
    for (language, path, _) in SAMPLES {
        for piece in pieces {
            assert!(
                ci_lang_b::parse(language, piece.repeat(10_000).as_str(), path).is_some(),
                "{piece}"
            );
        }
    }
    let types = [
        "let a:b=>",
        "b=>",
        "?",
        "let a:component()c ",
        "component()c ",
        "{|a:",
        "Array<",
        "(a:",
        "(a):b=>",
        "a?(b):c=>",
        "=<T: A>(b:T):",
        "opaque type A:",
        "declare ",
        "declare export ",
        "component A(",
        "hook a(){",
    ];
    for piece in pieces.iter().chain(types.iter()) {
        for head in ["// @flow\n", "// @flow\nlet a:", "let a:b=c;"] {
            let source = format!("{head}{}", piece.repeat(10_000));
            assert!(ci_lang_b::parse("javascript", source.as_str(), "a.js").is_some());
        }
    }
}

/// Время растёт вместе с длиной, а не с её квадратом: минифицированный файл в
/// одну строку на 4 МБ обязан разобраться быстро.
#[test]
fn one_long_line() {
    let piece = "var a=b(1),c=function(d){return e?f/g:/h/.test(i)},j={k:l(2),m:[n,`o${p}`]};if(q)r(3);else s.t(4);";
    let source = piece.repeat(4 << 20 >> 7);
    let result =
        ci_lang_b::parse("javascript", source.as_str(), "a.min.js").expect("язык поддержан");
    assert_eq!(result.calls.len(), 5 * (4 << 20 >> 7));
}

/// Повторы, на которых каждый токен легко перечитать до конца файла. При
/// квадратичном разборе это минуты.
#[test]
fn unclosed_repeats_take_linear_time() {
    let inputs = [
        ("mod a {".repeat(250), "::".repeat(400_000)),
        (String::new(), "]fn f(".repeat(60_000)),
        (String::new(), ";fn f(a: B".repeat(60_000)),
    ];
    let name_calls = format!("{}{}", "é".repeat(200_000), "()".repeat(200_000));
    let started = std::time::Instant::now();
    for (head, tail) in inputs {
        parse("rust", "a.rs", format!("{head}{tail}").as_str());
    }
    parse("typescript", "a.ts", name_calls.as_str());
    assert!(started.elapsed().as_secs() < 30, "{:?}", started.elapsed());
}

/// Имя функции повторяет каждый её вызов, имя класса — каждый метод. Без предела
/// длины файл на сто килобайт занял бы сотни мегабайт.
#[test]
fn long_names_take_bounded_memory() {
    let n = 50_000;
    // Что до имени, кусок имени, что после, повторяемая запись, конец.
    let inputs = [
        ("rust", "fn ", "a", "() {", " a();", "}"),
        ("rust", "impl A<", "a::", "a> {", " fn f(){}", "}"),
        ("javascript", "function ", "a", "() {", " a();", "}"),
        ("javascript", "class ", "a", " {", " f(){}", "}"),
        (
            "javascript",
            "import {b} from \"a\"; /** ",
            "a",
            " */ const ",
            "a=()=>1,",
            "b=1;",
        ),
        ("typescript", "interface ", "a", " {", " f();", "}"),
    ];
    for (language, before, name, after, unit, end) in inputs {
        let source = format!(
            "{before}{}{after}{}{end}",
            name.repeat(n / name.len()),
            unit.repeat(n / unit.len())
        );
        let result = ci_lang_b::parse(language, source.as_str(), "file").expect("язык поддержан");
        let mut size = 0;
        for f in &result.functions {
            size += f
                .qualified_name
                .as_ref()
                .map_or(0, |text: &String| text.len());
            size += f.docstring.as_ref().map_or(0, |text: &String| text.len());
        }
        for call in &result.calls {
            size += call.caller.len();
        }
        for import in &result.imports {
            size += import.module.as_ref().map_or(0, |text: &String| text.len());
        }
        let records = result.functions.len() + result.calls.len() + result.imports.len();
        assert!(records > 2_000, "{language} {before}: {records}");
        assert!(size <= 200 * source.len(), "{language} {before}: {size}");
    }
}

#[test]
fn long_import_path_is_not_repeated() {
    let source = format!(
        "import {{{}}} from \"{}\";",
        "a,".repeat(20_000),
        "é".repeat(20_000)
    );
    let result = ci_lang_b::parse("javascript", source.as_str(), "file").expect("язык поддержан");
    assert_eq!(result.imports.len(), 20_000);
    for import in &result.imports {
        assert!(
            import
                .module
                .as_ref()
                .is_some_and(|text: &String| text.len() <= 200)
        );
    }
}

/// Пробелы вне ASCII, которые попадают в файлы из браузера и текстовых редакторов.
const WIDE_SPACES: [char; 12] = [
    '\u{A0}', '\u{85}', '\u{1680}', '\u{180E}', '\u{2002}', '\u{200B}', '\u{2028}', '\u{2029}',
    '\u{202F}', '\u{2060}', '\u{3000}', '\u{FEFF}',
];

/// Такой пробел (на месте `~`) отделяет слова, а не продолжает имя: раньше класс или
/// функция после него терялись.
#[test]
fn wide_spaces_separate_words() {
    let samples = [
        ("rust", "a.rs", "~struct~A;\n~fn~f(a:~u8)~{~g();~h();~}\n"),
        (
            "javascript",
            "a.js",
            "~class~A~{}\n~function~f(a,~b)~{~g();~h();~}\n",
        ),
        (
            "typescript",
            "a.ts",
            "~class~A~{}\n~function~f(a:~B)~{~g();~h();~}\n",
        ),
    ];
    for (language, path, code) in samples {
        for space in WIDE_SPACES {
            let source = code.replace('~', &space.to_string());
            let Some(result) = ci_lang_b::parse(language, &source, path) else {
                panic!("{language}");
            };
            let functions: Vec<&str> = result.functions.iter().map(|f| f.name.as_str()).collect();
            let calls: Vec<&str> = result.calls.iter().map(|c| c.callee.as_str()).collect();
            let classes = result.classes.len();
            assert_eq!(functions, ["f"], "{language} {space:?}");
            assert_eq!(calls, ["g", "h"], "{language} {space:?}");
            assert_eq!(classes, 1, "{language} {space:?}");
        }
    }
}
