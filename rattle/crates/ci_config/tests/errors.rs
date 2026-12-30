//! Негодные файлы настроек: тексты ошибок записаны с оригинала 1.26.0.

use ci_config::{daemon, serve};
use ci_json::Json;

fn cases(name: &str) -> Vec<(String, String)> {
    let path = format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(path.as_str()).unwrap();
    let mut out = Vec::new();
    for case in Json::parse(text.as_str()).unwrap().as_array().unwrap() {
        let pair = case.as_array().unwrap();
        out.push((
            pair[0].as_str().unwrap().to_string(),
            pair[1].as_str().unwrap().to_string(),
        ));
    }
    out
}

#[test]
fn daemon_errors_match_the_original() {
    let cases = cases("bad_daemon.json");
    assert_eq!(cases.len(), 82);
    for (text, expected) in &cases {
        let error = daemon::parse(text.as_str()).expect_err(text.as_str());
        assert_eq!(&error, expected, "{text}");
    }
}

#[test]
fn serve_errors_match_the_original() {
    let cases = cases("bad_serve.json");
    assert_eq!(cases.len(), 37);
    let mut own = 0;
    for (text, expected) in &cases {
        let error = match serve::parse(text.as_str()) {
            Ok(config) => serve::validate(&config).expect_err(text.as_str()),
            Err(error) => error,
        };
        // Две ошибки намеренно другие: см. следующий тест.
        if text.contains("token = 5") || text.contains("['127.0.0.1', 1]") {
            assert_ne!(&error, expected, "{text}");
            own += 1;
            continue;
        }
        assert_eq!(&error, expected, "{text}");
    }
    assert_eq!(own, 2);
}

/// Место и причина в ошибке есть, а значения `token` нет, где бы ошибка ни нашлась.
#[test]
fn the_token_is_not_shown_in_errors() {
    for (text, place, reason) in [
        (
            "[me]\nip = '127.0.0.1'\ntoken = 7391\n",
            "line 3, column 9",
            "invalid type: integer, expected a string",
        ),
        (
            "[me]\ntoken = 73.91\n",
            "line 2, column 9",
            "invalid type: floating point, expected a string",
        ),
        (
            "[me]\ntoken = ['7391']\n",
            "line 2, column 9",
            "invalid type: sequence, expected a string",
        ),
        (
            "[me]\ntoken = \"7391\nip = '127.0.0.1'\n",
            "line 2",
            "invalid basic string",
        ),
        ("[me]\ntoken = 7391-x\n", "line 2", ""),
        ("[me]\nTOKEN: 7391\n", "line 2", ""),
        // Значение в несколько строк, ошибка на следующей.
        (
            "[me]\ntoken = \"\"\"a\n7391\\q\"\"\"\n",
            "line 3",
            "invalid escape sequence",
        ),
        (
            "[me]\ntoken = '7391'\ntoken = '7392'\n",
            "line 3",
            "duplicate key `token`",
        ),
        // Ошибка рядом с токеном.
        (
            "me = { ip = 5, token = '7391' }\n",
            "line 1, column 13",
            "invalid type: integer `5`, expected a string",
        ),
        (
            "me = { token = \"\"\"\n7391\"\"\", ip = 5 }\n",
            "line 2",
            "invalid type: integer `5`, expected a string",
        ),
        ("me = { token = '7391' }\n", "line 1", "missing field `ip`"),
        (
            "me = [5, '7391']\n",
            "line 1, column 7",
            "invalid type: integer `5`, expected a string",
        ),
        (
            "token = '7391'\nip = '127.0.0.1'\n",
            "line 1",
            "missing field `me`",
        ),
    ] {
        let error = serve::parse(text).unwrap_err();
        assert!(
            error.starts_with(&format!(
                "Ошибка парсинга serve.toml: TOML parse error at {place}"
            )),
            "{text}{error}"
        );
        assert!(error.contains(reason), "{text}{error}");
        assert!(!error.contains("739"), "{text}{error}");
    }
    // Остальные строки того же файла видны, как и раньше.
    let error = serve::parse(
        "[me]\nip = '127.0.0.1'\ntoken = '7391'\n[[paths]]\nalias = 'r'\nip = '10.0.0.1'\nport = 'x'\n",
    )
    .unwrap_err();
    assert_eq!(
        error,
        "Ошибка парсинга serve.toml: TOML parse error at line 7, column 8\n  |\n7 | port = 'x'\n  |        ^^^\ninvalid type: string \"x\", expected u16\n"
    );
}

/// Повторённая таблица — список таблиц; их может быть больше, чем полей у раздела.
#[test]
fn repeated_section_is_an_error_whatever_its_length() {
    for times in [1, 3, 40] {
        let error = daemon::parse("[[daemon]]\n".repeat(times).as_str()).unwrap_err();
        assert_eq!(
            error,
            "Ошибка парсинга daemon.toml: TOML parse error at line 1, column 1\n  |\n1 | [[daemon]]\n  | ^^^^^^^^^^\ninvalid type: map, expected a string\n"
        );
    }
}
