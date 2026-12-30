//! Блокировки, состояние папок, журнал и сообщения демона. Ожидания — из тестов оригинала.

mod common;

use ci_daemon::budget::Budget;
use ci_daemon::clock::{journal, rfc3339};
use ci_daemon::ipc::{
    Health, PathInfo, PathStatus, Progress, ReloadReport, RuntimeInfo, UnreadFiles,
};
use ci_daemon::lock::{LockError, acquire, is_abandoned};
use ci_daemon::log::Journal;
use ci_daemon::marks::Marks;
use ci_daemon::signal::{Signal, Wake};
use ci_daemon::state::{State, nearest};
use ci_daemon::{human, pretty};
use ci_json::Json;
use common::{folder, write};
use std::time::{Duration, Instant, UNIX_EPOCH};

const DAEMON: &str = "Демон code-index";

#[test]
fn a_second_owner_is_refused_while_the_first_holds_the_lock() {
    let pid_file = format!("{}/index.lock", folder("second"));
    let first = acquire(&pid_file, "Индексация пути").unwrap();
    let error = acquire(&pid_file, "Индексация пути").unwrap_err();
    assert_eq!(
        error.to_string(),
        format!(
            "Индексация пути уже запущен (PID {}). PID-файл: {pid_file}",
            std::process::id()
        )
    );
    first.release();
    assert!(!std::fs::exists(&pid_file).unwrap());
    acquire(&pid_file, "Индексация пути").unwrap().release();
}

#[test]
fn a_stale_pid_file_does_not_block() {
    let pid_file = format!("{}/daemon.pid", folder("stale"));
    let own = std::process::id().to_string();
    // Свой номер заведомо живой, `u32::MAX` заведомо мёртвый.
    for text in [own.as_str(), "не число", "4294967295"] {
        std::fs::write(&pid_file, text).unwrap();
        let lock = acquire(&pid_file, DAEMON).unwrap();
        assert_eq!(std::fs::read_to_string(&pid_file).unwrap(), own);
        lock.release();
    }
}

/// Об убитом владельце спрашивают сразу несколько serve: проверка одного не выглядит для другого
/// живым владельцем.
#[test]
fn a_check_for_the_owner_does_not_look_like_the_owner() {
    let pid_file = format!("{}/daemon.pid", folder("abandoned"));
    assert!(!is_abandoned(&pid_file), "файла блокировки нет");
    let owner = acquire(&pid_file, DAEMON).unwrap();
    assert!(!is_abandoned(&pid_file), "владелец работает");
    owner.release();
    assert!(is_abandoned(&pid_file), "владельца нет");
    // У каждого открытия своя блокировка, как у другого процесса.
    let other = std::fs::File::open(format!("{pid_file}.lck")).unwrap();
    other.try_lock_shared().unwrap();
    assert!(is_abandoned(&pid_file), "рядом идёт такая же проверка");
    drop(other);
    acquire(&pid_file, DAEMON).unwrap().release();
}

/// Процесс остановили посреди записи: следующий владелец убирает недописанное, а тот, кому
/// блокировка не досталась, ничего не трогает.
#[test]
fn a_new_owner_removes_what_the_dead_one_left() {
    let folder = folder("leftovers");
    let pid_file = format!("{folder}/index.rattle.lock");
    // Номера больше предела ядра не бывает ни у кого.
    let left = format!("{folder}/index.rattle.4294967295-0.tmp");
    let first = acquire(&pid_file, "Индексация пути").unwrap();
    std::fs::write(&left, "часть").unwrap();
    acquire(&pid_file, "Индексация пути").unwrap_err();
    assert!(std::fs::exists(&left).unwrap());
    first.release();
    acquire(&pid_file, "Индексация пути").unwrap().release();
    assert!(!std::fs::exists(&left).unwrap());
}

#[test]
fn an_unreadable_pid_is_reported_as_such() {
    let pid_file = format!("{}/daemon.pid", folder("nopid"));
    let lock = acquire(&pid_file, DAEMON).unwrap();
    std::fs::write(&pid_file, "не число").unwrap();
    match acquire(&pid_file, DAEMON) {
        Err(error @ LockError::Busy { pid: None, .. }) => assert_eq!(
            error.to_string(),
            format!("Демон code-index уже запущен (PID не прочитан). PID-файл: {pid_file}")
        ),
        other => panic!("{other:?}"),
    }
    lock.release();
}

#[test]
fn simultaneous_attempts_have_a_single_winner() {
    let pid_file = format!("{}/daemon.pid", folder("race"));
    let barrier = std::sync::Barrier::new(8);
    let winners = std::sync::Mutex::new(0);
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                barrier.wait();
                let lock = acquire(&pid_file, DAEMON);
                std::thread::sleep(Duration::from_millis(300));
                if lock.is_ok() {
                    *winners.lock().unwrap() += 1;
                }
            });
        }
    });
    assert_eq!(*winners.lock().unwrap(), 1);
}

#[test]
fn applying_a_configuration_reports_the_difference() {
    let state = State::new();
    let list = |names: &[&str]| -> Vec<String> { names.iter().map(|n| n.to_string()).collect() };
    let change = state.apply(&list(&["/a", "/b"]));
    assert_eq!(change.added, list(&["/a", "/b"]));
    assert!(change.removed.is_empty() && change.unchanged.is_empty());
    state.set_status("/b", PathStatus::Ready);
    let change = state.apply(&list(&["/b", "/c", "/b"]));
    assert_eq!(change.added, list(&["/c"]));
    assert_eq!(change.removed, list(&["/a"]));
    assert_eq!(change.unchanged, list(&["/b"]));
    assert_eq!(state.get("/b").unwrap().status, PathStatus::Ready);
    assert!(state.get("/a").is_none());
}

#[test]
fn a_ready_folder_forgets_its_progress() {
    let state = State::new();
    state.apply(&["/a".to_string()]);
    // Вне работы ход не показывается.
    state.set_progress("/a", 1, 2);
    assert!(state.get("/a").unwrap().progress.is_none());
    state.set_status("/a", PathStatus::InitialIndexing);
    state.set_progress("/a", 10, 100);
    assert!(state.get("/a").unwrap().progress.is_some());
    state.set_error("/a", "беда");
    assert_eq!(state.get("/a").unwrap().error.as_deref(), Some("беда"));
    assert!(state.get("/a").unwrap().progress.is_none());
    state.set_status("/a", PathStatus::Ready);
    let info = state.get("/a").unwrap();
    assert!(info.error.is_none() && info.progress.is_none());
    assert!(info.last_ready_at.is_some());
}

#[test]
fn a_path_belongs_to_its_nearest_tracked_parent() {
    let folders = ["C:/Repo1C-test", "/srv/a", "/srv/a/inner", "/srv/ab"];
    for (input, expected) in [
        (r"\\?\C:\Repo1C-test", Some(0)),
        ("C:/Repo1C-test", Some(0)),
        (r"c:\repo1c-test\", Some(0)),
        ("/srv/a/x.py", Some(1)),
        ("/srv/a/inner/deep/x.py", Some(2)),
        ("/srv/ab", Some(3)),
        ("/srv/abc", None),
        ("/srv", None),
        ("", None),
    ] {
        assert_eq!(nearest(input, &folders), expected, "{input}");
    }
}

#[test]
fn folders_that_differ_only_in_case_are_told_apart() {
    assert_eq!(nearest("/srv/repo", &["/srv/Repo", "/srv/repo"]), Some(1));
}

#[test]
fn the_pulse_is_silent_when_everything_is_ready() {
    let state = State::new();
    assert!(state.pulse().is_empty());
    state.apply(&["/repo/a".to_string(), "/repo/b".to_string()]);
    state.set_status("/repo/a", PathStatus::Ready);
    for status in [
        PathStatus::NotStarted,
        PathStatus::InitialIndexing,
        PathStatus::ReindexingBatch,
        PathStatus::ReindexingExtras,
        PathStatus::Error,
    ] {
        state.set_status("/repo/b", status);
        assert_eq!(state.pulse().len(), 2, "{status:?}");
    }
    state.set_status("/repo/b", PathStatus::Ready);
    assert!(state.pulse().is_empty());
}

#[test]
fn the_pulse_names_unfinished_folders_only() {
    let state = State::new();
    state.apply(&["/repo/ready".to_string(), "/repo/slow".to_string()]);
    state.set_status("/repo/ready", PathStatus::Ready);
    state.set_status("/repo/slow", PathStatus::InitialIndexing);
    state.set_progress("/repo/slow", 1200, 90_000);
    let lines = state.pulse();
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(lines[0].contains("папок 2: готовы 1, в работе 1, ошибок 0, не начаты 0"));
    assert!(!lines[1].contains("/repo/ready"));
    assert!(lines[1].contains("/repo/slow — индексация при старте, 1200/90000 файлов (1.3%)"));
}

#[test]
fn the_pulse_lists_at_most_ten_folders() {
    let state = State::new();
    let mut paths = Vec::new();
    for i in 0..25 {
        paths.push(format!("/repo/{i:02}"));
    }
    state.apply(&paths);
    let lines = state.pulse();
    assert_eq!(lines.len(), 1 + 10 + 1);
    assert!(lines[11].contains("и ещё 15 папок"));
}

#[test]
fn percents_have_one_decimal() {
    let percent = |files_done, files_total| {
        Progress {
            files_done,
            files_total,
        }
        .percent()
    };
    assert_eq!(percent(1, 3), Some(33.3));
    assert_eq!(percent(2, 3), Some(66.7));
    assert_eq!(percent(100, 100), Some(100.0));
    assert_eq!(percent(0, 0), None);
}

#[test]
fn timestamps_keep_the_precision_they_need() {
    for (nanos, expected) in [
        (0, "1970-01-01T00:00:00+00:00"),
        (120_000_000, "1970-01-01T00:00:00.120+00:00"),
        (120_340_000, "1970-01-01T00:00:00.120340+00:00"),
        (120_340_560, "1970-01-01T00:00:00.120340560+00:00"),
    ] {
        assert_eq!(rfc3339(UNIX_EPOCH + Duration::from_nanos(nanos)), expected);
    }
    assert_eq!(
        journal(UNIX_EPOCH + Duration::from_millis(1_766_541_867_826)),
        "2025-12-24 02:04:27.826+00:00"
    );
}

#[test]
fn durations_and_counts_read_like_russian() {
    assert_eq!(human::duration(42), "42 с");
    assert_eq!(human::duration(125), "2 мин 5 с");
    assert_eq!(human::duration(7300), "2 ч 1 мин");
    assert_eq!(human::millis(832), "832 мс");
    assert_eq!(human::millis(5319), "5,3 с");
    assert_eq!(human::millis(46986), "46,9 с");
    assert_eq!(human::millis(114_351), "1 мин 54 с");
    for (count, expected) in [
        (1, "1 файл"),
        (3, "3 файла"),
        (7, "7 файлов"),
        (11, "11 файлов"),
        (13, "13 файлов"),
        (21, "21 файл"),
        (57072, "57072 файла"),
        (0, "0 файлов"),
    ] {
        assert_eq!(human::files(count), expected);
    }
    let memory = human::memory();
    assert!(
        memory.ends_with("МБ") && !memory.starts_with("0 "),
        "{memory}"
    );
}

#[test]
fn the_journal_rotates_and_keeps_writing() {
    let path = format!("{}/daemon.log", folder("log"));
    std::fs::write(&path, "прежняя строка\n").unwrap();
    let mut journal = Journal::open(&path, 100).unwrap();
    journal.write("новая строка\n");
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(text, "прежняя строка\nновая строка\n");
    for i in 0..5 {
        journal.write(format!("{i}{}\n", "x".repeat(80)).as_str());
    }
    assert!(std::fs::read_to_string(&path).unwrap().starts_with("4x"));
    for (number, start) in [(1, "3x"), (2, "2x"), (3, "1x")] {
        let text = std::fs::read_to_string(format!("{path}.{number}")).unwrap();
        assert!(text.starts_with(start), "{number}: {text}");
    }
    assert!(!std::fs::exists(format!("{path}.4")).unwrap());
}

/// Несколько серверов пишут в один журнал: сдвигает его тот, кто первым увидел предел.
#[test]
fn a_shared_journal_is_rotated_once() {
    let path = format!("{}/daemon.log", folder("shared-log"));
    let mut journals = Vec::new();
    for _ in 0..5 {
        journals.push(Journal::open(&path, 1000).unwrap());
    }
    // Каждый написал почти предел, а в файле — впятеро больше.
    for i in 0..45 {
        journals[i % 5].write(format!("{i:02}{}\n", "x".repeat(97)).as_str());
    }
    let mut lines = 0;
    for name in [
        format!("{path}.3"),
        format!("{path}.2"),
        format!("{path}.1"),
        path.clone(),
    ] {
        let text = std::fs::read_to_string(&name).unwrap();
        for line in text.lines() {
            assert_eq!(line[..2].parse::<usize>().unwrap(), lines + 10, "{name}");
            lines += 1;
        }
        assert_eq!(
            text.lines().count(),
            if name == path { 5 } else { 10 },
            "{name}"
        );
    }
    // Строка длиннее предела пустой журнал не сдвигает.
    let path = format!("{}/daemon.log", folder("long-line"));
    let mut journal = Journal::open(&path, 10).unwrap();
    journal.write("строка длиннее предела\n");
    assert!(!std::fs::exists(format!("{path}.1")).unwrap());
}

#[test]
fn messages_keep_the_fields_and_order_of_the_original() {
    let info = RuntimeInfo {
        pid: 7,
        version: "1.26.0".to_string(),
        http_host: "127.0.0.1".to_string(),
        http_port: 8080,
        started_at: "2026-12-24T02:09:28.336174416+00:00".to_string(),
    };
    let text = pretty::print(&info.to_json());
    assert_eq!(
        text,
        "{\n  \"pid\": 7,\n  \"version\": \"1.26.0\",\n  \"http_host\": \"127.0.0.1\",\n  \"http_port\": 8080,\n  \"started_at\": \"2026-12-24T02:09:28.336174416+00:00\"\n}"
    );
    assert_eq!(RuntimeInfo::read(&text).unwrap(), info);
    assert_eq!(info.base_url(), "http://127.0.0.1:8080");
    assert!(RuntimeInfo::read("{\"pid\": 7}").is_err());

    let path = PathInfo {
        path: "/repo".to_string(),
        status: PathStatus::ReindexingBatch,
        progress: Some(Progress {
            files_done: 1,
            files_total: 4,
        }),
        error: None,
        last_ready_at: None,
        unread_files: None,
    };
    let text = path.to_json().to_text();
    assert_eq!(
        text,
        r#"{"path":"/repo","status":"reindexing_batch","progress":{"files_done":1,"files_total":4,"percent":25.0}}"#
    );
    assert_eq!(PathInfo::read(&text).unwrap(), path);
    let closed = PathInfo {
        progress: None,
        unread_files: Some(UnreadFiles {
            count: 21,
            paths: vec!["a.py".to_string()],
        }),
        ..path.clone()
    };
    let text = closed.to_json().to_text();
    assert_eq!(
        text,
        r#"{"path":"/repo","status":"reindexing_batch","unread_files":{"count":21,"paths":["a.py"]}}"#
    );
    assert_eq!(PathInfo::read(&text).unwrap(), closed);

    let health = Health {
        status: "running".to_string(),
        version: "1.26.0".to_string(),
        pid: 7,
        uptime_sec: 3,
        started_at: "s".to_string(),
        paths: vec![path, closed],
    };
    assert_eq!(Health::read(&health.to_json().to_text()).unwrap(), health);
    assert_eq!(
        health.describe(),
        "Демон code-index\n  статус:    running\n  версия:    1.26.0\n  PID:       7\n  старт:     s\n  uptime:    3с\n  папок:     2\n    - [reindexing_batch] /repo 1/4 (25%)\n    - [reindexing_batch] /repo не прочитано файлов 21: a.py\n"
    );

    let mut report = ReloadReport {
        reloaded: true,
        unchanged: vec!["/repo".to_string()],
        ..ReloadReport::default()
    };
    assert_eq!(
        report.to_json().to_text(),
        r#"{"reloaded":true,"added":[],"removed":[],"unchanged":["/repo"]}"#
    );
    report.restarted = vec!["/repo".to_string()];
    report.error = Some("e".to_string());
    assert_eq!(
        report.to_json().to_text(),
        r#"{"reloaded":true,"added":[],"removed":[],"unchanged":["/repo"],"restarted":["/repo"],"error":"e"}"#
    );
}

#[test]
fn printing_with_indents_matches_serde() {
    let json = Json::parse(r#"{"a":[],"b":{},"c":[1,{"d":"\n"}],"e":null}"#).unwrap();
    assert_eq!(
        pretty::print(&json),
        "{\n  \"a\": [],\n  \"b\": {},\n  \"c\": [\n    1,\n    {\n      \"d\": \"\\n\"\n    }\n  ],\n  \"e\": null\n}"
    );
}

#[test]
fn a_request_right_after_the_build_waits_for_the_first_check() {
    let long = Duration::from_secs(20);
    let signal = Signal::new();
    let started = Instant::now();
    // Папка ещё строится: ждать нечего, ответит её состояние.
    signal.ask(long, Instant::now());
    signal.begin_watch();
    let checks = std::thread::scope(|scope| {
        let watcher = scope.spawn(|| {
            let mut checks = 0;
            while signal.wait(long) == Wake::Asked {
                signal.begin_check();
                checks += 1;
                signal.end_check(Duration::from_secs(3600));
            }
            checks
        });
        signal.ask(long, Instant::now());
        // Сверка была только что и заняла час: повторять её рано.
        signal.ask(long, Instant::now());
        signal.stop();
        watcher.join().unwrap()
    });
    assert_eq!(checks, 1);
    assert!(started.elapsed() < long);
}

/// Сверка большой папки считается свежей несколько секунд. Правка того же файла за это время
/// раньше оставалась незамеченной, и ответ шёл по прежнему индексу.
#[test]
fn a_fresh_check_does_not_hide_an_edit_of_a_marked_file() {
    let long = Duration::from_secs(20);
    let root = folder("marks");
    write(&root, "a.py", "first\n");
    let path = format!("{root}/a.py");
    // Сразу после правки отметке верить нельзя: часы файловой системы грубее.
    let rest = || std::thread::sleep(Duration::from_millis(50));
    assert!(!Marks::new(vec![path.clone()]).hold());
    rest();
    let signal = Signal::new();
    signal.begin_watch();
    let checks = std::thread::scope(|scope| {
        let watcher = scope.spawn(|| {
            let mut checks = Vec::new();
            while signal.wait(long) == Wake::Asked {
                signal.begin_check();
                let marks = Marks::new(vec![path.clone()]);
                checks.push(std::fs::read_to_string(&path).unwrap_or_default());
                signal.set_marks(marks);
                signal.end_check(Duration::from_secs(3600));
            }
            checks
        });
        signal.ask(long, Instant::now());
        // Файл не трогали: сверка ещё свежая.
        signal.ask(long, Instant::now());
        write(&root, "a.py", "second\n");
        rest();
        signal.ask(long, Instant::now());
        signal.ask(long, Instant::now());
        std::fs::remove_file(&path).unwrap();
        signal.ask(long, Instant::now());
        write(&root, "a.py", "back\n");
        signal.ask(long, Instant::now());
        signal.stop();
        watcher.join().unwrap()
    });
    assert_eq!(checks, ["first\n", "second\n", "", "back\n"]);
}

/// Сверка нашла правку, но индекс ещё прежний: свежим его считать рано.
#[test]
fn a_found_edit_is_not_answered_from_the_old_index() {
    let cost = Duration::from_millis(300);
    let root = folder("race");
    write(&root, "a.py", "first\n");
    let path = format!("{root}/a.py");
    let rest = || std::thread::sleep(Duration::from_millis(50));
    let signal = Signal::new();
    rest();
    signal.begin_check();
    signal.set_marks(Marks::new(vec![path.clone()]));
    signal.end_check(cost);
    write(&root, "a.py", "second\n");
    rest();
    signal.begin_check();
    signal.set_marks(Marks::new(vec![path.clone()]));
    let started = Instant::now();
    signal.ask(Duration::ZERO, started);
    assert!(started.elapsed() >= cost, "ответ до конца сверки");
    signal.end_check(cost);
    // Правка в индексе, и файл с тех пор не трогали.
    let started = Instant::now();
    signal.ask(Duration::ZERO, started);
    assert!(started.elapsed() < cost);
    // Спросили до сверки, которая уже применена: ждать нечего, хотя файл сменился снова.
    let before = Instant::now();
    rest();
    signal.begin_check();
    signal.end_check(cost);
    write(&root, "a.py", "third\n");
    let started = Instant::now();
    signal.ask(Duration::ZERO, before);
    assert!(started.elapsed() < cost);
}

/// Сколько бы папок ни было, без просьб они занимают ограниченную долю одного ядра.
#[test]
fn idle_folders_share_one_budget() {
    let second = Duration::from_secs(1);
    let budget = Budget::new();
    let cost = Duration::from_millis(100);
    // Одна горячая папка: 1/20 ядра; одна холодная: 1/200.
    assert_eq!(budget.interval("h0", true, cost), second * 2);
    assert_eq!(budget.interval("c0", false, cost), second * 30);
    assert_eq!(budget.interval("c0", false, second), second * 200);
    for is_hot in [true, false] {
        let budget = Budget::new();
        let mut load = 0.0;
        for round in 0..2 {
            load = 0.0;
            for number in 0..300 {
                let interval = budget.interval(&format!("f{number}"), is_hot, cost);
                if round == 1 {
                    load += cost.as_secs_f64() / interval.as_secs_f64();
                }
            }
        }
        assert!((0.049..0.0501).contains(&load), "{load}");
        for number in 1..300 {
            budget.forget(&format!("f{number}"));
        }
        let least = if is_hot { second * 2 } else { second * 30 };
        assert_eq!(budget.interval("f0", is_hot, cost), least);
    }
    // Мелкие папки сверяются не чаще, чем это полезно.
    assert_eq!(budget.interval("h0", true, Duration::ZERO), second);
}
