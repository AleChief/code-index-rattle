//! Протокол против записанных ответов живого оригинала (bsl-indexer 1.29.1, stdio).
//!
//! `original.txt`: `@` — новый сеанс и его алиасы, `>` — строка клиента, `<` — ответ на неё.
//! Списки и результаты инструментов в записи заменены на `...`, версия сервера — на версию порта.

mod common;

use common::{Session, folder, serve};

const RECORD: &str = include_str!("original.txt");

/// Строки, на которые порт намеренно отвечает иначе, и его ответы, см. DIFFERENCES.md.
const DIFFERENT: [(&str, Option<&str>); 4] = [
    // Не JSON: оригинал молчит.
    (
        "{bad json}",
        Some(
            r#"{"jsonrpc":"2.0","error":{"code":-32700,"message":"Parse error: key must be a string at line 1 column 2"}}"#,
        ),
    ),
    (
        r#"{"jsonrpc":"2.0","id":15,"method":"ping"} {"jsonrpc":"2.0","id":16,"method":"ping"}"#,
        Some(
            r#"{"jsonrpc":"2.0","error":{"code":-32700,"message":"Parse error: trailing characters at line 1 column 43"}}"#,
        ),
    ),
    (
        r#"{"jsonrpc":"2.0","id":1E400,"method":"ping"}"#,
        Some(
            r#"{"jsonrpc":"2.0","error":{"code":-32700,"message":"Parse error: number out of range at line 1 column 27"}}"#,
        ),
    ),
    // Повтор ключа: порт берёт последнее значение, оригинал отвергает запрос.
    (
        r#"{"jsonrpc":"2.0","id":17,"id":18,"method":"ping"}"#,
        Some(r#"{"jsonrpc":"2.0","id":18,"result":{}}"#),
    ),
];

struct Step {
    line: String,
    answer: Option<String>,
}

fn check(name: &str, aliases: &str, steps: &[Step]) -> usize {
    let mut places = Vec::new();
    for alias in aliases.split(' ') {
        places.push(format!(
            "{alias}={}",
            folder(format!("original-{name}-{alias}").as_str())
        ));
    }
    let mut session: Session = serve(&places);
    let mut different = 0;
    for step in steps {
        let mut expected = step.answer.clone();
        for (line, answer) in DIFFERENT {
            if line == step.line {
                assert_ne!(expected.as_deref(), answer, "уже не отличается: {line}");
                expected = answer.map(|text: &str| text.to_string());
                different += 1;
            }
        }
        session.send(step.line.as_bytes());
        if expected.as_deref() == Some("...") {
            assert!(session.receive().is_some(), "{}", step.line);
        } else if expected.is_some() {
            assert_eq!(session.receive(), expected, "{}", step.line);
        } else {
            // Молчание видно по тому, что следующим придёт ответ на контрольную строку.
            let error = r#"{"jsonrpc":"2.0","error":{"code":-32600,"message":"Invalid request"}}"#;
            assert_eq!(session.ask("5"), error, "{}", step.line);
        }
    }
    assert_eq!(session.close(), Some(0));
    different
}

#[test]
fn answers_match_the_original() {
    let mut aliases = "";
    let mut steps: Vec<Step> = Vec::new();
    let mut sessions = 0;
    let mut lines = 0;
    let mut different = 0;
    // Последняя строка пуста: она завершает последний сеанс.
    for line in RECORD.split('\n') {
        if let Some(text) = line.strip_prefix("> ") {
            steps.push(Step {
                line: text.to_string(),
                answer: None,
            });
        } else if let Some(text) = line.strip_prefix("< ") {
            steps.last_mut().expect("ответ без строки").answer = Some(text.to_string());
        } else {
            if !steps.is_empty() {
                sessions += 1;
                lines += steps.len();
                different += check(format!("{sessions}").as_str(), aliases, &steps);
                steps.clear();
            }
            aliases = line.strip_prefix("@ ").unwrap_or("");
        }
    }
    assert_eq!((sessions, lines, different), (19, 453, DIFFERENT.len()));
}
