//! Журнал: поля как в таблице `hook_events` оригинала, одновременная запись, уборка.

mod common;

use ci_guard::journal::{Event, clean, record};
use ci_json::Json;
use common::{Folder, config, object, payload, verdict};
use std::time::Instant;

fn event<'a>(input: &'a Json, reason: &'a str) -> Event<'a> {
    Event {
        decision: "deny",
        input,
        target: Some("C:/work/src/main.rs"),
        reason: Some(reason),
        details: object(&[("k", Json::Int(1))]),
        started: Instant::now(),
    }
}

fn lines(path: &str) -> Vec<Json> {
    let text = std::fs::read_to_string(path).unwrap();
    assert!(text.is_empty() || text.ends_with('\n'));
    let mut out = Vec::new();
    for line in text.lines() {
        out.push(Json::parse(line).unwrap());
    }
    out
}

#[test]
fn fields_match_the_original_table() {
    let folder = Folder::new();
    let db = folder.path("events.db");
    let input = Json::parse(
        "{\"session_id\":\"s-1\",\"agent_id\":\"a-1\",\"cwd\":\"C:/work\",\"tool_name\":\"Read\",\"hook_event_name\":\"PreToolUse\"}",
    )
    .unwrap();
    record(db.as_str(), &event(&input, "причина\nотказа"));
    // Сама база, если она есть, принадлежит и другим хукам: порт её не трогает.
    assert!(!std::path::Path::new(db.as_str()).exists());
    let rows = lines(format!("{db}.jsonl").as_str());
    assert_eq!(rows.len(), 1);
    let mut names = Vec::new();
    for (name, _) in rows[0].as_object().unwrap() {
        names.push(name.as_str());
    }
    assert_eq!(
        names.join(" "),
        "ts hook event session_id agent_id entrypoint cwd tool_name target decision reason duration_ms details"
    );
    for (name, expected) in [
        ("hook", "code-index-guard"),
        ("event", "PreToolUse"),
        ("session_id", "s-1"),
        ("agent_id", "a-1"),
        ("cwd", "C:/work"),
        ("tool_name", "Read"),
        ("target", "C:/work/src/main.rs"),
        ("decision", "deny"),
        ("reason", "причина\nотказа"),
    ] {
        assert_eq!(
            rows[0].get(name).unwrap().as_str(),
            Some(expected),
            "{name}"
        );
    }
    assert!(rows[0].get("duration_ms").unwrap().as_i64().is_some());
    assert_eq!(rows[0].get("details").unwrap().to_text(), "{\"k\":1}");
    let time = rows[0].get("ts").unwrap().as_str().unwrap();
    assert!(
        time.len() == 24 && time.ends_with('Z') && &time[10..11] == "T",
        "{time}"
    );
}

#[test]
fn missing_folder_is_skipped_silently() {
    let folder = Folder::new();
    record(
        folder.path("нет/events.db").as_str(),
        &event(&Json::Null, ""),
    );
    assert!(!folder.root.join("нет").exists());
    record("", &event(&Json::Null, ""));
    record("events.db", &event(&Json::Null, ""));
    assert!(!std::path::Path::new("events.db.jsonl").exists());
}

#[test]
fn every_decision_is_recorded() {
    let folder = Folder::new();
    folder.write("app/src/main.rs", b"fn main() {}\n");
    let root = folder.index("app");
    let mut config = config(&[(root.as_str(), "app")]);
    config.events_db = Some(folder.path("events.db"));
    let file = format!("{root}/src/main.rs");
    let path = Json::text(file.as_str());
    let command = "ж".repeat(300);
    for (tool, input) in [
        ("Read", object(&[("file_path", path.clone())])),
        (
            "Read",
            object(&[("file_path", path), ("limit", Json::Int(1))]),
        ),
        ("Edit", object(&[])),
        (
            "Glob",
            object(&[
                ("pattern", Json::text("*.rs")),
                ("path", Json::text("/etc")),
            ]),
        ),
        ("Bash", object(&[("command", Json::text(command.as_str()))])),
    ] {
        verdict(&config, payload(tool, input, "/").as_str(), "");
    }
    ci_guard::roots_context(&config, "", Instant::now());
    let mut found = Vec::new();
    for row in lines(folder.path("events.db.jsonl").as_str()) {
        let target = row.get("target").unwrap().as_str().unwrap_or("-");
        let decision = row.get("decision").unwrap().as_str().unwrap();
        found.push(format!(
            "{decision} {target} {}",
            row.get("details").unwrap().to_text()
        ));
    }
    let app = "{\"repo\":\"app\"}";
    assert_eq!(
        found,
        [
            format!("deny {file} {app}"),
            format!("allow {file} {app}"),
            "skip  null".to_string(),
            "skip *.rs /etc null".to_string(),
            format!("skip {} null", "ж".repeat(200)),
            "inject - {\"roots\":1}".to_string(),
        ]
    );
}

/// Каждый поток открывает файлы заново, как отдельный процесс: `flock` их различает.
#[test]
fn concurrent_writers_do_not_mix_lines() {
    let folder = Folder::new();
    let db = folder.path("events.db");
    let mut threads = Vec::new();
    for writer in 0..8 {
        let db = db.clone();
        threads.push(std::thread::spawn(move || {
            for number in 0..100 {
                let reason = format!("{writer}-{number}-{}", "ж".repeat(3_000));
                record(db.as_str(), &event(&Json::Null, reason.as_str()));
            }
        }));
    }
    for thread in threads {
        thread.join().unwrap();
    }
    let mut seen = std::collections::BTreeSet::new();
    // Восемьсот записей по 6 КБ не раз запускают и уборку: свежие строки она не трогает.
    for row in lines(format!("{db}.jsonl").as_str()) {
        let reason = row.get("reason").unwrap().as_str().unwrap();
        assert_eq!(reason.chars().filter(|c: &char| *c == 'ж').count(), 3_000);
        seen.insert(reason.trim_end_matches('ж').to_string());
    }
    assert_eq!(seen.len(), 800);
}

#[test]
fn cleaning_drops_only_the_old_beginning() {
    let folder = Folder::new();
    let old = "{\"ts\":\"2026-01-01T00:00:00.000Z\",\"n\":1}\n";
    let fresh = "{\"ts\":\"2026-06-01T00:00:00.000Z\",\"n\":2}\n";
    let path = folder.write(
        "j",
        format!("оборвано\n{old}{old}{fresh}{fresh}").as_bytes(),
    );
    clean(path.as_str(), "2026-05-01T00:00:00.000Z").unwrap();
    assert_eq!(
        std::fs::read_to_string(path.as_str()).unwrap(),
        format!("{fresh}{fresh}")
    );
    clean(path.as_str(), "2026-05-01T00:00:00.000Z").unwrap();
    assert_eq!(
        std::fs::read_to_string(path.as_str()).unwrap(),
        format!("{fresh}{fresh}")
    );
    clean(path.as_str(), "2027-01-01T00:00:00.000Z").unwrap();
    assert_eq!(std::fs::read_to_string(path.as_str()).unwrap(), "");
}
