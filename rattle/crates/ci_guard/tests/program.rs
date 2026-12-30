//! Контракт программы: код выхода всегда 0, при любой ошибке пустой stdout.

mod common;

use ci_json::Json;
use common::{Folder, object, payload};
use std::ffi::OsStr;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::process::{Command, Output, Stdio};

fn program(folder: &Folder) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_code-index-guard"));
    command
        .env_clear()
        .env("CODE_INDEX_GUARD_CONFIG", folder.path("guard.toml"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

fn run(mut command: Command, input: &[u8]) -> Output {
    let mut child = command.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let bytes = input.to_vec();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&bytes);
    });
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap();
    output
}

fn sample() -> (Folder, String) {
    let folder = Folder::new();
    folder.write("app/a.py", b"x = 1\n");
    let root = folder.index("app");
    folder.write(
        "guard.toml",
        format!("[[local]]\npath = \"{root}\"\nalias = \"app\"\n").as_bytes(),
    );
    let file = Json::String(format!("{root}/a.py"));
    let call = payload("Read", object(&[("file_path", file)]), "/");
    (folder, call)
}

#[test]
fn answers_and_keeps_the_exit_code() {
    let (folder, call) = sample();
    let good = run(program(&folder), call.as_bytes());
    assert_eq!(good.status.code(), Some(0));
    let text = String::from_utf8(good.stdout).unwrap();
    assert!(text.starts_with("{\"hookSpecificOutput\":{\"hookEventName\":\"PreToolUse\",\"permissionDecision\":\"deny\",\"permissionDecisionReason\":\"Read запрещён"));
    assert!(text.ends_with("}}\n"));

    let cut = &call.as_bytes()[..call.len() - 1];
    let mut spoiled = call.clone().into_bytes();
    spoiled[12] = 0xFF;
    let huge = vec![b' '; 65 * 1024 * 1024];
    let nested = "[".repeat(1_000_000);
    for input in [
        b"".as_slice(),
        cut,
        &spoiled,
        b"\xff\xfe\0",
        &huge,
        nested.as_bytes(),
    ] {
        let output = run(program(&folder), input);
        assert_eq!(output.status.code(), Some(0), "{} байт", input.len());
        assert!(output.stdout.is_empty(), "{} байт", input.len());
    }
}

#[test]
fn arguments_and_missing_config() {
    let (folder, call) = sample();
    let mut odd = program(&folder);
    odd.arg(OsStr::from_bytes(b"\xff"))
        .arg("--mcp-prefix")
        .arg("mcp__x__");
    let output = run(odd, call.as_bytes());
    assert_eq!(output.status.code(), Some(0));
    assert!(
        String::from_utf8(output.stdout)
            .unwrap()
            .contains(" mcp__x__read_file(repo=")
    );

    let mut listing = program(&folder);
    listing.arg("--list-roots");
    let text = String::from_utf8(run(listing, b"").stdout).unwrap();
    assert!(
        text.contains("SessionStart") && text.contains("/app → app\\n"),
        "{text}"
    );

    for arg in ["--list-roots", "x"] {
        let mut bare = program(&folder);
        bare.env("CODE_INDEX_GUARD_CONFIG", folder.path("нет.toml"))
            .arg(arg);
        let output = run(bare, call.as_bytes());
        assert_eq!((output.status.code(), output.stdout.len()), (Some(0), 0));
    }
}

/// Одновременные процессы пишут в один журнал.
#[test]
fn processes_share_the_journal() {
    let (folder, call) = sample();
    let config = std::fs::read_to_string(folder.path("guard.toml")).unwrap();
    let journal = folder.path("events.db");
    folder.write(
        "guard.toml",
        format!("events_db = \"{journal}\"\n{config}").as_bytes(),
    );
    let mut children = Vec::new();
    for _ in 0..40 {
        let mut child = program(&folder).spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(call.as_bytes())
            .unwrap();
        children.push(child);
    }
    for child in children {
        assert_eq!(child.wait_with_output().unwrap().status.code(), Some(0));
    }
    let text = std::fs::read_to_string(format!("{journal}.jsonl")).unwrap();
    assert_eq!(text.lines().count(), 40);
    for line in text.lines() {
        assert_eq!(
            Json::parse(line).unwrap().get("decision").unwrap().as_str(),
            Some("deny")
        );
    }
}
