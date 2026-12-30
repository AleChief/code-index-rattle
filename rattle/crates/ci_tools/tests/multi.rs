//! Как набор репозиториев спрашивает `get_object_structure`: этот инструмент живёт в
//! другом крейте и узнаёт о наборе только из аргументов.

use ci_json::Json;
use ci_tools::Limits;
use ci_tools::multi::Search;
use ci_tools::remote::{Request, Response};

fn json(text: &str) -> Json {
    Json::parse(text).unwrap()
}

fn search(tool: &str, args: &str) -> Search {
    Search::new(tool, &json(args), &Limits::standard()).unwrap()
}

const OBJECT: &str = "get_object_structure";
const ASKED: &str = r#"{"repos":["a","b"],"name_like":"x","limit":5}"#;

#[test]
fn object_tool_learns_that_it_is_in_a_set() {
    let mut set = search(OBJECT, ASKED);
    let args = set.next("a").unwrap();
    assert_eq!(args.get("repos").unwrap().to_text(), r#"["a"]"#);
    assert_eq!(args.get("limit"), Some(&Json::Int(5)));
    set.add(
        "a",
        json(r#"{"result":{"results":[{"name":"1"},{"name":"2"}]}}"#),
    );
    let args = set.next("b").unwrap();
    assert_eq!(args.get("repos").unwrap().to_text(), r#"["b"]"#);
    assert_eq!(args.get("limit"), Some(&Json::Int(3)));
    let other = search("grep_code", r#"{"repos":["a"],"regex":"x"}"#).next("a");
    assert!(other.unwrap().get("repos").is_none());
}

/// Между машинами `repos` не ходит: сервер отклоняет такой запрос. Пометку ставит он сам.
#[test]
fn mark_does_not_travel() {
    let mut set = search(OBJECT, ASKED);
    let args = set.next("a").unwrap();
    let sent = set.request(args, 1000);
    assert!(sent.args.get("repos").is_none());
    let received = Request::from_json(&sent.to_json()).unwrap();
    let own = received.own_args();
    assert_eq!(own.get("repos").unwrap().to_text(), r#"["a"]"#);
    assert_eq!(own.get("limit"), Some(&Json::Int(5)));
}

/// Байт на второй репозиторий остаётся столько, будто `_meta` первого ещё в ответе.
#[test]
fn service_fields_count_but_are_not_shown() {
    let left = |payload: &str| {
        let mut set = search(OBJECT, ASKED);
        set.next("a").unwrap();
        set.add("a", json(payload));
        let args = set.next("b").unwrap();
        let bytes = args.get("max_response_bytes").unwrap().as_i64().unwrap();
        (bytes, set.finish().unwrap().to_text())
    };
    let meta = r#""_meta":{"dependent_files":["a.xml"]},"#;
    let (bytes, shown) = left(r#"{"result":{"full_name":"x"}}"#);
    let (fewer, same) = left(&format!(r#"{{{meta}"result":{{"full_name":"x"}}}}"#));
    assert_eq!(bytes - fewer, meta.len() as i64);
    assert_eq!(shown, same);
}

#[test]
fn service_fields_do_not_travel() {
    let response = Response::of(json(r#"{"_meta":{"dependent_files":[]},"result":1}"#));
    assert_eq!(response.payload.to_text(), r#"{"result":1}"#);
}
