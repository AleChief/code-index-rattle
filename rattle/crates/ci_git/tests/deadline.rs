//! Срок вызова: на каком бы шаге он ни вышел, работа заканчивается, а ответ — либо полный,
//! либо отказ, но не часть.

mod common;

use ci_git::oid::Oid;
use ci_json::Json;
use common::writer::{branch, commit_data, init, loose, tree_data};
use common::{Folder, ask, ask_until, commit_file, golden_repos, str_at};
use std::time::{Duration, Instant};

const LATE: &str = "tool_timeout_sec";

const CALLS: [(&str, &str); 7] = [
    ("git_log", r#"{"repo":"demo"}"#),
    ("git_log", r#"{"repo":"demo","rev":"HEAD^{/.*(a|b)*c}"}"#),
    ("git_show_file", r#"{"repo":"demo","path":"tool.py"}"#),
    ("git_changed_files", r#"{"repo":"demo","from":"HEAD~2"}"#),
    (
        "git_diff",
        r#"{"repo":"demo","from":"HEAD~2","path":"tool.py"}"#,
    ),
    (
        "git_changed_functions",
        r#"{"repo":"demo","from":"HEAD~2"}"#,
    ),
    (
        "git_changes_by_object",
        r#"{"repo":"demo","from":"HEAD~2"}"#,
    ),
];

/// Ответ без времени, когда он дан.
fn timeless(reply: &Json) -> String {
    let mut text = reply.to_text();
    let mark = "\"resolved_at\":\"";
    let mut from = 0;
    while let Some(at) = text[from..].find(mark) {
        from += at + mark.len();
        let end = from + text[from..].find('"').unwrap();
        text.replace_range(from..end, "");
    }
    text
}

#[test]
fn an_interrupted_call_never_answers_in_part() {
    let folder = golden_repos("interrupted");
    let root = folder.at("main");
    for (tool, args) in CALLS {
        let started = Instant::now();
        let whole = timeless(&ask(&root, tool, args));
        let step = started.elapsed() / 60;
        let mut late = 0;
        for number in 0..80 {
            let (reply, _) = ask_until(&root, tool, args, step * number);
            if str_at(&reply, "error").contains(LATE) {
                late += 1;
            } else {
                assert_eq!(timeless(&reply), whole, "{tool} {args}");
            }
        }
        assert!(late > 0, "{tool} {args}");
    }
}

fn stops(folder: &Folder, tool: &str, args: &str) {
    let limit = Duration::from_millis(500);
    let (reply, spent) = ask_until(&folder.at("a"), tool, args, limit);
    let text = reply.to_text();
    assert!(text.contains(LATE), "{tool} {args}: {text:.300}");
    assert!(spent.as_secs() < 15, "{tool} {args}: {spent:?}");
}

/// Каждый шаг выражения проверяется на каждом знаке: без срока это часы.
#[test]
fn a_heavy_expression_is_interrupted() {
    let folder = Folder::new("late-regex");
    let git = "a/.git";
    init(&folder, git);
    let tree = loose(&folder, git, "tree", b"");
    let message = "a".repeat(4_000_000);
    let commit = loose(
        &folder,
        git,
        "commit",
        &commit_data(&tree, &[], 5, &message),
    );
    branch(&folder, git, "main", &commit);
    let pattern = "((a?){100}){100}b";
    let args = format!(r#"{{"repo":"demo","rev":"HEAD^{{/{pattern}}}"}}"#);
    stops(&folder, "git_log", &args);
}

/// Небольшие деревья, которые многократно ссылаются друг на друга, описывают 10^30 папок.
#[test]
fn an_endless_tree_is_interrupted() {
    let folder = Folder::new("late-trees");
    let git = "a/.git";
    init(&folder, git);
    let mut below = loose(&folder, git, "tree", b"");
    let names: Vec<String> = (100..1100).map(|n: i32| n.to_string()).collect();
    for _ in 0..10 {
        let entries: Vec<(&str, &str, Oid)> = names
            .iter()
            .map(|name: &String| ("40000", name.as_str(), below))
            .collect();
        below = loose(&folder, git, "tree", &tree_data(&entries));
    }
    let empty = loose(&folder, git, "tree", b"");
    let first = loose(&folder, git, "commit", &commit_data(&empty, &[], 5, "а"));
    let second = loose(
        &folder,
        git,
        "commit",
        &commit_data(&below, &[first], 6, "б"),
    );
    branch(&folder, git, "main", &second);
    let args = r#"{"repo":"demo","from":"HEAD~1","path":"100"}"#;
    stops(&folder, "git_diff", args);
    let args = r#"{"repo":"demo","from":"HEAD~1"}"#;
    for tool in ["git_changed_files", "git_changed_functions"] {
        stops(&folder, tool, args);
    }
}

/// Строки повторяются так, что самых редких нет и точный поиск разреза перебирает всё.
#[test]
fn a_heavy_comparison_is_interrupted() {
    let folder = Folder::new("late-diff");
    let git = "a/.git";
    init(&folder, git);
    let mut versions = Vec::new();
    for shift in [7_919usize, 104_729] {
        let mut text = Vec::new();
        for number in 0..1_500_000usize {
            let line = number.wrapping_mul(shift) % 1_009 * (number % 3 + 1);
            text.extend_from_slice(format!("{line}\n").as_bytes());
        }
        versions.push(text);
    }
    let first = commit_file(&folder, git, "f", &versions[0], &[]);
    let second = commit_file(&folder, git, "f", &versions[1], &[first]);
    branch(&folder, git, "main", &second);
    stops(
        &folder,
        "git_diff",
        r#"{"repo":"demo","from":"HEAD~1","path":"f"}"#,
    );
}
