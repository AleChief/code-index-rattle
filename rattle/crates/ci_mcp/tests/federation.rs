//! Серверы на разных машинах. Машины здесь — адреса 127.0.0.1 и 127.0.0.2. Случаи — из
//! тестов `federation/{client,dispatcher,server}.rs` и `mcp/multi_repo.rs` оригинала;
//! сверка с живым оригиналом — `compare/ci_mcp/federation.py`.

mod common;

use ci_json::Json;
use common::web::{Client, Fake, Home, Reply, fake, free_port, send};

const FILES: [(&str, &str); 3] = [
    (
        "a.py",
        "def helper(x):\n    return x\n\n\ndef first():\n    return helper(1)\n",
    ),
    ("b.py", "def second():\n    return helper(2)\n"),
    ("notes.md", "# notes\nhelper\n"),
];
const MODULE: &str = "CommonModules/Расчёт/Ext/Module.bsl";
const FORM: &str = "Функция Итог() Экспорт\n\tВозврат 2;\nКонецФункции\n";
const CONFIGURATION: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<MetaDataObject xmlns="http://v8.1c.ru/8.3/MDClasses" version="2.17"><Configuration uuid="1"><Properties><Name>Тест</Name></Properties><ChildObjects><Catalog>Товары</Catalog></ChildObjects></Configuration></MetaDataObject>"#;
const OBJECT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<MetaDataObject xmlns="http://v8.1c.ru/8.3/MDClasses" version="2.17"><Catalog uuid="1"><Properties><Name>Товары</Name></Properties></Catalog></MetaDataObject>"#;

fn paths(rows: &[(&str, &str, u16)]) -> String {
    let mut out = String::new();
    for (alias, ip, port) in rows {
        out.push_str(
            format!("[[paths]]\nalias = \"{alias}\"\nip = \"{ip}\"\nport = {port}\n").as_str(),
        );
    }
    out
}

fn list(home: &Home, me: &str, rows: &[(&str, &str, u16)]) {
    let text = format!("[me]\nip = \"{me}\"\n{}", paths(rows));
    std::fs::write(format!("{}/serve.toml", home.dir), text).unwrap();
}

fn serve(home: &mut Home) -> u16 {
    let serve = format!("{}/serve.toml", home.dir);
    let config = format!("{}/daemon.toml", home.dir);
    home.start_serve(&[
        "--host",
        "0.0.0.0",
        "--serve-config",
        serve.as_str(),
        "--config",
        config.as_str(),
    ])
}

/// Другая машина с репозиториями `far` и `erp` (1С).
fn far(name: &str, extra: &str) -> (Home, u16) {
    let mut home = Home::new(format!("{name}-far").as_str());
    home.repo("far", &FILES);
    home.repo(
        "erp",
        &[
            ("Configuration.xml", CONFIGURATION),
            ("Catalogs/Товары.xml", OBJECT),
            (MODULE, FORM),
        ],
    );
    home.configure(extra, &["far=python", "erp=bsl"]);
    list(
        &home,
        "127.0.0.2",
        &[("far", "127.0.0.2", 1), ("erp", "127.0.0.2", 1)],
    );
    let port = serve(&mut home);
    (home, port)
}

/// Эта машина: репозиторий `near` и чужие на порту `port`.
fn near(name: &str, extra: &str, others: &[&str], port: u16) -> (Home, Client) {
    let mut home = Home::new(format!("{name}-near").as_str());
    home.repo("near", &[("c.py", "def third():\n    return helper(3)\n")]);
    // Папка 1С, которой нет среди репозиториев сервера: из-за неё видны инструменты 1С.
    home.repo("spare", &[(MODULE, FORM)]);
    home.configure(extra, &["near=python", "spare=bsl"]);
    let mut rows = vec![("near", "127.0.0.1", 1)];
    for alias in others {
        rows.push((alias, "127.0.0.2", port));
    }
    list(&home, "127.0.0.1", &rows);
    let port = serve(&mut home);
    let client = Client::connect(port);
    (home, client)
}

fn post(port: u16, path: &str, body: &str) -> Reply {
    let json = [("Content-Type", "application/json")];
    send(port, format!("POST {path}").as_str(), &json, body)
}

fn text(value: &Json, path: &str) -> String {
    let found = at(value, path);
    found
        .as_str()
        .unwrap_or_else(|| panic!("{path}"))
        .to_string()
}

fn at<'a>(value: &'a Json, path: &str) -> &'a Json {
    let mut out = value;
    for name in path.split('.') {
        let next = match name.parse::<usize>() {
            Ok(index) => out.as_array().and_then(|items| items.get(index)),
            Err(_) => out.get(name),
        };
        out = next.unwrap_or_else(|| panic!("нет {path} в {}", value.to_text()));
    }
    out
}

#[test]
fn a_call_to_another_machine_answers_like_that_machine() {
    let (_far, port) = far("calls", "");
    let (_near, client) = near("calls", "", &["far", "erp"], port);
    let there = Client::connect(port);
    for (tool, args) in [
        ("search_function", r#"{"repo":"far","query":"helper"}"#),
        ("search_text", r#"{"repo":"far","query":"notes"}"#),
        ("get_function", r#"{"repo":"far","name":"first"}"#),
        (
            "find_symbol",
            r#"{"repo":"far","query":"second","path":"b.py"}"#,
        ),
        ("get_callers", r#"{"repo":"far","name":"helper"}"#),
        ("get_callees", r#"{"repo":"far","function_name":"first"}"#),
        (
            "get_call_tree",
            r#"{"repo":"far","root":"helper","direction":"up","depth":1}"#,
        ),
        (
            "find_path",
            r#"{"repo":"far","from":"first","to":"helper"}"#,
        ),
        ("get_file_summary", r#"{"repo":"far","path":"a.py"}"#),
        ("stat_file", r#"{"repo":"far","path":"a.py"}"#),
        ("list_files", r#"{"repo":"far","glob":"*.py"}"#),
        (
            "read_file",
            r#"{"repo":"far","path":"a.py","start_line":5}"#,
        ),
        ("grep_body", r#"{"repo":"far","query":"helper\\("}"#),
        ("grep_code", r#"{"repo":"far","pattern":"HELPER("}"#),
        ("grep_text", r#"{"repo":"far","regex":"^helper"}"#),
        ("git_log", r#"{"repo":"far"}"#),
        (
            "get_object_structure",
            r#"{"repo":"erp","full_name":"Catalog.Товары"}"#,
        ),
        (
            "get_object_structure",
            r#"{"repo":"far","full_name":"Catalog.Товары"}"#,
        ),
        ("search_terms", r#"{"repo":"erp","query":"итог"}"#),
        ("read_file", r#"{"repo":"far"}"#),
        ("read_file", r#"{"repo":"far","path":"absent.py"}"#),
        ("grep_code", r#"{"repo":"far"}"#),
    ] {
        let own = there.call(tool, args);
        assert_eq!(client.call(tool, args), own, "{tool} {args}");
    }
    let found = client.call("search_function", r#"{"repo":"far","query":"helper"}"#);
    assert!(found.to_text().contains("a.py"), "{}", found.to_text());
}

/// Ответ вызова без разбора.
fn raw(client: &Client, tool: &str, args: &str) -> String {
    let start = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":""#;
    client
        .post(&format!(r#"{start}{tool}","arguments":{args}}}}}"#))
        .body
}

#[test]
fn a_usual_tool_of_another_machine_answers_with_text_only() {
    let (_far, port) = far("text", "");
    let (_near, client) = near("text", "", &["far", "erp"], port);
    for (tool, args, is_text) in [
        ("read_file", r#"{"repo":"far","path":"a.py"}"#, true),
        ("get_function", r#"{"repo":"far","name":"first"}"#, true),
        ("git_log", r#"{"repo":"far"}"#, true),
        ("get_function", r#"{"repo":"near","name":"main"}"#, false),
        ("grep_code", r#"{"repo":"far","regex":"helper"}"#, false),
        ("search_terms", r#"{"repo":"erp","query":"итог"}"#, false),
    ] {
        let answer = raw(&client, tool, args);
        let has_only_text = !answer.contains("structuredContent");
        assert_eq!(has_only_text, is_text, "{tool} {args}: {answer}");
    }
    // `null` — то же, что отсутствие ключа.
    let one = client.call("get_function", r#"{"repo":"far","name":"first"}"#);
    let same = client.call(
        "get_function",
        r#"{"repo":"far","name":"first","names":null}"#,
    );
    assert_eq!(same, one);
}

/// Порядок ключей выбрала другая машина; свой порядок ответ получает, только если к нему
/// что-то добавлено.
#[test]
fn a_forwarded_answer_keeps_the_order_of_its_keys() {
    let machine = fake(
        "127.0.0.2",
        &[(200, r#"{"result":{"b":1,"a":2},"hint":"x"}"#); 2],
    );
    let (_near, client) = near("order", "", &["far"], machine.port);
    let answer = client.call("get_function", r#"{"repo":"far","name":"first"}"#);
    assert_eq!(answer.to_text(), r#"{"result":{"b":1,"a":2},"hint":"x"}"#);
    let answer = client.call("get_function", r#"{"repo":"far","name":"first","zzz":1}"#);
    let text = answer.to_text();
    assert!(
        text.starts_with(r#"{"hint":"x","result":{"a":2,"b":1},"unknown_params":["zzz"]"#),
        "{text}"
    );
}

/// Кавычки в тексте ошибки проходят через две машины как есть.
#[test]
fn an_error_with_quotes_survives_the_way() {
    let (_far, port) = far("quotes", "");
    let (_near, client) = near("quotes", "", &["far"], port);
    let args = r#"{"repo":"far","query":"^"}"#;
    let answer = client.call("search_function", args);
    assert_eq!(
        answer.to_text(),
        r#"{"error":"search_function: fts5: syntax error near \"\""}"#
    );
}

#[test]
fn state_of_another_machine() {
    let (_far, port) = far("state", "");
    let (_near, client) = near("state", "", &["far"], port);
    let one = client.call("get_stats", r#"{"repo":"far"}"#);
    assert_eq!(text(&one, "repo"), "far");
    assert!(at(&one, "db.total_files").as_i64().unwrap() > 0);
    let all = client.call("get_stats", "{}");
    assert_eq!(text(&all, "repos.0.repo"), "far");
    assert_eq!(text(&all, "repos.1.repo"), "near");
    let health = client.call("health", "{}");
    let row = at(&health, "repos.0").to_text();
    assert_eq!(row, r#"{"ip":"127.0.0.2","kind":"remote","repo":"far"}"#);
    assert_eq!(at(&health, "mcp.repos").to_text(), r#"["far","near"]"#);
    assert_eq!(at(&health, "config_reload"), &Json::Null);
    let brief = client.call("health", r#"{"brief":true}"#);
    let count = at(&brief, "repos_summary.by_status.remote");
    assert_eq!(count, &Json::Int(1));
    // Другая машина перечисляет только свои репозитории: иначе две спрашивали бы друг друга.
    let own = post(client.port, "/federate/get_stats", "{}").message();
    assert_eq!(at(&own, "repos").as_array().unwrap().len(), 1);
    assert_eq!(text(&own, "repos.0.repo"), "near");
}

#[test]
fn one_search_covers_several_machines() {
    let (_far, port) = far("sets", "");
    let (_near, client) = near("sets", "", &["far", "erp"], port);
    let all = r#"{"repos":["near","far","erp"],"regex":"helper"}"#;
    let found = client.call("grep_code", all);
    let result = at(&found, "result");
    assert_eq!(text(result, "repos.0.repo"), "near");
    assert_eq!(text(result, "repos.1.repo"), "far");
    for number in 0..3 {
        assert_eq!(text(result, &format!("repos.{number}.status")), "ok");
    }
    assert_eq!(at(result, "shown"), &Json::Int(4));
    assert_eq!(at(result, "complete"), &Json::Bool(true));
    // Просмотренное другой машиной входит в общий расход: сама она на тот же поиск тратит
    // столько же, а здесь один файл.
    let there = Client::connect(port);
    let own = there.call("grep_code", r#"{"repos":["far","erp"],"regex":"helper"}"#);
    let files = at(&own, "result.search_usage.files").as_i64().unwrap();
    assert!(files > 1, "{files}");
    assert_eq!(at(result, "search_usage.files"), &Json::Int(files + 1));

    let few = r#"{"repos":["near","far","erp"],"regex":"helper","limit":2}"#;
    let result = client.call("grep_code", few);
    assert_eq!(at(&result, "result.shown"), &Json::Int(2));
    assert_eq!(text(&result, "result.repos.1.status"), "partial");
    assert_eq!(text(&result, "result.repos.2.status"), "skipped");
    assert_eq!(text(&result, "result.repos.2.reason"), "limit");

    let args = r#"{"repos":["near","far"],"pattern":"a|b"}"#;
    let result = client.call("grep_code", args);
    // Почему ничего не нашлось, другая машина не знает: ей пришло регулярное выражение.
    let here = text(&result, "result.repos.0.payload.hint");
    let there = text(&result, "result.repos.1.payload.hint");
    assert!(here.contains("pattern="), "{here}");
    assert!(there.starts_with(here.as_str()), "{there}");

    let args = r#"{"repo":"*ar","name":"second"}"#;
    let result = client.call("find_symbol", args);
    assert_eq!(at(&result, "result.shown"), &Json::Int(1));
    let args = r#"{"repos":["near","erp"],"full_name":"Catalog.Товары"}"#;
    let result = client.call("get_object_structure", args);
    assert_eq!(text(&result, "result.repos.1.status"), "ok");
}

#[test]
fn an_unreachable_machine_does_not_spoil_the_rest() {
    let port = free_port();
    let (_near, client) = near("lost", "", &["far", "zoo"], port);
    let answer = client.call("search_function", r#"{"repo":"far","query":"x"}"#);
    assert_eq!(text(&answer, "status"), "federation_error");
    assert_eq!(text(&answer, "tool"), "search_function");
    assert_eq!(text(&answer, "ip"), "127.0.0.2");
    let url = format!("http://127.0.0.2:{port}/federate/search_function");
    let message = text(&answer, "message");
    let start = format!("HTTP-запрос к {url} упал: ");
    assert!(message.starts_with(start.as_str()), "{message}");
    assert_eq!(text(&answer, "reason"), "unreachable");
    assert!(text(&answer, "hint").contains("serve.toml"), "{answer:?}");

    let all = client.call("get_stats", "{}");
    assert_eq!(text(&all, "repos.0.status"), "federation_error");
    assert!(at(&all, "repos.1.db.total_files").as_i64().unwrap() > 0);

    // Машина ничего не просмотрела, поэтому остальные репозитории ищутся.
    let args = r#"{"repos":["far","near"],"regex":"helper"}"#;
    let result = client.call("grep_code", args);
    assert_eq!(text(&result, "result.repos.0.status"), "error");
    let reason = text(&result, "result.repos.0.payload.reason");
    assert_eq!(reason, "remote_error");
    let node = text(&result, "result.repos.0.payload.node");
    assert_eq!(node, "unreachable");
    assert!(at(&result, "result.repos.0.payload").get("hint").is_some());
    assert_eq!(text(&result, "result.repos.1.status"), "ok");
    assert_eq!(at(&result, "result.shown"), &Json::Int(1));
    assert_eq!(at(&result, "result.complete"), &Json::Bool(false));
}

/// Поиск, в котором первой спрашивается подставная машина.
fn search_with(name: &str, answers: &'static [(u16, &'static str)]) -> (Json, Fake, Home) {
    let machine = fake("127.0.0.2", answers);
    let (home, client) = near(name, "", &["far"], machine.port);
    let args = r#"{"repos":["far","near"],"pattern":"helper","glob":"*.py"}"#;
    (client.call("grep_code", args), machine, home)
}

const ZERO: &str = r#"{"files":0,"compressed_bytes":0,"uncompressed_bytes":0,"matches":0,"stopped":null,"unreadable":0,"oversize":0,"dependent_files":[]}"#;

fn leak(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

fn answered(payload: &str, usage: &str) -> &'static [(u16, &'static str)] {
    let body = format!(r#"{{"payload":{payload},"usage":{usage},"header_usage":{ZERO}}}"#);
    Box::leak(vec![(200, leak(body))].into_boxed_slice())
}

#[test]
fn a_search_request_carries_what_is_left_of_the_budget() {
    let answers = answered(r#"{"result":{"files":{},"shown":0}}"#, ZERO);
    let (result, machine, _home) = search_with("wire", answers);
    assert_eq!(text(&result, "result.repos.0.status"), "ok");
    let request = machine.requests.recv().unwrap();
    let start = request.head.lines().next().unwrap();
    assert_eq!(start, "POST /federate/bounded_search HTTP/1.1");
    let body = &request.body;
    assert_eq!(text(body, "tool"), "grep_code");
    let mut args = at(body, "args").clone();
    args.sort_keys();
    let bytes = at(body, "max_response_bytes").as_i64().unwrap();
    assert_eq!(
        args.to_text(),
        format!(r#"{{"limit":100,"path_glob":"*.py","regex":"(?i)helper","repo":"far"}}"#),
        "{bytes}"
    );
    assert_eq!(
        at(body, "budget").to_text(),
        r#"{"max_files":4096,"max_compressed_bytes":67108864,"max_uncompressed_bytes":67108864,"max_matches":9223372036854775807}"#
    );
    assert_eq!(at(body, "header_budget.max_files"), &Json::Int(100));
    assert_eq!(at(body, "limit"), &Json::Int(100));
    let time = at(body, "timeout_ms").as_i64().unwrap();
    assert!((1..=30_000).contains(&time), "{time}");
}

#[test]
fn a_server_without_limited_search_is_not_asked_for_a_usual_one() {
    let (result, machine, _home) = search_with("old", &[(404, "")]);
    assert_eq!(text(&result, "result.repos.0.status"), "error");
    let payload = at(&result, "result.repos.0.payload");
    assert_eq!(text(payload, "reason"), "unsupported_remote");
    let error = "bounded_search: bounded_search HTTP 404 Not Found";
    assert_eq!(text(payload, "error"), error);
    assert_eq!(text(&result, "result.repos.1.status"), "ok");
    assert_eq!(machine.count(), 1);
}

#[test]
fn an_answer_without_a_known_usage_stops_the_search() {
    let over = leak(ZERO.replace("\"files\":0", "\"files\":5000"));
    for (name, answers) in [
        ("broken", &[(500, "сбой")][..]),
        ("garbage", &[(200, "{")][..]),
        ("greedy", answered(r#"{"result":{"shown":0}}"#, over)),
    ] {
        let (result, _machine, _home) = search_with(name, answers);
        let payload = at(&result, "result.repos.0.payload");
        assert_eq!(text(payload, "reason"), "remote_error", "{name}");
        assert_eq!(text(&result, "result.repos.1.status"), "skipped");
        assert_eq!(text(&result, "result.repos.1.reason"), "scan_budget");
        let stopped = text(&result, "result.search_usage.stop_reason");
        assert_eq!(stopped, "remote_usage_unknown", "{name}");
    }
}

#[test]
fn a_mass_call_is_refused_by_the_other_machine() {
    let (_far, port) = far("mass", "");
    let mass = "[mcp]\nmass_mode_tools = [\"get_function\"]";
    let (_near, client) = near("mass", mass, &["far"], port);
    let args = r#"{"repo":"far","names":["first","second"]}"#;
    let answer = client.call("get_function", args);
    assert_eq!(text(&answer, "status"), "federation_error");
    assert!(text(&answer, "message").contains(" вернул статус 422 "));
}

/// Своих папок 1С на машине нет: объект всё равно ищется на другой, а остальных
/// инструментов 1С у неё нет, как и в оригинале.
#[test]
fn an_object_is_found_from_a_machine_without_its_language() {
    let (_far, port) = far("plain", "");
    let mut home = Home::new("plain-near");
    home.repo("near", &[("c.py", "def third():\n    return 3\n")]);
    home.configure("", &["near=python"]);
    let rows = [("near", "127.0.0.1", 1), ("erp", "127.0.0.2", port)];
    list(&home, "127.0.0.1", &rows);
    let client = Client::connect(serve(&mut home));
    let tool = "get_object_structure";
    let args = r#"{"repo":"erp","full_name":"Catalog.Товары"}"#;
    let there = Client::connect(port).call(tool, args);
    assert_eq!(client.call(tool, args), there);
    let every = client.call(
        tool,
        r#"{"repos":["near","erp"],"full_name":"Catalog.Товары"}"#,
    );
    assert!(every.to_text().contains("Товары"), "{}", every.to_text());
    let terms = r#"{"repo":"erp","query":"итог"}"#;
    let refused = raw(&client, "search_terms", terms);
    assert!(refused.contains("tool not found"), "{refused}");
}

#[test]
fn tools_of_a_language_are_listed_for_other_machines() {
    let (_near, client) = near("language", "", &["erp"], free_port());
    let body = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
    let tools = client.post(body).message().to_text();
    assert!(tools.contains("\"get_object_structure\""));
    assert!(tools.contains("erp"));
}

/// Алиас — любая строка TOML. Имена потоков из него не складываются: на нулевом знаке создание
/// потока паникует, и сервер закончился бы вместе с ним.
#[test]
fn a_zero_character_in_an_alias_does_not_stop_the_server() {
    let mut home = Home::new("zero-alias");
    let dir = home.repo("near", &FILES);
    let own = format!("[[paths]]\npath = \"{dir}\"\nalias = \"ne\\u0000ar\"\n");
    std::fs::write(format!("{}/daemon.toml", home.dir), own).unwrap();
    let rows = [
        ("ne\\u0000ar", "127.0.0.1", 1),
        ("fa\\u0000r", "127.0.0.2", free_port()),
    ];
    list(&home, "127.0.0.1", &rows);
    let client = Client::connect(serve(&mut home));
    let all = client.call("get_stats", "{}");
    assert_eq!(text(&all, "repos.0.status"), "federation_error");
    assert_eq!(text(&all, "repos.1.repo"), "ne\0ar");
}

// ---- Приёмная сторона

/// Сервер с репозиторием `near` и чужим `far`.
fn receiver(name: &str, extra: &str) -> (Home, u16) {
    let (home, client) = near(name, extra, &["far"], 1);
    (home, client.port)
}

fn wanted(changes: &[(&str, &str)]) -> String {
    let mut fields = vec![
        ("tool", "\"grep_code\""),
        ("args", r#"{"repo":"near","regex":"helper"}"#),
        (
            "budget",
            r#"{"max_files":10,"max_compressed_bytes":1000,"max_uncompressed_bytes":1000,"max_matches":18446744073709551615}"#,
        ),
        (
            "header_budget",
            r#"{"max_files":10,"max_compressed_bytes":1000,"max_uncompressed_bytes":1000,"max_matches":1}"#,
        ),
        ("limit", "5"),
        ("max_response_bytes", "9000"),
        ("timeout_ms", "5000"),
    ];
    for (name, value) in changes {
        for field in fields.iter_mut() {
            if field.0 == *name {
                field.1 = value;
            }
        }
    }
    let mut out = Vec::new();
    for (name, value) in fields {
        out.push(format!("\"{name}\":{value}"));
    }
    format!("{{{}}}", out.join(","))
}

#[test]
fn a_limited_search_is_answered_with_its_usage() {
    let (_home, port) = receiver("bounded", "");
    let reply = post(port, "/federate/bounded_search", &wanted(&[]));
    assert_eq!(reply.status, 200, "{}", reply.body);
    let answer = reply.message();
    assert_eq!(at(&answer, "payload.result.shown"), &Json::Int(1));
    assert_eq!(at(&answer, "usage.files"), &Json::Int(1));
    assert_eq!(at(&answer, "usage.stopped"), &Json::Null);
    let small = r#"{"max_files":10,"max_compressed_bytes":1000,"max_uncompressed_bytes":5,"max_matches":1}"#;
    let body = wanted(&[("budget", small)]);
    let answer = post(port, "/federate/bounded_search", &body).message();
    assert_eq!(text(&answer, "usage.stopped"), "UncompressedBytes");
    let object = [
        ("tool", "\"get_object_structure\""),
        ("args", r#"{"repo":"near","full_name":"CommonModule.X"}"#),
    ];
    let reply = post(port, "/federate/bounded_search", &wanted(&object));
    assert_eq!(reply.status, 200);
    assert!(at(&reply.message(), "payload").get("error").is_some());
}

#[test]
fn a_limited_search_outside_the_rules_is_refused() {
    let tools = "[tools]\nenabled = [\"grep_code\", \"get_object_structure\"]";
    let (_home, port) = receiver("rules", tools);
    let big =
        r#"{"max_files":5000,"max_compressed_bytes":1,"max_uncompressed_bytes":1,"max_matches":1}"#;
    for (changes, error) in [
        (&[("tool", "\"read_file\"")][..], "tool запрещён"),
        (&[("tool", "\"list_files\"")], "tool выключен whitelist"),
        (
            &[("args", r#"{"repo":"near","repos":"*","regex":"x"}"#)],
            "вложенный fan-out запрещён",
        ),
        (&[("args", "[]")], "вложенный fan-out запрещён"),
        (
            &[
                ("tool", "\"get_object_structure\""),
                ("args", r#"{"repo":"near","full_names":["a"]}"#),
            ],
            "массовый режим выключен",
        ),
        (
            &[("args", r#"{"repo":1,"regex":"x"}"#)],
            "repo должен быть строковым алиасом",
        ),
        (
            &[("args", r#"{"repo":"far","regex":"x"}"#)],
            "требуется зарегистрированный локальный repo",
        ),
        (
            &[("args", r#"{"repo":"none","regex":"x"}"#)],
            "требуется зарегистрированный локальный repo",
        ),
        (&[("limit", "501")], "неверный бюджет"),
        (&[("budget", big)], "неверный бюджет"),
        (&[("timeout_ms", "0")], "неверный бюджет"),
        (&[("timeout_ms", "30001")], "неверный бюджет"),
        (&[("max_response_bytes", "0")], "неверный бюджет"),
    ] {
        let reply = post(port, "/federate/bounded_search", &wanted(changes));
        assert_eq!(reply.status, 400, "{changes:?}");
        assert_eq!(reply.body, format!("bounded_search: {error}"));
    }
    // Остальные адреса списком разрешённых инструментов не ограничены.
    let body = r#"{"repo":"near","path":"c.py"}"#;
    assert_eq!(post(port, "/federate/read_file", body).status, 200);
}

#[test]
fn machines_with_different_settings_say_so() {
    let (_home, port) = receiver("diverged", "");
    let answer = post(port, "/federate/read_file", r#"{"repo":"far","path":"a"}"#).message();
    assert_eq!(text(&answer, "status"), "federation_error");
    assert_eq!(
        text(&answer, "message"),
        "Конфиги разошлись: репо 'far' помечен local на удалённой стороне, но у нас он \
         указывает на ip=127.0.0.2"
    );
    let answer = post(port, "/federate/get_stats", r#"{"repo":"far"}"#).message();
    assert_eq!(
        text(&answer, "message"),
        "Конфиги разошлись: репо 'far' помечен local у вызывающей стороны, у нас он remote \
         (ip=127.0.0.2)"
    );
    let answer = post(port, "/federate/read_file", r#"{"repo":"x","path":"a"}"#).message();
    assert_eq!(text(&answer, "status"), "unknown_repo");
    let extension = |body: &str| post(port, "/federate/extension", body).message();
    let answer = extension(r#"{"tool_name":"get_object_structure","args":{}}"#);
    assert_eq!(text(&answer, "tool"), "get_object_structure");
    assert_eq!(text(&answer, "ip"), "127.0.0.1");
    let error = "extension-tool вызван без обязательного 'repo' в args";
    assert_eq!(text(&answer, "message"), error);
    let answer = extension(r#"{"tool_name":"nothing","args":{"repo":"near"}}"#);
    assert_eq!(
        text(&answer, "message"),
        "extension-tool 'nothing' не зарегистрирован на этой ноде (возможно, сборка собрана \
         без bsl-extension)"
    );
}

#[test]
fn wrong_requests_of_other_machines_are_refused() {
    let (_home, port) = receiver("requests", "");
    let json = [("Content-Type", "application/json")];
    let target = "Failed to deserialize the JSON body into the target type: ";
    for (start, headers, body, status, text) in [
        ("GET /federate/read_file", &json[..], "", 405, ""),
        ("GET /reload", &json, "", 405, ""),
        ("POST /federate/nothing", &json, "{}", 404, ""),
        ("POST /federate/health", &json, "{}", 404, ""),
        (
            "POST /federate/read_file",
            &[],
            "{}",
            415,
            "Expected request with",
        ),
        (
            "POST /federate/read_file",
            &json,
            "{",
            400,
            "Failed to parse",
        ),
        ("POST /federate/read_file", &json, "[]", 422, target),
        (
            "POST /federate/read_file",
            &json,
            r#"{"repo":"near"}"#,
            422,
            target,
        ),
        ("POST /federate/git_log", &json, "{}", 422, target),
        ("POST /federate/extension", &json, "{}", 422, target),
        ("POST /federate/bounded_search", &json, "{}", 422, target),
    ] {
        let reply = send(port, start, headers, body);
        assert_eq!(reply.status, status, "{start} {body}");
        assert!(reply.body.starts_with(text), "{start}: {}", reply.body);
    }
}

#[test]
fn a_server_without_federation_has_no_such_addresses() {
    let mut home = Home::new("alone");
    home.repo("near", &FILES);
    home.configure("", &["near"]);
    let port = home.start_serve(&[]);
    for path in ["/reload", "/federate/read_file", "/federate/bounded_search"] {
        assert_eq!(post(port, path, "{}").status, 404, "{path}");
    }
}

/// Узел, от которого нет ответа: завис он или просто не успел, видно по проверочному запросу.
#[test]
fn a_late_answer_comes_with_a_reason() {
    // Соединение принимает система, а отвечать некому.
    let hung = std::net::TcpListener::bind(("127.0.0.2", 0)).unwrap();
    let (_home, client) = near("hung", "", &["far"], hung.local_addr().unwrap().port());
    let answer = client.call("grep_body", r#"{"repo":"far","regex":"x"}"#);
    assert_eq!(text(&answer, "status"), "federation_error");
    assert_eq!(text(&answer, "reason"), "not_responding");
    assert!(text(&answer, "hint").contains("path_glob"), "{answer:?}");

    // Проверочного адреса у узла нет, как и у прежних версий: ответа 404 достаточно.
    let slow = std::net::TcpListener::bind(("127.0.0.2", 0)).unwrap();
    let port = slow.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        for stream in slow.incoming() {
            let mut stream = stream.unwrap();
            let mut start = [0u8; 4];
            // Проверочное соединение закрывается без запроса.
            if std::io::Read::read_exact(&mut stream, &mut start).is_err() {
                continue;
            }
            if &start == b"GET " {
                let reply =
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                std::io::Write::write_all(&mut stream, reply).unwrap();
            }
            kept.push(stream);
        }
    });
    let (_home, client) = near("slow", "", &["far"], port);
    let args = r#"{"repo":"far","caller":"x"}"#;
    let answer = client.call("query_call_sites", args);
    assert_eq!(text(&answer, "reason"), "timeout");
    assert!(text(&answer, "hint").contains("caller"), "{answer:?}");
    assert!(text(&answer, "hint").contains("5 с"), "{answer:?}");
}

/// Страница чужого сайта не читает и не меняет ничего ни по одному адресу (Р73).
#[test]
fn pages_of_other_sites_are_refused_everywhere() {
    let (_home, port) = receiver("sites", "");
    let json = ("Content-Type", "application/json");
    for start in [
        "GET /cache-stats",
        "POST /mark-dirty",
        "POST /invalidate",
        "POST /dedup-reset",
        "POST /reload",
        "POST /federate/read_file",
        "POST /federate/extension",
        "POST /mcp",
        "GET /nothing",
    ] {
        for foreign in [
            ("Host", "evil.example"),
            ("Origin", "https://evil.example"),
            ("Origin", "null"),
        ] {
            let reply = send(port, start, &[json, foreign], "{}");
            assert_eq!(reply.status, 403, "{start} {foreign:?}: {}", reply.body);
        }
    }
    let own = [json, ("Origin", "http://localhost:1")];
    assert_eq!(send(port, "GET /cache-stats", &own, "").status, 200);
    let reply = send(port, "GET /cache-stats", &[("Host", "192.0.2.7:8011")], "");
    assert_eq!(reply.status, 200);
}
