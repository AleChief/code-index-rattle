//! Обмен с сервером на другой машине. Случаи — из тестов `mcp/mod.rs`, `mcp/multi_repo.rs`
//! и `federation` оригинала, форматы — такие же, как у его `serde`.

use ci_json::Json;
use ci_tools::Limits;
use ci_tools::remote::{Forwarded, MAX_TIME_MS, Request, Response, check, forward, receive};

fn json(text: &str) -> Json {
    Json::parse(text).unwrap()
}

fn sent(tool: &str, args: &str) -> String {
    let mut args = forward(tool, &json(args)).unwrap().args;
    args.sort_keys();
    args.to_text()
}

/// Запрос, каким его отправляет оригинал.
const REQUEST: &str = r#"{"tool":"grep_code","args":{"repo":"far","regex":"x","limit":7},"budget":{"max_files":4096,"max_compressed_bytes":67108864,"max_uncompressed_bytes":67108864,"max_matches":18446744073709551615},"header_budget":{"max_files":100,"max_compressed_bytes":262144,"max_uncompressed_bytes":262144,"max_matches":18446744073709551615},"limit":7,"max_response_bytes":9000,"timeout_ms":5000}"#;
const NOTHING: &str = r#"{"files":0,"compressed_bytes":0,"uncompressed_bytes":0,"matches":0,"stopped":null,"unreadable":0,"oversize":0,"dependent_files":[]}"#;

fn request() -> Request {
    Request::from_json(&json(REQUEST)).unwrap()
}

fn usage(name: &str, value: &str) -> String {
    let mut out = json(NOTHING);
    if let Json::Object(fields) = &mut out {
        for field in fields.iter_mut() {
            if field.0 == name {
                field.1 = json(value);
            }
        }
    }
    out.to_text()
}

fn response(payload: &str, usage: &str, header_usage: &str) -> Result<Response, String> {
    let text = format!(r#"{{"payload":{payload},"usage":{usage},"header_usage":{header_usage}}}"#);
    Response::from_json(&json(text.as_str()), &request())
}

#[test]
fn spare_names_do_not_travel() {
    for (tool, args, expected) in [
        (
            "get_function",
            r#"{"repo":"r","name":"F","path":"Forms/Module.bsl"}"#,
            r#"{"name":"F","path_glob":"Forms/Module.bsl","repo":"r"}"#,
        ),
        (
            "find_symbol",
            r#"{"repo":"r","query":"F","path_glob":"a","path":"b","unknown":1}"#,
            r#"{"name":"F","path_glob":"a","repo":"r"}"#,
        ),
        (
            "get_callers",
            r#"{"repo":"r","symbol":"F","callee_path_glob":"x/**","include_event_xml":true}"#,
            r#"{"callee_path_glob":"x/**","function_name":"F","include_event_xml":true,"repo":"r"}"#,
        ),
        (
            "list_files",
            r#"{"repo":"r","glob":"**/*.py","path":"src/","language":null}"#,
            r#"{"path_prefix":"src/","pattern":"**/*.py","repo":"r"}"#,
        ),
        (
            "grep_code",
            r#"{"repo":"r","pattern":"a.b(","glob":"*.py","limit":5}"#,
            r#"{"limit":5,"path_glob":"*.py","regex":"(?i)a\\.b\\(","repo":"r"}"#,
        ),
        (
            "grep_text",
            r#"{"repo":"r","query":"a.b","pattern":"zzz"}"#,
            r#"{"regex":"a.b","repo":"r"}"#,
        ),
        (
            "grep_body",
            r#"{"repo":"r","pattern":"a.b","glob":"*.py"}"#,
            r#"{"path_glob":"*.py","pattern":"a.b","repo":"r"}"#,
        ),
        // Прежняя версия искала строки выражением: ей уходит одно условие (#239).
        (
            "grep_body",
            r#"{"repo":"r","pattern":"a","regex":"b","query":"c"}"#,
            r#"{"pattern":"a","repo":"r"}"#,
        ),
        (
            "grep_body",
            r#"{"repo":"r","pattern":"","regex":" ","query":"c"}"#,
            r#"{"regex":"c","repo":"r"}"#,
        ),
        (
            "get_call_tree",
            r#"{"repo":"r","root":"F","depth":2}"#,
            r#"{"max_depth":2,"repo":"r","root":"F"}"#,
        ),
        (
            "get_call_tree",
            r#"{"repo":"r","root":"F","depth":2,"max_depth":4}"#,
            r#"{"max_depth":4,"repo":"r","root":"F"}"#,
        ),
        (
            "read_file",
            r#"{"repo":"r","path":"a.py","start_line":3,"line_end":5}"#,
            r#"{"line_end":5,"line_start":3,"path":"a.py","repo":"r"}"#,
        ),
    ] {
        assert_eq!(sent(tool, args), expected, "{tool} {args}");
    }
}

#[test]
fn wrong_arguments_do_not_reach_the_other_machine() {
    let reply = forward("read_file", &json(r#"{"repo":"r"}"#)).unwrap_err();
    assert!(reply.is_error);
    assert_eq!(
        reply.text,
        "failed to deserialize parameters: missing field `path`"
    );
    let reply = forward("grep_code", &json(r#"{"repo":"r"}"#)).unwrap_err();
    assert!(!reply.is_error);
    assert_eq!(
        reply.text,
        r#"{"error":"grep_code: укажите regex либо pattern"}"#
    );
}

fn explained(tool: &str, args: &str, answer: &str) -> String {
    let mut answer = json(answer);
    forward(tool, &json(args)).unwrap().explain(&mut answer);
    answer.to_text()
}

#[test]
fn an_empty_remote_result_gets_the_hint() {
    let args = r#"{"repo":"r","pattern":"a|b"}"#;
    let out = explained("grep_code", args, r#"{"result":{"files":{},"shown":0}}"#);
    let hint = json(&out)
        .get("hint")
        .unwrap()
        .as_str()
        .unwrap()
        .to_string();
    assert!(hint.contains("pattern"), "{hint}");
    // Подсказка другой машины не теряется.
    let own = r#"{"result":{"files":{},"shown":0},"hint":"Пропущено по размеру: 2."}"#;
    let out = explained("grep_code", args, own);
    let both = json(&out)
        .get("hint")
        .unwrap()
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(both, format!("{hint} Пропущено по размеру: 2."));
}

#[test]
fn a_found_remote_result_is_kept() {
    let found = r#"{"result":{"files":{"a.rs":["1: x"]},"shown":1}}"#;
    let empty = r#"{"result":{"files":{},"shown":0}}"#;
    let literal = r#"{"repo":"r","pattern":"a|b"}"#;
    assert_eq!(explained("grep_code", literal, found), found);
    let regex = r#"{"repo":"r","regex":"a|b"}"#;
    assert_eq!(explained("grep_code", regex, empty), empty);
    assert_eq!(explained("grep_text", literal, empty), empty);
    let mut answer = json(empty);
    Forwarded::plain(json("{}")).explain(&mut answer);
    assert_eq!(answer.to_text(), empty);
}

#[test]
fn a_request_of_the_original_is_read_and_written_back() {
    let request = request();
    assert_eq!(request.tool, "grep_code");
    assert_eq!(request.limit, 7);
    assert_eq!(request.response_bytes, 9000);
    assert!(request.is_modest(&Limits::standard()));
    // «Без предела» в JSON порта — наибольшее целое со знаком: оригинал его читает.
    let written = REQUEST.replace("18446744073709551615", "9223372036854775807");
    assert_eq!(request.to_json().to_text(), written);
    let again = Request::from_json(&request.to_json()).unwrap();
    assert!(again.is_modest(&Limits::standard()));
    assert_eq!(
        request.own_args().to_text(),
        r#"{"repo":"far","regex":"x","limit":7,"max_response_bytes":9000}"#
    );
}

#[test]
fn a_request_beyond_the_budget_of_one_search_is_refused() {
    let limits = Limits::standard();
    let hard = limits.response_bytes_hard;
    let changes: [(&str, fn(&mut Request)); 9] = [
        ("limit 0", |request| request.limit = 0),
        ("limit 501", |request| request.limit = 501),
        ("files", |request| request.budget.files = 4097),
        ("bytes", |request| request.budget.bytes = (64 << 20) + 1),
        ("compressed", |request| {
            request.budget.compressed = (64 << 20) + 1
        }),
        ("header", |request| request.header_budget.files = 101),
        ("response", |request| request.response_bytes = 0),
        ("time 0", |request| request.time_ms = 0),
        ("time", |request| request.time_ms = MAX_TIME_MS + 1),
    ];
    for (what, change) in changes {
        let mut request = request();
        change(&mut request);
        assert!(!request.is_modest(&limits), "{what}");
    }
    let mut request = request();
    request.response_bytes = hard;
    assert!(request.is_modest(&limits));
    request.response_bytes = hard + 1;
    assert!(!request.is_modest(&limits));
    request.response_bytes = 9000;
    request.tool = "get_object_structure".to_string();
    request.limit = 50;
    assert!(request.is_modest(&limits));
    request.limit = 51;
    assert!(!request.is_modest(&limits));
}

#[test]
fn unreadable_requests_name_the_reason() {
    let error = Request::from_json(&json(r#"{"tool":"grep_code"}"#)).unwrap_err();
    assert_eq!(error, "missing field `args`");
    let negative = REQUEST.replace("\"limit\":7,\"max", "\"limit\":-7,\"max");
    assert!(Request::from_json(&json(&negative)).is_err());
}

#[test]
fn a_response_of_the_original_is_read() {
    let payload = r#"{"result":{"files":{},"shown":2}}"#;
    let mut used = json(&usage("stopped", "\"UncompressedBytes\""));
    if let Json::Object(fields) = &mut used {
        fields[0].1 = Json::Int(3);
    }
    let response = response(payload, &used.to_text(), NOTHING).unwrap();
    assert_eq!(response.payload.to_text(), payload);
    let written = response.to_json().to_text();
    let expected = format!(
        r#"{{"payload":{payload},"usage":{},"header_usage":{NOTHING}}}"#,
        used.to_text()
    );
    assert_eq!(written, expected);
}

#[test]
fn a_response_beyond_the_request_is_an_error() {
    let fine = r#"{"result":{"shown":7}}"#;
    assert!(response(fine, NOTHING, NOTHING).is_ok());
    let error = "bounded_search: invalid SearchUsage or limit";
    let many = r#"{"result":{"shown":8}}"#;
    assert_eq!(response(many, NOTHING, NOTHING).unwrap_err(), error);
    let files = usage("files", "4097");
    assert_eq!(response(fine, &files, NOTHING).unwrap_err(), error);
    let bytes = usage("uncompressed_bytes", "67108865");
    assert_eq!(response(fine, &bytes, NOTHING).unwrap_err(), error);
    let header = usage("compressed_bytes", "262145");
    assert_eq!(response(fine, NOTHING, &header).unwrap_err(), error);
    let unknown = usage("stopped", "\"Tired\"");
    assert!(response(fine, &unknown, NOTHING).is_err());
    assert!(response(fine, "{}", NOTHING).is_err());
}

#[test]
fn a_late_response_says_that_its_usage_is_unknown() {
    let text = Response::late().to_json().to_text();
    assert!(text.contains(r#""payload":{"error":"tool_timeout","complete":false}"#));
    assert!(text.contains(r#""stopped":"RemoteUsageUnknown""#));
}

#[test]
fn incoming_arguments_have_no_mass_mode() {
    let many = json(r#"{"repo":"r","names":["a","b"]}"#);
    assert_eq!(
        check("get_function", &many).unwrap_err(),
        "failed to deserialize parameters: missing field `name`"
    );
    assert!(check("get_function", &json(r#"{"repo":"r","name":"a"}"#)).is_ok());
    assert!(check("get_stats", &json("{}")).is_ok());
}

/// Аргументы, с которыми запрос другой машины выполняется.
fn received(tool: &str, args: &str) -> String {
    match receive(tool, &json(args)) {
        Ok(mut args) => {
            args.sort_keys();
            args.to_text()
        }
        Err(message) => message,
    }
}

#[test]
fn incoming_arguments_have_no_spare_names() {
    for (tool, args, expected) in [
        (
            "get_function",
            r#"{"repo":"r","symbol":"a","path":"src/**"}"#,
            r#"{"name":"a","repo":"r"}"#,
        ),
        (
            "read_file",
            r#"{"repo":"r","path":"a","start_line":2,"line_end":3}"#,
            r#"{"line_end":3,"path":"a","repo":"r"}"#,
        ),
        (
            "get_call_tree",
            r#"{"repo":"r","root":"a","depth":1}"#,
            r#"{"repo":"r","root":"a"}"#,
        ),
        (
            "grep_code",
            r#"{"repo":"r","query":"a","glob":"src/**"}"#,
            r#"{"regex":"a","repo":"r"}"#,
        ),
        (
            "grep_text",
            r#"{"repo":"r","regex":" "}"#,
            "grep_text: укажите regex= (синтаксис crate regex) либо pattern= (буквальная \
             подстрока).",
        ),
        (
            "grep_body",
            r#"{"repo":"r","pattern":"a","regex":"b"}"#,
            r#"{"pattern":"a","repo":"r"}"#,
        ),
        (
            "grep_body",
            r#"{"repo":"r","regex":null}"#,
            "grep_body: Необходимо указать pattern или regex",
        ),
    ] {
        assert_eq!(received(tool, args), expected, "{tool} {args}");
    }
}
