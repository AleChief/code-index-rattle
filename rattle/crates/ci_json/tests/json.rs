//! Ожидания сняты с serde_json 1.0.157, которую берёт оригинал. Порядок полей — как
//! с `preserve_order`.

use ci_json::Json;

/// Разобрать и напечатать обратно.
fn echo(text: &str) -> String {
    match Json::parse(text) {
        Ok(value) => value.to_text(),
        Err(error) => error.describe(text),
    }
}

#[test]
fn prints_like_serde_json() {
    let cases = [
        ("null", "null"),
        (" [ true , false ] ", "[true,false]"),
        ("[]", "[]"),
        ("{}", "{}"),
        ("{\"b\":1,\"a\":{\"c\":[]}}", "{\"b\":1,\"a\":{\"c\":[]}}"),
        ("[1,[2,[3]],{\"x\":[{}]}]", "[1,[2,[3]],{\"x\":[{}]}]"),
        ("9223372036854775807", "9223372036854775807"),
        ("-9223372036854775808", "-9223372036854775808"),
        ("-0", "-0.0"),
        ("0", "0"),
        ("1.0", "1.0"),
        ("1e300", "1e+300"),
        ("1e15", "1000000000000000.0"),
        ("1e16", "1e+16"),
        ("0.00001", "0.00001"),
        ("0.000001", "1e-6"),
        ("1.25e-7", "1.25e-7"),
        ("0.1", "0.1"),
        ("5e-324", "5e-324"),
        ("1.7976931348623157e308", "1.7976931348623157e+308"),
        ("1e-400", "0.0"),
        ("0e99999999999", "0.0"),
        // Ровно посередине двух кратчайших записей: чётная последняя цифра.
        ("2.98023223876953125e-8", "2.9802322387695312e-8"),
        ("5.9604644775390625e-8", "5.960464477539063e-8"),
        ("562949953421312.25", "562949953421312.2"),
    ];
    for (text, expected) in cases {
        assert_eq!(echo(text), expected, "{text}");
    }
}

#[test]
fn prints_strings_like_serde_json() {
    let cases = [
        ("\"\\u0041\\/\\\\\\\"\"", "\"A/\\\\\\\"\""),
        ("\"\\b\\f\\n\\r\\t\"", "\"\\b\\f\\n\\r\\t\""),
        ("\"\\u0000\\u001f\\u007f\"", "\"\\u0000\\u001f\u{7f}\""),
        ("\"\\ud83d\\ude00\"", "\"\u{1f600}\""),
        ("\"\u{2028}я\"", "\"\u{2028}я\""),
    ];
    for (text, expected) in cases {
        assert_eq!(echo(text), expected, "{text}");
    }
    assert_eq!(Json::Float(f64::NAN).to_text(), "null");
    assert_eq!(Json::Float(f64::INFINITY).to_text(), "null");
}

#[test]
fn reports_errors_like_serde_json() {
    let cases = [
        ("", "EOF while parsing a value at line 1 column 0"),
        ("  ", "EOF while parsing a value at line 1 column 2"),
        ("nul", "EOF while parsing a value at line 1 column 3"),
        ("nulL", "expected ident at line 1 column 4"),
        ("[1,]", "trailing comma at line 1 column 4"),
        ("[1 2]", "expected `,` or `]` at line 1 column 4"),
        ("[1", "EOF while parsing a list at line 1 column 2"),
        ("{\"a\":1,}", "trailing comma at line 1 column 8"),
        ("{\"a\" 1}", "expected `:` at line 1 column 6"),
        ("{a:1}", "key must be a string at line 1 column 2"),
        ("{\"a\":1 \"b\"}", "expected `,` or `}` at line 1 column 8"),
        ("{\"a\":1", "EOF while parsing an object at line 1 column 6"),
        ("{} {}", "trailing characters at line 1 column 4"),
        ("01", "invalid number at line 1 column 2"),
        ("-", "EOF while parsing a value at line 1 column 1"),
        ("+1", "expected value at line 1 column 1"),
        ("1.", "EOF while parsing a value at line 1 column 2"),
        ("1.e5", "invalid number at line 1 column 3"),
        ("1e", "EOF while parsing a value at line 1 column 2"),
        ("1e400", "number out of range at line 1 column 5"),
        ("NaN", "expected value at line 1 column 1"),
        ("\"a", "EOF while parsing a string at line 1 column 2"),
        ("\"\\x\"", "invalid escape at line 1 column 3"),
        ("\"\\u12\"", "EOF while parsing a string at line 1 column 6"),
        ("\"\\u12zz\"", "invalid escape at line 1 column 7"),
        (
            "\"\\ud800\"",
            "unexpected end of hex escape at line 1 column 8",
        ),
        (
            "\"\\ud800\\u0041\"",
            "lone leading surrogate in hex escape at line 1 column 13",
        ),
        (
            "\"\\udc00\"",
            "lone leading surrogate in hex escape at line 1 column 7",
        ),
        (
            "\"a\nb\"",
            "control character (\\u0000-\\u001F) found while parsing a string at line 2 column 0",
        ),
        ("[\n1,\n x]", "expected value at line 3 column 2"),
        ("\u{feff}1", "expected value at line 1 column 1"),
    ];
    for (text, expected) in cases {
        assert_eq!(echo(text), expected, "{text:?}");
    }
}

#[test]
fn offset_points_at_the_byte() {
    let at = |text: &str| Json::parse(text).unwrap_err().offset;
    assert_eq!(at("[1,x]"), 3);
    assert_eq!(at("[1,"), 3);
    assert_eq!(at("[\"я\",x]"), 6);
}

#[test]
fn nesting_is_limited() {
    for (open, close) in [("[", "]"), ("{\"a\":", "}")] {
        let inner = if open == "[" { "" } else { "1" };
        let nested =
            |depth: usize| format!("{}{}{}", open.repeat(depth), inner, close.repeat(depth));
        assert!(Json::parse(&nested(127)).is_ok());
        let error = Json::parse(&nested(128)).unwrap_err();
        assert_eq!(error.message, "recursion limit exceeded");
        assert_eq!(error.offset, 127 * open.len());
        assert!(Json::parse(&open.repeat(1_000_000)).is_err());
    }
}

#[test]
fn printing_does_not_use_the_call_stack() {
    let mut value = Json::Null;
    for _ in 0..5_000 {
        value = Json::Array(vec![value]);
    }
    assert_eq!(value.to_text().len(), 10_004);
}

#[test]
fn a_repeated_key_keeps_its_place_and_takes_the_last_value() {
    assert_eq!(echo("{\"a\":1,\"b\":2,\"a\":3}"), "{\"a\":3,\"b\":2}");
    let mut fields: Vec<String> = (0..100_000).map(|i| format!("\"k{i}\":{i}")).collect();
    fields.push("\"k7\":-1".to_string());
    let value = Json::parse(&format!("{{{}}}", fields.join(","))).unwrap();
    assert_eq!(value.as_object().unwrap().len(), 100_000);
    assert_eq!(value.get("k7"), Some(&Json::Int(-1)));
}

#[test]
fn sorts_keys_like_a_serde_json_value() {
    let mut value =
        Json::parse("{\"b\":[{\"z\":1,\"a\":2}],\"я\":0,\"B\":{\"aa\":1,\"a\":2}}").unwrap();
    value.sort_keys();
    let expected = "{\"B\":{\"a\":2,\"aa\":1},\"b\":[{\"a\":2,\"z\":1}],\"я\":0}";
    assert_eq!(value.to_text(), expected);
}

/// `serde_json` различает `u64`, у порта целое вне `i64` — `Float` (DIFFERENCES.md).
#[test]
fn an_integer_outside_i64_becomes_a_float() {
    assert_eq!(
        Json::parse("9223372036854775808"),
        Ok(Json::Float(9223372036854775808.0))
    );
    assert_eq!(
        Json::parse("-9223372036854775809"),
        Ok(Json::Float(-9223372036854775808.0))
    );
    assert_eq!(echo("18446744073709551615"), "1.8446744073709552e+19");
}

/// Обрывки и порча настоящего текста не роняют разбор.
#[test]
fn never_panics_on_damaged_text() {
    let text = "{\"a\":[1,-2.5e+3,\"\\ud83d\\ude00я\\n\",true,null],\"b\":{\"\":\"\"}}";
    let characters: Vec<char> = text.chars().collect();
    for i in 0..characters.len() {
        let head: String = characters[..i].iter().collect();
        assert!(Json::parse(&head).is_err());
        for damage in ['"', '\\', '{', ']', ',', '0', '\0', 'я', '-', 'e', '.'] {
            let mut damaged = characters.clone();
            damaged[i] = damage;
            let damaged: String = damaged.iter().collect();
            if let Ok(value) = Json::parse(&damaged) {
                assert_eq!(Json::parse(&value.to_text()), Ok(value));
            }
        }
    }
}
