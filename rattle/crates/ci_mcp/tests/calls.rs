//! Вызовы инструментов через сервер против записанных ответов живого оригинала.
//!
//! `calls.txt` устроен как `original.txt`. Время индексации и правки файлов в записи
//! заменено на `T` и `0`, `compressed_bytes` — на `0`: сжатого текста у порта нет.
//! Инструменты git, `health` и `get_stats` не записаны: см. DIFFERENCES.md.

mod common;

use ci_json::Json;
use ci_tools::ToolSpec;
use common::{Session, folder, serve};

const RECORD: &str = include_str!("calls.txt");
const ONE: &str = include_str!("tools_one.json");
const TWO: &str = include_str!("tools_two.json");

const APP: &str = "import os\n\n\nclass Service:\n    \"\"\"Служба.\"\"\"\n\n    def run(self, name: str) -> str:\n        return helper(name)\n\n\ndef helper(value):\n    # TODO: проверить \"кавычки\"\n    return os.path.join(\"a\", value)\n";

/// Те же файлы, по которым отвечал оригинал.
fn place(test: &str, alias: &str) -> String {
    let dir = folder(format!("{test}-{alias}").as_str());
    std::fs::remove_file(format!("{dir}/a.py")).unwrap();
    if alias == "one" {
        std::fs::create_dir(format!("{dir}/src")).unwrap();
        std::fs::write(format!("{dir}/src/app.py"), APP).unwrap();
        std::fs::write(format!("{dir}/README.md"), "# Readme\n\nhelper text\n").unwrap();
    } else {
        std::fs::write(format!("{dir}/b.py"), "def other():\n    pass\n").unwrap();
    }
    format!("{alias}={dir}")
}

/// Заменяет значения после `key` до знака `end`.
fn hide(text: &str, key: &str, end: &[char], value: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(key) {
        let from = at + key.len();
        out.push_str(&rest[..from]);
        out.push_str(value);
        rest = &rest[from..];
        rest = &rest[rest.find(end).unwrap()..];
    }
    out + rest
}

fn hide_time(text: &str) -> String {
    let text = hide(text, r#"indexed_at\":\""#, &['\\'], "T");
    let text = hide(&text, r#"indexed_at":""#, &['"'], "T");
    let text = hide(&text, r#"mtime\":"#, &[',', '}'], "0");
    hide(&text, r#"mtime":"#, &[',', '}'], "0")
}

#[test]
fn tool_answers_match_the_original() {
    let mut session: Option<Session> = None;
    let mut sessions = 0;
    let mut answers = 0;
    let mut last = "";
    for line in RECORD.lines() {
        if let Some(aliases) = line.strip_prefix("@ ") {
            sessions += 1;
            let mut places = Vec::new();
            for alias in aliases.split(' ') {
                places.push(place(format!("calls{sessions}").as_str(), alias));
            }
            session = Some(serve(&places));
        } else if let Some(text) = line.strip_prefix("> ") {
            last = text;
            session.as_mut().unwrap().send(text.as_bytes());
        } else if let Some(expected) = line.strip_prefix("< ") {
            let answer = session.as_mut().unwrap().receive().unwrap();
            assert_eq!(hide_time(&answer), expected, "{last}");
            answers += 1;
        }
    }
    assert_eq!((sessions, answers), (4, 186));
}

fn check_list(record: &str, aliases: &[&str]) {
    let mut places = Vec::new();
    for alias in aliases {
        places.push(place(format!("list{}", aliases.len()).as_str(), alias));
    }
    let mut session = serve(&places);
    session.ask(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#);
    let answer = session.ask(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#);
    let answer = Json::parse(&answer).unwrap();
    let tools = answer.get("result").unwrap().get("tools").unwrap();
    // Полноту набора git проверяет `ci_git`: здесь — только то, что он уже отдаёт.
    let git: Vec<ToolSpec> = ci_git::specs();
    let mut expected = Vec::new();
    for tool in Json::parse(record.trim()).unwrap().as_array().unwrap() {
        let name = tool.get("name").unwrap().as_str().unwrap();
        if !name.starts_with("git_") || git.iter().any(|spec: &ToolSpec| spec.name == name) {
            expected.push(tool.clone());
        }
    }
    assert_eq!(tools.to_text(), Json::Array(expected).to_text());
}

#[test]
fn the_served_list_matches_the_original() {
    check_list(ONE, &["one"]);
    check_list(TWO, &["one", "two"]);
}
