//! Демон и сервер вместе: индекс пишет демон, сервер подхватывает его правки.

mod common;

use ci_json::Json;
use common::text;
use common::web::{Client, Home, free_port, send, wait};
use std::io::{Read, Write};

const FILE: [(&str, &str); 2] = [
    (
        "a.py",
        "def helper():\n    pass\n\n\ndef first():\n    helper()\n",
    ),
    ("notes.md", "# заметки\nслово\n"),
];
/// Частые сверки: тесты ждут правок.
const FAST: &str = "[daemon]\nhttp_port = 0\n[mcp]\ndedup_enabled = false";

fn exists(path: &str) -> bool {
    std::fs::metadata(path).is_ok()
}

fn rows(client: &Client, tool: &str, arguments: &str) -> Option<usize> {
    let answer = client.call(tool, arguments);
    Some(answer.get("result")?.as_array()?.len())
}

fn wait_rows(client: &Client, tool: &str, arguments: &str, count: usize) {
    wait(&format!("{tool} {arguments}: {count}"), || {
        if rows(client, tool, arguments) == Some(count) {
            Some(())
        } else {
            None
        }
    });
}

fn function(name: &str) -> String {
    format!(r#"{{"repo":"r","name":"{name}"}}"#)
}

fn start(name: &str) -> (Home, usize, Client) {
    let mut home = Home::new(name);
    home.repo("r", &FILE);
    home.configure(FAST, &["r"]);
    let daemon = home.start_daemon();
    let port = home.start_serve(&[]);
    (home, daemon, Client::connect(port))
}

#[test]
fn edits_under_the_daemon_reach_the_answers() {
    let (home, _, client) = start("edits");
    let dir = format!("{}/r", home.dir);
    assert_eq!(rows(&client, "get_function", &function("helper")), Some(1));
    // Индекс пишет демон.
    let owner = std::fs::read_to_string(format!("{dir}/.code-index/index.rattle.lock")).unwrap();
    let info = std::fs::read_to_string(format!("{}/daemon.json", home.dir)).unwrap();
    let pid = Json::parse(&info).unwrap().get("pid").unwrap().to_text();
    assert_eq!(owner, pid);

    std::fs::write(format!("{dir}/a.py"), "def changed():\n    pass\n").unwrap();
    wait_rows(&client, "get_function", &function("changed"), 1);
    assert_eq!(rows(&client, "get_function", &function("helper")), Some(0));

    std::fs::write(format!("{dir}/new.py"), "def added():\n    changed()\n").unwrap();
    let callers = r#"{"repo":"r","function_name":"changed"}"#;
    wait_rows(&client, "get_callers", callers, 1);

    std::fs::rename(format!("{dir}/new.py"), format!("{dir}/moved.py")).unwrap();
    wait("файл переименован", || {
        let answer = client.call("get_function", &function("added")).to_text();
        if answer.contains("moved.py") {
            Some(())
        } else {
            None
        }
    });
    let old = client.call("stat_file", r#"{"repo":"r","path":"new.py"}"#);
    assert_eq!(old.get("exists").unwrap().as_bool(), Some(false));

    std::fs::remove_file(format!("{dir}/moved.py")).unwrap();
    wait_rows(&client, "get_function", &function("added"), 0);
    assert_eq!(rows(&client, "get_callers", callers), Some(0));
}

/// Правка есть в следующем же ответе, как бы быстро его ни попросили: правят там же, где и раньше.
#[test]
fn an_edit_under_the_daemon_is_in_the_very_next_answer() {
    let (home, _, client) = start("next");
    let path = format!("{}/r/a.py", home.dir);
    // Первую правку в папке замечает обход, а он идёт не чаще раза в 50 мс. Дальше правленные
    // файлы и их папки проверяются при каждом вызове.
    std::thread::sleep(std::time::Duration::from_millis(500));
    for round in 0..30 {
        let name = format!("round_{round}");
        std::fs::write(&path, format!("def {name}():\n    pass\n")).unwrap();
        let found = rows(&client, "get_function", &function(&name));
        assert_eq!(found, Some(1), "правка {round} не видна");
        let last = format!("round_{}", round.max(1) - 1);
        if round > 0 {
            let found = rows(&client, "get_function", &function(&last));
            assert_eq!(found, Some(0), "после правки {round} видно прежнее");
        }
        let new = format!("{}/r/new_{round}.py", home.dir);
        std::fs::write(&new, format!("def new_{round}():\n    pass\n")).unwrap();
        let found = rows(&client, "get_function", &function(&format!("new_{round}")));
        assert_eq!(found, Some(1), "новый файл {round} не виден");
    }
}

/// Переключили ветку: файлов сменилось много, а спросили сразу.
#[test]
fn many_edits_under_the_daemon_are_in_the_very_next_answer() {
    let (home, _, client) = start("branch");
    std::thread::sleep(std::time::Duration::from_millis(500));
    for (round, pause) in [0, 0, 100, 700, 1500].into_iter().enumerate() {
        for number in 0..100 {
            let text = format!("def part_{round}_{number}():\n    pass\n");
            std::fs::write(format!("{}/r/f{number}.py", home.dir), text).unwrap();
        }
        std::thread::sleep(std::time::Duration::from_millis(pause));
        for number in [0, 99] {
            let name = format!("part_{round}_{number}");
            let found = rows(&client, "get_function", &function(&name));
            assert_eq!(found, Some(1), "{name} не видна");
        }
    }
}

#[test]
fn a_killed_daemon_leaves_a_good_index_and_the_server_goes_on() {
    let (mut home, daemon, client) = start("killed");
    let dir = format!("{}/r", home.dir);
    for round in 0..5 {
        for number in 0..20 {
            let text = format!("def part_{round}_{number}():\n    helper()\n");
            std::fs::write(format!("{dir}/f{number}.py"), text).unwrap();
        }
        if round < 4 {
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
    }
    home.kill(daemon);
    // Дальше папку ведёт сам сервер, в том числе правки, которых демон не дождался.
    wait_rows(&client, "get_function", &function("part_4_19"), 1);
    assert_eq!(
        rows(&client, "get_function", &function("part_3_0")),
        Some(0)
    );
    let callers = r#"{"repo":"r","function_name":"helper"}"#;
    assert_eq!(rows(&client, "get_callers", callers), Some(21));
    let health = client.call("health", "{}");
    let status = health.get("daemon").unwrap().get("status").unwrap();
    assert_eq!(status.as_str(), Some("offline"));

    // Новый демон забирает папку назад.
    home.start(&["daemon", "run"]);
    home.wait_ready();
    let pid = |file: &str| std::fs::read_to_string(format!("{}/{file}", home.dir)).ok();
    wait("демон ведёт папку", || {
        assert!(rows(&client, "get_callers", callers).is_some());
        let info = Json::parse(&pid("daemon.json")?).ok()?;
        if pid("r/.code-index/index.rattle.lock")? == info.get("pid")?.to_text() {
            Some(())
        } else {
            None
        }
    });
    assert_eq!(rows(&client, "get_callers", callers), Some(21));
}

/// Демон убивают и сразу запускают снова, пока файл правится. Вызовы всё это время отвечают
/// данными, а версия файла в ответах не идёт назад.
#[test]
fn a_daemon_killed_again_and_again_neither_stops_answers_nor_turns_them_back() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let mut home = Home::new("restarted");
    // Много файлов: новый демон дольше сверяет папку, и окно, когда он ещё не готов, шире.
    let mut files: Vec<(String, String)> = (0..3000)
        .map(|n| (format!("m/f{n}.py"), format!("def f_{n}():\n    pass\n")))
        .collect();
    files.push((
        "a.py".to_string(),
        "def helper():\n    return 0\n".to_string(),
    ));
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    home.repo("r", &files);
    home.configure(FAST, &["r"]);
    let mut daemon = home.start_daemon();
    let client = Client::connect(home.start_serve(&[]));
    let dir = format!("{}/r", home.dir);
    let stop = Arc::new(AtomicBool::new(false));
    let editor = {
        let (stop, dir) = (stop.clone(), dir.clone());
        std::thread::spawn(move || {
            let mut version = 0u64;
            while !stop.load(Ordering::SeqCst) {
                version += 1;
                let text = format!("def helper():\n    return {version}\n");
                std::fs::write(format!("{dir}/a.tmp"), text).unwrap();
                std::fs::rename(format!("{dir}/a.tmp"), format!("{dir}/a.py")).unwrap();
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        })
    };
    let mut readers = Vec::new();
    for _ in 0..4 {
        let (stop, client) = (stop.clone(), client.clone());
        readers.push(std::thread::spawn(move || {
            let mut seen = 0u64;
            let mut faults = Vec::new();
            while !stop.load(Ordering::SeqCst) {
                let answer = client.call("get_function", &function("helper")).to_text();
                let version = answer
                    .split("return ")
                    .nth(1)
                    .and_then(|rest| rest.split(|c: char| !c.is_ascii_digit()).next())
                    .and_then(|digits| digits.parse::<u64>().ok());
                match version {
                    Some(version) if version >= seen => seen = version,
                    Some(version) => faults.push(format!("назад: {version} после {seen}")),
                    None => faults.push(answer.chars().take(200).collect()),
                }
            }
            faults
        }));
    }
    for _ in 0..20 {
        std::thread::sleep(std::time::Duration::from_millis(400));
        home.kill(daemon);
        daemon = home.start(&["daemon", "run"]);
    }
    std::thread::sleep(std::time::Duration::from_millis(400));
    stop.store(true, Ordering::SeqCst);
    editor.join().unwrap();
    let faults: Vec<String> = readers
        .into_iter()
        .flat_map(|r| r.join().unwrap())
        .collect();
    assert!(
        faults.is_empty(),
        "{} ответов с ошибкой: {:?}",
        faults.len(),
        &faults[..faults.len().min(5)]
    );
}

/// То же по шагам, без гонки со скоростью машины: вместо нового демона отвечает подставной,
/// и время, пока он «готовит папку» и пока его индекс отстаёт, задаёт тест.
#[test]
fn a_restarted_daemon_neither_stops_answers_nor_turns_them_back() {
    use std::sync::{Arc, Mutex};
    let (mut home, daemon, client) = start("stand-in");
    let dir = format!("{}/r", home.dir);
    let runtime_file = format!("{}/daemon.json", home.dir);
    let runtime = std::fs::read_to_string(&runtime_file).unwrap();
    let real = Json::parse(&runtime)
        .unwrap()
        .get("http_port")
        .and_then(Json::as_i64)
        .unwrap();
    let ready = send(
        u16::try_from(real).unwrap(),
        &format!("GET /path-status?path={dir}"),
        &[],
        "",
    )
    .body;
    assert!(ready.contains(r#""status":"ready""#), "{ready}");
    let preparing = ready.replace(r#""status":"ready""#, r#""status":"initial_indexing""#);
    assert_eq!(rows(&client, "get_function", &function("helper")), Some(1));

    let said = Arc::new(Mutex::new((preparing, 0)));
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let shared = said.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let _ = stream.read(&mut [0; 4096]);
            let mut said = shared.lock().unwrap();
            said.1 += 1;
            let _ = stream.write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\
                     Content-Length: {}\r\n\r\n{}",
                    said.0.len(),
                    said.0
                )
                .as_bytes(),
            );
        }
    });
    // Сначала новый адрес, потом смерть прежнего демона: без демона сервер не остаётся.
    let stand_in = runtime.replace(
        &format!("\"http_port\": {real}"),
        &format!("\"http_port\": {port}"),
    );
    assert_ne!(stand_in, runtime);
    std::fs::write(format!("{runtime_file}.new"), stand_in).unwrap();
    std::fs::rename(format!("{runtime_file}.new"), &runtime_file).unwrap();
    home.kill(daemon);
    // Пять проходов сервера при каждом ответе подставного: данные есть в каждом вызове.
    let hold = |name: &str| {
        let start = said.lock().unwrap().1;
        wait("сервер спросил демон", || {
            let found = rows(&client, "get_function", &function(name));
            assert_eq!(found, Some(1), "{name}");
            if said.lock().unwrap().1 >= start + 5 {
                Some(())
            } else {
                None
            }
        });
    };
    hold("helper");

    // Правку, которой нет в индексе демона, сервер увидел сам.
    std::fs::write(format!("{dir}/a.py"), "def edited():\n    pass\n").unwrap();
    wait_rows(&client, "get_function", &function("edited"), 1);
    // Демон «готов», а его индекс прежний: возвращаться к нему рано.
    said.lock().unwrap().0 = ready;
    hold("edited");

    home.start(&["daemon", "run"]);
    home.wait_ready();
    let edited = rows(&client, "get_function", &function("edited"));
    assert_eq!(edited, Some(1));
}

#[test]
fn a_killed_server_does_not_harm_the_index() {
    let (mut home, _, client) = start("killed-serve");
    assert_eq!(rows(&client, "get_function", &function("helper")), Some(1));
    home.kill(1);
    std::fs::write(
        format!("{}/r/b.py", home.dir),
        "def late():\n    helper()\n",
    )
    .unwrap();
    let port = home.start_serve(&[]);
    let client = Client::connect(port);
    wait_rows(&client, "get_function", &function("late"), 1);
}

#[test]
fn a_folder_removed_from_the_settings_is_closed_until_it_returns() {
    let mut home = Home::new("closed");
    home.repo("r", &FILE);
    home.repo("s", &FILE);
    home.configure(FAST, &["r", "s"]);
    home.start_daemon();
    let port = home.start_serve(&[]);
    let client = Client::connect(port);
    assert_eq!(rows(&client, "get_function", &function("helper")), Some(1));

    home.configure(FAST, &["s"]);
    wait("папка закрыта", || {
        let answer = client.call("get_function", &function("helper"));
        let is_closed = answer.get("status")?.as_str() == Some("not_started");
        let message = answer.get("message")?.to_text();
        if is_closed && message.contains("не отслеживается демоном") {
            Some(())
        } else {
            None
        }
    });

    home.configure(FAST, &["r", "s"]);
    wait_rows(&client, "get_function", &function("helper"), 1);
}

#[test]
fn the_second_daemon_is_refused() {
    let (home, _, _) = start("second");
    let output = home.run(&["daemon", "run"]);
    assert_eq!(output.status.code(), Some(1));
    let message = text(&output.stderr);
    assert!(message.contains("уже запущен"), "{message}");
    assert_eq!(home.statuses().unwrap().len(), 1, "первый работает");
    let output = home.run(&["daemon", "start"]);
    assert_eq!(output.status.code(), Some(0));
    assert!(text(&output.stdout).contains("Демон уже запущен"));
    // Писать индекс в обход демона нельзя.
    let path = format!("{}/r", home.dir);
    let output = home.run(&["index", &path]);
    assert_eq!(output.status.code(), Some(1));
}

#[test]
fn commands_talk_to_the_daemon() {
    let (mut home, daemon, client) = start("commands");
    home.repo("more", &[("b.py", "def other():\n    pass\n")]);
    home.configure(FAST, &["r", "more"]);
    let output = home.run(&["daemon", "reload"]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    home.wait_ready();
    let names = home.statuses().unwrap();
    assert_eq!(names.len(), 2);
    let output = home.run(&["daemon", "status"]);
    assert!(text(&output.stdout).contains("more"));

    // Чужая страница в браузере остановить демона не может.
    let info = std::fs::read_to_string(format!("{}/daemon.json", home.dir)).unwrap();
    let port = Json::parse(&info)
        .unwrap()
        .get("http_port")
        .unwrap()
        .to_text();
    let port = port.parse().unwrap();
    let origin = [("Origin", "https://example.com")];
    assert_eq!(send(port, "POST /stop", &origin, "").status, 403);
    assert_eq!(send(port, "POST /reload", &origin, "").status, 403);
    assert_eq!(send(port, "POST /reload", &[], "").status, 200);

    let output = home.run(&["daemon", "stop"]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let code = wait("демон остановился", || {
        home.has_exited(daemon)
    });
    assert_eq!(code, 0);
    for file in [
        "daemon.json",
        "daemon.pid",
        "r/.code-index/index.rattle.lock",
    ] {
        assert!(!exists(&format!("{}/{file}", home.dir)), "{file}");
    }
    for command in ["status", "reload", "stop"] {
        let output = home.run(&["daemon", command]);
        assert_eq!(output.status.code(), Some(1), "{command}");
    }
    let output = home.run(&["daemon", "start"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(text(&output.stderr).contains("daemon run"));
    // Сервер отвечает и без него.
    assert_eq!(rows(&client, "get_function", &function("helper")), Some(1));
}

#[test]
fn a_busy_port_stops_the_daemon() {
    let holder = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = holder.local_addr().unwrap().port();
    let home = Home::new("port");
    home.repo("r", &FILE);
    home.configure(&format!("[daemon]\nhttp_port = {port}"), &["r"]);
    let output = home.run(&["daemon", "run"]);
    assert_eq!(output.status.code(), Some(1));
    let journal = std::fs::read_to_string(format!("{}/daemon.log", home.dir)).unwrap();
    assert!(journal.contains(port.to_string().as_str()), "{journal}");
    assert!(!exists(&format!("{}/daemon.pid", home.dir)));
    assert!(!exists(&format!("{}/daemon.json", home.dir)));
}

#[test]
fn a_folder_with_a_broken_config_does_not_stop_the_others() {
    let mut home = Home::new("broken");
    home.repo("good", &FILE);
    let bad = home.repo("bad", &FILE);
    std::fs::create_dir_all(format!("{bad}/.code-index")).unwrap();
    std::fs::write(format!("{bad}/.code-index/config.json"), "{").unwrap();
    home.configure(FAST, &["good", "bad"]);
    home.start(&["daemon", "run"]);
    let expected = [
        ("bad".to_string(), "error".to_string()),
        ("good".to_string(), "ready".to_string()),
    ];
    wait("папки разобраны", || {
        if home.statuses()? == expected {
            Some(())
        } else {
            None
        }
    });
    let port = home.start_serve(&[]);
    let client = Client::connect(port);
    let good = r#"{"repo":"good","name":"helper"}"#;
    assert_eq!(rows(&client, "get_function", good), Some(1));
    let answer = client.call("get_function", r#"{"repo":"bad","name":"helper"}"#);
    assert!(answer.to_text().contains("config.json"));
    std::fs::write(format!("{bad}/.code-index/config.json"), "{}").unwrap();
    wait_rows(
        &client,
        "get_function",
        r#"{"repo":"bad","name":"helper"}"#,
        1,
    );
}

#[test]
fn a_daemon_can_be_stopped_while_it_builds_an_index() {
    let mut home = Home::new("building");
    let dir = home.repo("r", &[]);
    for number in 0..400 {
        let mut code = String::new();
        for at in 0..60 {
            code.push_str(
                format!("def f_{number}_{at}(a, b):\n    return g_{at}(a) + b\n\n\n").as_str(),
            );
        }
        std::fs::write(format!("{dir}/m{number}.py"), code).unwrap();
    }
    home.configure(FAST, &["r"]);
    let daemon = home.start(&["daemon", "run"]);
    wait("демон отвечает", || home.statuses());
    home.run(&["daemon", "stop"]);
    let code = wait("демон остановился", || {
        home.has_exited(daemon)
    });
    assert_eq!(code, 0);
    let daemon = home.start(&["daemon", "run"]);
    home.wait_ready();
    home.kill(daemon);
    let port = home.start_serve(&[]);
    let client = Client::connect(port);
    wait_rows(&client, "get_function", &function("f_399_59"), 1);
}

/// Демон отвечает на `reload`, когда прежний поток папки закончил работу. Раньше команда
/// ждала три секунды и сообщала об отказе, хотя настройки применились.
#[test]
fn a_slow_reload_is_not_reported_as_a_failure() {
    let home = Home::new("slow-reload");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::fs::write(
        format!("{}/daemon.json", home.dir),
        format!(
            r#"{{"pid":1,"version":"0","http_host":"127.0.0.1","http_port":{port},"started_at":"x"}}"#
        ),
    )
    .unwrap();
    let daemon = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut request = [0; 4096];
        assert!(socket.read(&mut request).unwrap() > 0);
        std::thread::sleep(std::time::Duration::from_millis(3500));
        let body = r#"{"reloaded":true,"added":[],"removed":[],"unchanged":[]}"#;
        let head = "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length";
        let _ = socket.write_all(format!("{head}: {}\r\n\r\n{body}", body.len()).as_bytes());
    });
    let output = home.run(&["daemon", "reload"]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert!(text(&output.stdout).contains(r#""reloaded": true"#));
    daemon.join().unwrap();
}

/// Порт убитого демона достался другой программе: её ответы не значат, что демон есть. Раньше
/// каждый вызов получал «Повторите запрос», хотя индекс рядом был готов.
#[test]
fn a_foreign_program_on_the_port_of_a_killed_daemon_is_not_the_daemon() {
    let mut home = Home::new("foreign");
    home.repo("r", &FILE);
    home.configure(FAST, &["r"]);
    let daemon = home.start_daemon();
    let client = Client::connect(home.start_serve(&[]));
    wait_rows(&client, "get_function", &function("helper"), 1);
    let runtime = std::fs::read_to_string(format!("{}/daemon.json", home.dir)).unwrap();
    let port = Json::parse(&runtime)
        .unwrap()
        .get("http_port")
        .and_then(Json::as_i64)
        .unwrap();
    home.kill(daemon);
    let listener = std::net::TcpListener::bind(("127.0.0.1", port as u16)).unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let _ = stream.read(&mut [0; 4096]);
            let _ = stream.write_all(
                b"HTTP/1.1 404 Not Found\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
            );
        }
    });
    wait_rows(&client, "get_function", &function("helper"), 1);
    let fresh = Client::connect(home.start_serve(&[]));
    wait_rows(&fresh, "get_function", &function("helper"), 1);
}

#[test]
fn the_port_of_the_daemon_may_be_fixed() {
    let port = free_port();
    let mut home = Home::new("fixed");
    home.repo("r", &FILE);
    home.configure(&format!("[daemon]\nhttp_port = {port}"), &["r"]);
    home.start_daemon();
    let reply = common::web::send(port, "GET /health", &[], "");
    assert_eq!(reply.status, 200);
    assert_eq!(common::web::send(port, "GET /nothing", &[], "").status, 404);
    for start in [
        "GET /health",
        "GET /path-status?path=/",
        "GET /update-status",
        "POST /reload",
        "POST /stop",
    ] {
        for foreign in [("Host", "evil.example"), ("Origin", "http://evil.example")] {
            let reply = common::web::send(port, start, &[foreign], "");
            assert_eq!(reply.status, 403, "{start} {foreign:?}");
        }
    }
    assert_eq!(
        common::web::send(port, "GET /health", &[], "").status,
        200,
        "чужой запрос остановил демона"
    );
}
