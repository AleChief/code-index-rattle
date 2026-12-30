//! Любой ввод: ни паники, ни зависания, а границы записей остаются внутри файла.

use ci_base::types::ParseResult;

/// Язык, путь и пример кода, который портят тесты.
const SAMPLES: [(&str, &str, &str); 3] = [
    ("python", "a.py", include_str!("cases/python.txt")),
    ("go", "a.go", include_str!("cases/go.txt")),
    ("java", "a.java", include_str!("cases/java.txt")),
];

const JUNK: [&str; 46] = [
    "(", ")", "{", "}", "[", "]", "<", ">", "\"", "'", "`", "\"\"\"", "'''", "/*", "*/", "//", "#",
    "\\", "\\\n", ":", ":=", ";", ",", "->", "::", "...", "@", "f\"", "f'''{", "rb'", "\n", "\r\n",
    "\t", "\u{0}", "\u{feff}", "é", "漢", "😀", "\u{2028}", "def ", "class ", "func ", "type ",
    "case ", "lambda ", "import ",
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
    match ci_lang_a::parse(language, source, path) {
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
        for _ in 0..600 {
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
/// обязан уложиться и закончиться.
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
        "a,",
        "a::",
        "a->",
        "f(1).",
        "[*f(",
        "f\"{",
        "f'{",
        "\"",
        "'",
        "`",
        "\"\"\"",
        "/*",
        "/* */",
        "//\n",
        "#\n",
        "\\\n",
        "\n",
        "@",
        "@a(",
        "@a\n",
        "lambda a:",
        "type(a).b = 1\n",
        "type a[",
        "print(1, *f(",
        "if x:",
        "def f(): ",
        "def f(a",
        "class A(b",
        "match x:\n",
        "case A(",
        "from . ",
        "import a.",
        "class A{void f(){",
        "enum A{B(){",
        "new A(){",
        "record a(",
        "public ",
        "yield (",
        "if (a) ",
        "func f(){",
        "func(){",
        "func(",
        "a[b](",
        "map[",
        "struct{",
        "interface{",
        "x{",
        "x:=",
        "for range ",
        "var (\n",
        "const (a\n",
        "static int a = 1,",
        "/** */int f();",
    ];
    for (language, path, _) in SAMPLES {
        for piece in pieces {
            assert!(
                ci_lang_a::parse(language, piece.repeat(10_000).as_str(), path).is_some(),
                "{piece}"
            );
        }
    }
}

/// Время растёт вместе с длиной, а не с её квадратом: файл в одну строку на 4 МБ
/// обязан разобраться быстро.
#[test]
fn one_long_line() {
    let piece = "x = [a(1), {b.c(2): d[e](*f(3))}, lambda g: h(i), f'{j(4)}', *k(5).l]; ";
    let count = 60_000;
    let result = ci_lang_a::parse("python", piece.repeat(count).as_str(), "a.py");
    assert_eq!(result.map(|r| r.calls.len()), Some(6 * count));
}

/// Отступы Python: каждая строка глубже предыдущей.
#[test]
fn deep_indentation() {
    for header in ["if x:", "def f():", "class A:", "match x:"] {
        let mut source = String::new();
        for depth in 0..600 {
            source.push_str(" ".repeat(depth).as_str());
            source.push_str(header);
            source.push('\n');
        }
        parse("python", "a.py", source.as_str());
    }
}

#[test]
fn other_languages_are_not_ours() {
    assert!(ci_lang_a::parse("rust", "fn a() {}", "a.rs").is_none());
}

/// Имя функции повторяет каждый её вызов, имя класса — каждый метод. Без предела
/// длины файл на сто килобайт занял бы сотни мегабайт.
#[test]
fn long_names_take_bounded_memory() {
    let n = 50_000;
    // Что до имени, кусок имени, что после, повторяемая запись, конец.
    let inputs = [
        ("python", "def ", "a", "():\n", " a()\n", ""),
        ("python", "class ", "a", ":\n", " def f():0\n", ""),
        ("python", "from ", "a.", "a import ", "a,", "a"),
        ("java", "class A { void ", "a", "() {", " a();", "}}"),
        ("java", "class ", "a", " {", " void f(){}", "}"),
        ("go", "func ", "a", "() {", " a();", "}"),
    ];
    for (language, before, name, after, unit, end) in inputs {
        let source = format!(
            "{before}{}{after}{}{end}",
            name.repeat(n / name.len()),
            unit.repeat(n / unit.len())
        );
        let result = ci_lang_a::parse(language, source.as_str(), "file").expect("язык поддержан");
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

/// Длинное имя через точки, за которым не объявление: перечитывать его с каждой
/// точки нельзя.
#[test]
fn long_type_name_is_read_once() {
    let started = std::time::Instant::now();
    for name in ["a.", "a<b>.", "a.@b "] {
        let source = format!("class A {{ {}goto; void f() {{}} }}", name.repeat(200_000));
        parse("java", "A.java", source.as_str());
    }
    let modifiers = format!("enum A {{ - {}", "transient ".repeat(400_000));
    parse("java", "A.java", modifiers.as_str());
    assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
    let result = ci_lang_a::parse("java", "class A { a.b.f() { g(); } }", "A.java");
    assert_eq!(result.map(|r| r.functions.len()), Some(1));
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
        (
            "python",
            "a.py",
            "class~A:\n    pass\ndef~f(a,~b):\n    g(a)~\n    h(~b)\n",
        ),
        (
            "go",
            "a.go",
            "package a\n~type~A~struct~{}\n~func~f(a~int)~{~g();~h()~}\n",
        ),
        (
            "java",
            "a.java",
            "~class~A~{\n~~void~f(int~a)~{~g();~h();~}\n}\n",
        ),
    ];
    for (language, path, code) in samples {
        for space in WIDE_SPACES {
            let source = code.replace('~', &space.to_string());
            let Some(result) = ci_lang_a::parse(language, &source, path) else {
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
