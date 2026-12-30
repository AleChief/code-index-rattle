//! Ожидания сняты с `toml` 0.8.23 и `toml_edit` 0.22.27, которые берёт оригинал.

use ci_json::Json;
use ci_toml::{EditError, Value, error_at, parse, parse_table, set_in_tables, to_text};

/// Разобрать и записать как JSON.
fn json(text: &str) -> String {
    match parse(text) {
        Ok(value) => value.to_text(),
        Err(message) => message,
    }
}

/// Место и текст ошибки без строки файла и указателя: `строка:столбец сообщение`.
fn refusal(text: &str) -> String {
    let message = match parse(text) {
        Ok(value) => return format!("принято: {}", value.to_text()),
        Err(message) => message,
    };
    let lines: Vec<&str> = message.split('\n').collect();
    let place = lines[0]
        .replace("TOML parse error at line ", "")
        .replace(", column ", ":");
    let mut out = place;
    for line in &lines[4..] {
        if !line.is_empty() {
            out.push_str(" | ");
            out.push_str(line);
        }
    }
    out
}

#[test]
fn reads_numbers() {
    let cases = [
        ("0", "0"),
        ("-0", "0"),
        ("+99", "99"),
        ("1_000", "1000"),
        ("0xDEAD_beef", "3735928559"),
        ("0o755", "493"),
        ("0b1101_0110", "214"),
        ("9223372036854775807", "9223372036854775807"),
        ("-9223372036854775808", "-9223372036854775808"),
        ("0x7fffffffffffffff", "9223372036854775807"),
        ("3.1415", "3.1415"),
        ("-0.01", "-0.01"),
        ("5e+22", "5e+22"),
        ("1e06", "1000000.0"),
        ("6.626e-3_4", "6.626e-34"),
        ("9_224.445_1", "9224.4451"),
        ("-0.0", "-0.0"),
        ("inf", "\"inf\""),
        ("+inf", "\"inf\""),
        ("-inf", "\"-inf\""),
        ("nan", "\"nan\""),
        ("-nan", "\"nan\""),
        ("true", "true"),
        ("false", "false"),
    ];
    for (text, expected) in cases {
        assert_eq!(
            json(format!("a = {text}").as_str()),
            format!("{{\"a\":{expected}}}"),
            "{text}"
        );
    }
}

#[test]
fn reads_dates_as_text() {
    let cases = [
        ("1979-05-27T07:32:00Z", "1979-05-27T07:32:00Z"),
        ("1979-05-27t07:32:00z", "1979-05-27T07:32:00Z"),
        ("1979-05-27 07:32:00", "1979-05-27T07:32:00"),
        (
            "1979-05-27T00:32:00.999999-07:00",
            "1979-05-27T00:32:00.999999-07:00",
        ),
        (
            "1979-05-27T00:32:00.120000+00:00",
            "1979-05-27T00:32:00.12+00:00",
        ),
        ("1979-05-27", "1979-05-27"),
        ("1979-05-27 # день", "1979-05-27"),
        ("07:32:00", "07:32:00"),
        ("23:59:60.1234567899", "23:59:60.123456789"),
        ("2000-02-29", "2000-02-29"),
    ];
    for (text, expected) in cases {
        let expected = format!("{{\"a\":\"{expected}\"}}");
        assert_eq!(json(format!("a = {text}").as_str()), expected, "{text}");
    }
}

#[test]
fn reads_strings() {
    let cases = [
        ("\"\"", ""),
        (
            "\"a\\tb\\n\\\"\\\\\\u00e9\\U0001F600\"",
            "a\tb\n\"\\é\u{1f600}",
        ),
        ("'C:\\Users\\x'", "C:\\Users\\x"),
        ("\"\"\"\nодин\nдва\"\"\"", "один\nдва"),
        ("\"\"\"\r\na\r\nb\"\"\"", "a\nb"),
        ("\"\"\"a \\\n\n   b\"\"\"", "a b"),
        ("\"\"\"a \\   \n  b\\\n \"\"\"", "a b"),
        ("\"\"\"\"два\"\" \"\"\"\"\"", "\"два\"\" \"\""),
        ("'''\n'это' ''\\n''''", "'это' ''\\n'"),
        ("''''''", ""),
        ("\"\"\"\"\"\"\"\"", "\"\""),
    ];
    for (text, expected) in cases {
        let value = parse(format!("a = {text}\n").as_str()).unwrap();
        assert_eq!(value.get("a").unwrap().as_str(), Some(expected), "{text}");
    }
}

#[test]
fn reads_tables() {
    let cases = [
        ("", "{}"),
        ("\u{feff}a = 1", "{\"a\":1}"),
        ("# комментарий", "{}"),
        ("b = 1\r\na = 2\r\n", "{\"b\":1,\"a\":2}"),
        (
            "a.b.c = 1\na.\"d e\" . 'f' = 2",
            "{\"a\":{\"b\":{\"c\":1},\"d e\":{\"f\":2}}}",
        ),
        (
            "1.2 = 3\n\"\" = 4\n-_ = 5",
            "{\"1\":{\"2\":3},\"\":4,\"-_\":5}",
        ),
        (
            "[a.b]\nx = 1\n[a]\ny = 2\n[ c . d ] # тут\n",
            "{\"a\":{\"b\":{\"x\":1},\"y\":2},\"c\":{\"d\":{}}}",
        ),
        (
            "[[p]]\nx = 1\n[p.q]\ny = 2\n[[p.r]]\n[[p.r]]\nz = 3\n[[p]]\n",
            "{\"p\":[{\"x\":1,\"q\":{\"y\":2},\"r\":[{},{\"z\":3}]},{}]}",
        ),
        (
            "a = {}\nb = { x = 1, y.z = [ 2 ], y.w = {v = 3} }",
            "{\"a\":{},\"b\":{\"x\":1,\"y\":{\"z\":[2],\"w\":{\"v\":3}}}}",
        ),
        (
            "a = [ # раз\n  1, # два\n\n  [\"x\", 2.5], {b = 1},\n]",
            "{\"a\":[1,[\"x\",2.5],{\"b\":1}]}",
        ),
        (
            "[a]\nb.c = 1\nb.d = 2\n[a.e]\nf = 3",
            "{\"a\":{\"b\":{\"c\":1,\"d\":2},\"e\":{\"f\":3}}}",
        ),
        // Порядок — по первому появлению, и у продолженных таблиц тоже.
        (
            "[b.x]\n[c]\n[b]\nk = 1",
            "{\"b\":{\"x\":{},\"k\":1},\"c\":{}}",
        ),
    ];
    for (text, expected) in cases {
        assert_eq!(json(text), expected, "{text}");
    }
}

#[test]
fn keeps_order_and_finds_keys_in_large_tables() {
    let mut text = String::new();
    for i in 0..2000 {
        text.push_str(format!("k{} = {}\n", 1999 - i, i).as_str());
    }
    let table = parse_table(text.as_str()).unwrap();
    assert_eq!(table.fields.len(), 2000);
    assert_eq!(table.fields[0].key.as_str(), "k1999");
    assert_eq!(table.position("k0"), Some(1999));
    assert_eq!(table.get("k1500").unwrap().item.value, Value::Int(499));
    assert_eq!(table.position("k2000"), None);
    for i in 0..40 {
        assert_eq!(table.position(format!("k{}", 1999 - i).as_str()), Some(i));
    }
    text.push_str("k1000 = 1\n");
    assert_eq!(
        refusal(text.as_str()),
        "2001:1 | duplicate key `k1000` in document root"
    );
}

#[test]
fn refuses_like_toml() {
    let cases = [
        ("a", "1:2 | expected `.`, `=`"),
        ("a =", "1:4"),
        ("a = 1 b", "1:7 | expected newline, `#`"),
        ("a = tru", "1:5 | invalid string | expected `\"`, `'`"),
        ("= 1", "1:1 | invalid key"),
        ("a = \"x", "1:7 | invalid basic string"),
        ("a = \"x\ny\"", "1:7 | invalid basic string"),
        (
            "a = \"\\x\"",
            "1:8 | invalid escape sequence | expected `b`, `f`, `n`, `r`, `t`, `u`, `U`, `\\`, `\"`",
        ),
        (
            "a = \"\\ud800\"",
            "1:8 | invalid unicode 4-digit hex code | value is out of range",
        ),
        ("a = 'x", "1:7 | invalid literal string"),
        ("a = \"\"\"x\"\"", "1:9 | invalid multiline basic string"),
        ("a = '''x", "1:9 | invalid multiline literal string"),
        ("a = 01", "1:6 | expected newline, `#`"),
        ("a = 1__2", "1:7 | invalid integer | expected digit"),
        ("a = _1", "1:5 | invalid integer | expected leading digit"),
        (
            "a = 1.",
            "1:7 | invalid floating-point number | expected digit",
        ),
        (
            "a = .5",
            "1:5 | invalid floating-point number | expected leading digit",
        ),
        ("a = 1e999", "1:5 | invalid floating-point number"),
        ("a = 0x", "1:7 | invalid hexadecimal integer"),
        (
            "a = 9223372036854775808",
            "1:5 | number too large to fit in target type",
        ),
        (
            "a = -9223372036854775809",
            "1:5 | number too small to fit in target type",
        ),
        (
            "a = 2023-02-29",
            "1:13 | invalid date-time | value is out of range",
        ),
        ("a = 24:00:00", "1:7 | expected newline, `#`"),
        ("a = 12:60:00", "1:8 | invalid time | value is out of range"),
        ("a = [1, 2", "1:10 | invalid array | expected `]`"),
        (
            "a = {b = 1, }",
            "1:11 | invalid inline table | expected `}`",
        ),
        (
            "a = {b = 1,\n c = 2}",
            "1:11 | invalid inline table | expected `}`",
        ),
        ("a = {b = 1, b = 2}", "1:6 | duplicate key `b`"),
        ("a = 1\na = 2", "2:1 | duplicate key `a` in document root"),
        ("[t]\na = 1\na = 2", "3:1 | duplicate key `a` in table `t`"),
        (
            "[a]\n[a]",
            "2:1 | invalid table header | duplicate key `a` in document root",
        ),
        (
            "[a.'']\n[a.'']",
            "2:1 | invalid table header | duplicate key `\"\"` in table `a`",
        ),
        (
            "[a]\n[[a]]",
            "2:1 | invalid table header | duplicate key `a` in document root",
        ),
        (
            "a = []\n[[a]]",
            "2:1 | invalid table header | duplicate key `a` in document root",
        ),
        (
            "a = 1\na.b = 2",
            "2:1 | dotted key `a` attempted to extend non-table type (integer)",
        ),
        (
            "a = {}\n[a.b]",
            "2:1 | invalid table header | dotted key `a` attempted to extend non-table type (inline table)",
        ),
        ("[a.b]\n[a]\nb.c = 1", "3:1 | duplicate key `b`"),
        ("[a", "1:3 | invalid table header | expected `.`, `]`"),
        (
            "[a] b",
            "1:5 | invalid table header | expected newline, `#`",
        ),
        ("[]", "1:2 | invalid key"),
        ("a = 1\u{0}", "1:6 | expected newline, `#`"),
        ("# \u{7f}", "1:3"),
    ];
    for (text, expected) in cases {
        assert_eq!(refusal(text), expected, "{text}");
    }
}

#[test]
fn shows_the_place_of_an_error() {
    assert_eq!(
        json("# первая\nпуть = 1"),
        "TOML parse error at line 2, column 1\n  |\n2 | путь = 1\n  | ^^\ninvalid key\n",
    );
    let mut text = String::new();
    for _ in 0..11 {
        text.push('\n');
    }
    text.push_str("a = \"имя\" x\r\nb = 1");
    assert_eq!(
        json(text.as_str()),
        "TOML parse error at line 12, column 11\n   |\n12 | a = \"имя\" x\r\n   |           ^\nexpected newline, `#`\n",
    );
}

#[test]
fn limits_nesting() {
    let nested = |open: &str, close: &str, times: usize| {
        let mut text = String::from("a = ");
        for _ in 0..times {
            text.push_str(open);
        }
        for _ in 0..times {
            text.push_str(close);
        }
        text
    };
    assert!(parse(nested("[", "]", 79).as_str()).is_ok());
    assert!(refusal(nested("[", "]", 80).as_str()).ends_with("| recursion limit exceeded"));
    assert!(refusal(nested("[", "]", 100_000).as_str()).ends_with("| recursion limit exceeded"));
    assert!(refusal(nested("{a=", "}", 100_000).as_str()).ends_with("| recursion limit exceeded"));
    let (open, close) = ("{a.a.a.a=".repeat(79), "}".repeat(79));
    assert!(parse(format!("a = {open}1{close}").as_str()).is_ok());

    let mut key = String::from("a");
    for _ in 0..78 {
        key.push_str(".a");
    }
    assert!(parse(format!("{key} = 1").as_str()).is_ok());
    assert_eq!(
        refusal(format!("{key}.a = 1").as_str()),
        "1:1 | recursion limit exceeded"
    );
    // Длинные ключи внутри встроенных таблиц: общая глубина тоже ограничена.
    let open = format!("{{{key} = ");
    assert!(
        refusal(nested(open.as_str(), "}", 70).as_str()).ends_with("| recursion limit exceeded")
    );
}

#[test]
fn keeps_places() {
    let text = "[daemon]\nport = \"60\" # хвост\n[[paths]]\npath = 1\n";
    let table = parse_table(text).unwrap();
    let daemon = &table.get("daemon").unwrap().item;
    assert_eq!(&text[daemon.start..daemon.end], "[daemon]\nport = \"60\"");
    let port = match &daemon.value {
        Value::Table(daemon) => daemon.get("port").unwrap(),
        other => panic!("{}", other.type_name()),
    };
    assert_eq!(&text[port.start..port.end], "port");
    // Так выглядит ошибка типа у крейта toml.
    assert_eq!(
        error_at(
            text,
            port.item.start,
            port.item.end,
            "invalid type: string \"60\", expected u16"
        ),
        "TOML parse error at line 2, column 8\n  |\n2 | port = \"60\" # хвост\n  |        ^^^^\ninvalid type: string \"60\", expected u16\n",
    );
    match &table.get("paths").unwrap().item.value {
        Value::Tables(paths) => {
            assert_eq!(&text[paths[0].start..paths[0].end], "[[paths]]\npath = 1")
        }
        other => panic!("{}", other.type_name()),
    }
}

const DAEMON: &str = "# Комментарий должен сохраниться
[daemon]
http_port = 8009

[[paths]]
path = \"/srv/repos/ut\"
alias = \"ut\"

[[paths]]
path = \"/srv/repos/foo\"
";

#[test]
fn write_language_back_inserts_into_matching_entry() {
    let text = set_in_tables(DAEMON, "paths", "path", "/srv/repos/ut", "language", "bsl");
    let expected = DAEMON.replace("alias = \"ut\"\n", "alias = \"ut\"\nlanguage = \"bsl\"\n");
    assert_eq!(text, Ok(Some(expected.clone())));
    let paths = parse(expected.as_str())
        .unwrap()
        .get("paths")
        .unwrap()
        .clone();
    let paths = paths.as_array().unwrap();
    assert_eq!(paths[0].get("language").unwrap().as_str(), Some("bsl"));
    assert!(paths[1].get("language").is_none());
}

#[test]
fn write_language_back_returns_none_when_no_match() {
    let text = "\n[[paths]]\npath = \"/srv/repos/other\"\n";
    let result = set_in_tables(
        text,
        "paths",
        "path",
        "/srv/repos/missing",
        "language",
        "bsl",
    );
    assert_eq!(result, Ok(None));
}

#[test]
fn edits_only_one_line() {
    let set = |text: &str| set_in_tables(text, "paths", "path", "/a", "language", "bsl");
    let cases = [
        (
            "[[paths]]\npath = '/a'",
            "[[paths]]\npath = '/a'\nlanguage = \"bsl\"\n",
        ),
        (
            "[[paths]]\r\npath = '/a' # x\r\n\r\n[z]\r\n",
            "[[paths]]\r\npath = '/a' # x\r\nlanguage = \"bsl\"\r\n\r\n[z]\r\n",
        ),
        (
            "[[paths]]\npath = '/a'\n# про z\n[z]\n",
            "[[paths]]\npath = '/a'\nlanguage = \"bsl\"\n# про z\n[z]\n",
        ),
        (
            "[[paths]]\npath = '/a'\n[paths.git]\nx = 1\n",
            "[[paths]]\npath = '/a'\nlanguage = \"bsl\"\n[paths.git]\nx = 1\n",
        ),
        (
            "[[paths]]\n# c\nlanguage = 'go' # d\npath = '/a'\n",
            "[[paths]]\n# c\nlanguage = \"bsl\" # d\npath = '/a'\n",
        ),
        (
            "[[paths]]\npath = 5\n[[paths]]\npath = '/a'\n[[paths]]\npath = '/a'\n",
            "[[paths]]\npath = 5\n[[paths]]\npath = '/a'\nlanguage = \"bsl\"\n[[paths]]\npath = '/a'\n",
        ),
    ];
    for (text, expected) in cases {
        assert_eq!(set(text), Ok(Some(expected.to_string())), "{text}");
    }
    assert_eq!(set("a = 1"), Err(EditError::NoList));
    assert_eq!(set("paths = [{path = '/a'}]"), Err(EditError::NotTables));
    assert_eq!(set("[paths]\npath = '/a'"), Err(EditError::NotTables));
    assert_eq!(
        set("[[paths]]\npath = '/a'\nlanguage.x = 1"),
        Err(EditError::KeyIsTable)
    );
    assert_eq!(set("a"), Err(EditError::Syntax(parse("a").unwrap_err())));
}

#[test]
fn writes_like_toml() {
    let cases = [
        ("{}", ""),
        (
            "{\"daemon\":{\"http_port\":0},\"cache_targets\":[{\"url\":\"http://127.0.0.1:8011\"}],\"paths\":[{\"path\":\"/a\",\"alias\":\"ut\",\"language\":\"bsl\"}]}",
            "[daemon]\nhttp_port = 0\n\n[[cache_targets]]\nurl = \"http://127.0.0.1:8011\"\n\n[[paths]]\npath = \"/a\"\nalias = \"ut\"\nlanguage = \"bsl\"\n",
        ),
        (
            "{\"t\":{\"x\":{\"y\":1}},\"e\":{},\"b c\":[1,1.0,true,[],{\"z\":\"\"}],\"l\":[]}",
            "\"b c\" = [1, 1.0, true, [], { z = \"\" }]\nl = []\n\n[t.x]\ny = 1\n\n[e]\n",
        ),
        (
            "{\"a\":\"C:\\\\x\",\"b\":\"it's \\\"x\\\"\"}",
            "a = 'C:\\x'\nb = \"\"\"it's \"x\"\"\"\"\n",
        ),
        (
            "{\"a\":\"x\\ny\",\"b\":\"\\u0001\\t\"}",
            "a = \"\"\"\nx\ny\"\"\"\nb = \"\\u0001\\t\"\n",
        ),
        (
            "{\"a\":1.5,\"b\":-0.0,\"c\":1e300,\"d\":2.0}",
            &format!("a = 1.5\nb = -0.0\nc = 1{}.0\nd = 2.0\n", "0".repeat(300)),
        ),
        (
            "{\"a\":\"C:\\\\x''y\",\"b\":\"x''\\n\\\\\",\"c\":\"\\\\'''\"}",
            "a = '''C:\\x''y'''\nb = '''\nx''\n\\'''\nc = \"\\\\'''\"\n",
        ),
    ];
    for (text, expected) in cases {
        let value = Json::parse(text).unwrap();
        assert_eq!(to_text(&value), Ok(expected.to_string()), "{text}");
    }
    let refused = [
        ("null", "unsupported unit type"),
        ("[1]", "unsupported rust type"),
        ("{\"a\":[null]}", "unsupported unit type"),
    ];
    for (text, expected) in refused {
        assert_eq!(
            to_text(&Json::parse(text).unwrap()),
            Err(expected.to_string()),
            "{text}"
        );
    }
}
