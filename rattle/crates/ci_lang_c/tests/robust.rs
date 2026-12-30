//! Любой ввод: ни паники, ни зависания, а границы записей остаются внутри файла.

use ci_base::types::ParseResult;

const LANGUAGES: [&str; 7] = ["bsl", "c", "cpp", "csharp", "php", "ruby", "swift"];

fn sample(language: &str) -> &'static str {
    match language {
        "bsl" => include_str!("cases/modules.bsl"),
        "c" => include_str!("cases/base.c"),
        "cpp" => include_str!("cases/classes.cpp"),
        "csharp" => include_str!("cases/members.cs"),
        "php" => include_str!("cases/mixed.php"),
        "ruby" => include_str!("cases/base.rb"),
        _ => include_str!("cases/patterns.swift"),
    }
}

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
            "{} {}-{}\n{source}",
            f.name,
            f.line_start,
            f.line_end
        );
        assert!(source.contains(f.body.as_str()));
    }
    for c in &result.classes {
        assert!(
            c.line_start >= 1 && c.line_start <= c.line_end && c.line_end <= last,
            "{} {}-{}\n{source}",
            c.name,
            c.line_start,
            c.line_end
        );
        assert!(source.contains(c.body.as_str()));
    }
    for c in &result.calls {
        assert!(c.line >= 1 && c.line <= last && !c.callee.is_empty());
    }
}

fn parse(language: &str, source: &str) {
    if let Some(result) = ci_lang_c::parse(language, source, "file") {
        // Swift, как и оригинал, сначала приводит CRLF к LF.
        let normalized = if language == "swift" {
            source.replace("\r\n", "\n")
        } else {
            source.to_string()
        };
        sane(&result, normalized.as_str());
    } else {
        panic!("{language}");
    }
}

fn boundary(source: &str, at: usize) -> usize {
    let mut i = at.min(source.len());
    while !source.is_char_boundary(i) {
        i -= 1;
    }
    i
}

#[test]
fn truncated_files() {
    for language in LANGUAGES {
        let source = sample(language);
        let mut i = 0;
        while i <= source.len() {
            if source.is_char_boundary(i) {
                parse(language, &source[..i]);
                parse(language, &source[i..]);
            }
            i += 1;
        }
    }
}

#[test]
fn damaged_files() {
    let junk = [
        "(",
        ")",
        "{",
        "}",
        "[",
        "]",
        "<",
        ">",
        "\"",
        "'",
        "`",
        "#",
        "&",
        "\\",
        "/*",
        "*/",
        "//",
        "\n",
        "\r\n",
        "\u{0}",
        "\u{feff}",
        "é",
        "漢",
        "😀",
        "$",
        "@",
        "$\"",
        "\"\"\"",
        "R\"(",
        "<<~A\n",
        "#if X\n",
        "#else\n",
        "#endif\n",
        "=>",
        "::",
        "end",
        "КонецПроцедуры",
        "|",
        ";",
        "?",
        "0x",
        "1e+",
        "%w(",
        "#{",
        "\\(",
    ];
    let mut random = Random {
        state: 0x9E37_79B9_7F4A_7C15,
    };
    for language in LANGUAGES {
        let source = sample(language);
        let mut round = 0;
        while round < 400 {
            let mut text = source.to_string();
            let mut edits = 1 + random.below(6);
            while edits > 0 {
                let from = boundary(text.as_str(), random.below(text.len() + 1));
                let to = boundary(text.as_str(), from + random.below(40)).max(from);
                let insert = junk[random.below(junk.len())];
                text = format!("{}{}{}", &text[..from], insert, &text[to..]);
                edits -= 1;
            }
            parse(language, text.as_str());
            round += 1;
        }
    }
}

#[test]
fn other_line_ends_and_marks() {
    for language in LANGUAGES {
        let source = sample(language);
        parse(language, source.replace('\n', "\r\n").as_str());
        parse(language, source.replace('\n', "\r").as_str());
        parse(language, format!("\u{feff}{source}").as_str());
        parse(language, "");
        parse(language, "\u{0}");
        parse(language, "\n\n\n");
    }
}

/// Глубокая вложенность и длинные однообразные куски: разбор обязан закончиться.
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
        "a<",
        "f(",
        "f(x) ",
        "f(x) {",
        "if (x) ",
        "x ? ",
        "a.b",
        "a::",
        "#if X\n",
        "#endif\n",
        "\"",
        "'",
        "/*",
        "$\"{",
        "\"\\(",
        "\"#{",
        "class A { ",
        "class A < B\n",
        "def f\n",
        "do |x|\n",
        "if x\n",
        "func f() { ",
        "function f() { ",
        "<?php ",
        "?>",
        "template <",
        "namespace A { ",
        "Если А Тогда ",
        "Процедура А() ",
        "Попытка ",
        "#Если А Тогда\n",
        "&А(",
        "int a, ",
        "operator ",
        "public ",
        "@",
        "<<A\n",
        "[[",
        "=> ",
        "x = ",
        "-> ",
    ];
    for language in LANGUAGES {
        for piece in pieces {
            parse(language, piece.repeat(20_000).as_str());
        }
    }
}

/// Тысячи вложенных объявлений: записи хранят свой текст целиком, поэтому без
/// предела вложенности память росла бы как квадрат размера файла.
#[test]
fn nested_declarations_take_bounded_memory() {
    let nested = [
        ("c", "int f() { ", "}"),
        ("cpp", "class A { void f() { ", "}};"),
        ("csharp", "class A { void F() { ", "}}"),
        ("php", "<?php function f() { ", "}"),
        ("ruby", "def f; ", " end;"),
        ("ruby", "def f = ", ""),
        ("swift", "func f() { ", "}"),
    ];
    for (language, open, close) in nested {
        let depth = 5_000;
        let source = format!("{} g(1) {}\n", open.repeat(depth), close.repeat(depth));
        let result = ci_lang_c::parse(language, source.as_str(), "file").expect("язык поддержан");
        let mut size = 0;
        for f in &result.functions {
            size += f.body.len();
        }
        for c in &result.classes {
            size += c.body.len();
        }
        assert!(!result.functions.is_empty(), "{language}");
        assert!(size <= 201 * source.len(), "{language}: {size}");
        // У `def f = g(1)` оригинал вызов не записывает.
        let lost = close.is_empty();
        assert!(
            lost || result.calls.iter().any(|c| c.callee == "g"),
            "{language}"
        );
    }
}

/// Повторы, на которых просмотр вперёд легко сделать квадратичным.
#[test]
fn repeated_headers_take_linear_time() {
    let pieces = [
        ("swift", "case let .a("),
        ("swift", "class A where "),
        ("swift", "subscript("),
        ("swift", "precedencegroup "),
        ("php", "class A extends B "),
        ("php", "include "),
        ("ruby", "require "),
        ("ruby", "def a = "),
        ("csharp", "@"),
        ("csharp", "class A where T : "),
    ];
    for (language, piece) in pieces {
        let prefix = if language == "php" { "<?php " } else { "" };
        parse(
            language,
            format!("{prefix}{}", piece.repeat(20_000)).as_str(),
        );
    }
}

/// Повторы, на которых от каждого токена легко дойти до конца файла либо до
/// начала цепочки. При квадратичном разборе это минуты.
#[test]
fn long_chains_take_linear_time() {
    let n = 100_000;
    let inputs = [
        (
            "bsl",
            format!("Процедура А()\nБ{}\nКонецПроцедуры", ".В()".repeat(n)),
        ),
        (
            "bsl",
            format!("Процедура А()\nБ{}\nКонецПроцедуры", "[1].В".repeat(n)),
        ),
        ("bsl", "Процедура Если()\n".repeat(n)),
        ("bsl", format!("А = \"{}", "\n#Если А\n".repeat(n))),
        ("ruby", "in ".repeat(n)),
        ("ruby", format!("{}{}", "\n".repeat(n), "a, ".repeat(n))),
        (
            "php",
            format!("<?php {}{}", "*\n".repeat(n), "{}\\A".repeat(n)),
        ),
        ("php", format!("<?php {}", "new class ".repeat(n))),
        ("php", format!("<?php {}", "function a():".repeat(n))),
        ("php", format!("<?php {}", "$a = {} ".repeat(n))),
        ("csharp", format!("$@\"{}", "\"".repeat(4 * n))),
        ("csharp", format!("$\"{}", "{".repeat(4 * n))),
        ("csharp", format!("#{}", "/*".repeat(4 * n))),
        ("csharp", format!("{}{{", "using ".repeat(n))),
        ("csharp", "(A)?.or ".repeat(n)),
        ("swift", "#".repeat(4 * n)),
        ("swift", "(/a".repeat(n)),
        ("swift", "#/a ".repeat(n)),
        ("cpp", format!("{}{}", "(*[]".repeat(n), ")".repeat(n))),
        ("c", format!("{}{}", "{".repeat(n), "if ".repeat(n))),
        (
            "c",
            format!("{}{}", "class A : public B {".repeat(n), ",".repeat(n)),
        ),
        ("cpp", "}operator ".repeat(n)),
        ("cpp", format!("{}a {}", "const ".repeat(n), "()".repeat(n))),
        (
            "cpp",
            format!("{}a {}", "const ".repeat(n), "(),".repeat(n)),
        ),
        ("ruby", "<class ".repeat(n)),
        (
            "php",
            format!("<?php {}{}", "new class(".repeat(n), ")".repeat(n)),
        ),
        ("swift", "{@".repeat(n)),
        ("swift", ".1".repeat(n)),
        ("swift", "@extension ".repeat(n)),
        (
            "c",
            format!("{}{}", "_Alignof(".repeat(2 * n), ")".repeat(2 * n)),
        ),
    ];
    let started = std::time::Instant::now();
    for (language, source) in inputs {
        parse(language, source.as_str());
    }
    assert!(started.elapsed().as_secs() < 30, "{:?}", started.elapsed());
}

/// Вложенность, на которой разбор C и C++ заходил бы в рекурсию: у теста стек
/// 2 МБ, переполнение роняет весь процесс.
#[test]
fn deep_declarations_keep_the_stack() {
    let n = 200_000;
    let inputs = [
        "M template <class T> ".repeat(n),
        "enum a : ".repeat(n),
        format!("{}int x{}", "a(".repeat(n), ")".repeat(n)),
        format!("{}int x{}", "T(*a)(".repeat(n), ")".repeat(n)),
        format!("void f({}int x{}) {{}}", "T(".repeat(n), ")".repeat(n)),
    ];
    for source in inputs {
        parse("c", source.as_str());
        parse("cpp", source.as_str());
    }
}

/// Тело, которое разбор видит дважды, удваивало бы работу на каждом уровне: 40
/// уровней — уже годы.
#[test]
fn nested_bodies_are_read_once() {
    let source = format!(
        "void h() {{{}f(1);{}}}",
        "T a = [] { ".repeat(40),
        "}, + ;".repeat(40)
    );
    parse("cpp", source.as_str());
}

/// Каждый `include` и `require` хранит свой аргумент целиком: без предела
/// вложенности файл на мегабайт занял бы десятки гигабайт.
#[test]
fn nested_imports_take_bounded_memory() {
    let n = 5_000;
    let inputs = [
        ("php", "<?php ", "${include a ", "}"),
        ("ruby", "", "require(", ")"),
    ];
    for (language, head, open, close) in inputs {
        let source = format!("{head}{}a{}", open.repeat(n), close.repeat(n));
        let result = ci_lang_c::parse(language, source.as_str(), "file").expect("язык поддержан");
        let mut size = 0;
        for import in &result.imports {
            size += import.module.as_ref().map_or(0, |text: &String| text.len());
        }
        assert!(size <= 40 * source.len(), "{language}: {size}");
        assert!(result.imports.len() >= 30, "{language}");
    }
}

/// `begin … end.a = 1`: левая часть вмещает все вложенные присваивания.
#[test]
fn nested_assignments_take_bounded_memory() {
    let n = 5_000;
    let source = format!("{}{}", "begin; ".repeat(n), "end.a = 1; ".repeat(n));
    let result = ci_lang_c::parse("ruby", source.as_str(), "file").expect("язык поддержан");
    let mut size = 0;
    for variable in &result.variables {
        size += variable.name.len();
    }
    assert!(size <= source.len(), "{size}");
}

/// Имя функции повторяет каждый её вызов, имя класса — каждый метод. Без предела
/// длины файл на сто килобайт занял бы сотни мегабайт.
#[test]
fn long_names_take_bounded_memory() {
    let n = 50_000;
    // Что до имени, кусок имени, что после, повторяемая запись, конец.
    let inputs = [
        ("c", "int ", "a", "() {", " a();", "}"),
        ("cpp", "class A<", "a,", "a> {", " void f(){}", "};"),
        ("csharp", "class A { void ", "a", "() {", " a();", "}}"),
        ("csharp", "class ", "a", " {", " void f(){}", "}"),
        ("php", "<?php function ", "a", "() {", " a();", "}"),
        ("php", "<?php class ", "a", " {", " function f(){}", "}"),
        ("ruby", "def ", "a", ";", " a();", " end"),
        ("ruby", "class ", "A::", "A;", " def f;end;", " end"),
        ("swift", "func ", "a", "() {", " a();", "}"),
        ("swift", "extension ", "a.", "a {", " func f(){}", "}"),
        ("bsl", "Процедура ", "А", "() ", " А();", " КонецПроцедуры"),
    ];
    for (language, before, name, after, unit, end) in inputs {
        let source = format!(
            "{before}{}{after}{}{end}",
            name.repeat(n / name.len()),
            unit.repeat(n / unit.len())
        );
        let result = ci_lang_c::parse(language, source.as_str(), "file").expect("язык поддержан");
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
        ("c", "~struct~a~{~int~b;~};\n~int~f(int~a)~{~g();~h();~}\n"),
        ("cpp", "~class~A~{~int~b;~};\n~int~f(int~a)~{~g();~h();~}\n"),
        ("csharp", "~class~A~{\n~~void~f(int~a)~{~g();~h();~}\n}\n"),
        (
            "php",
            "<?php\n~class~A~{\n~~function~f($a)~{~g();~h();~}\n}\n",
        ),
        ("swift", "~class~A~{\n~~func~f(a:~Int)~{~g()\n~h()~}\n}\n"),
    ];
    for (language, code) in samples {
        for space in WIDE_SPACES {
            let source = code.replace('~', &space.to_string());
            let Some(result) = ci_lang_c::parse(language, &source, "") else {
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
