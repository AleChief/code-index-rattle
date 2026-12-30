//! Ответы живого оригинала: те же репозитории, те же аргументы, тот же текст.
//!
//! Эталон снимает `compare/ci_git/golden.py`. Не сравнивается только время «сейчас».

mod common;

use ci_git::GitRepo;
use ci_json::Json;
use ci_tools::Limits;
use ci_tools::bindings::NoBindings;

/// Алиас, папка и `git_path`, как в `golden.py`.
const REPOS: [(&str, &str, Option<&str>); 7] = [
    ("main", "main", None),
    ("base", "main/base", None),
    ("tree", "tree", None),
    ("bare", "broken", Some("bare.git")),
    ("shallow", "shallow", None),
    ("empty", "empty", None),
    ("broken", "broken", None),
];

/// От `resolved_at` остаётся смещение: `…+03:00`.
fn without_now(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("\"resolved_at\":\"") {
        let from = at + "\"resolved_at\":\"".len();
        let to = from + rest[from..].find('"').unwrap();
        let value = &rest[from..to];
        out.push_str(&rest[..from]);
        match value.get(11..19) {
            Some(time) if time.as_bytes()[2] == b':' => {
                out.push('…');
                out.push_str(&value[19..]);
            }
            _ => out.push_str(value),
        }
        rest = &rest[to..];
    }
    out.push_str(rest);
    out
}

#[test]
fn answers_like_the_original() {
    let folder = common::golden_repos("original");
    let root = folder.path.to_str().unwrap();
    let mut wrong = Vec::new();
    let mut total = 0;
    let cases = String::from_utf8(common::fixture("answers.jsonl")).unwrap();
    for line in cases.lines() {
        let case = Json::parse(line).unwrap();
        let tool = case.get("tool").unwrap().as_str().unwrap();
        let args = case.get("args").unwrap();
        let wanted = case.get("text").unwrap().as_str().unwrap();
        let is_error = case.get("is_error").is_some();
        let alias = args.get("repo").and_then(|v: &Json| v.as_str()).unwrap();
        let (_, place, git_path) = REPOS.iter().find(|r| r.0 == alias).unwrap();
        std::fs::create_dir_all(folder.path.join(place)).unwrap();
        let index = common::index_of(&folder.at(place));
        let git_path = git_path.map(|p: &str| folder.at(p));
        let repo = GitRepo {
            alias,
            index: &index,
            git_path: git_path.as_deref(),
            language: "",
            bindings: &NoBindings,
            modules: &[],
        };
        let reply = ci_git::call(&repo, tool, args, &Limits::standard()).unwrap();
        let mut payload = Json::parse(&reply.text).unwrap_or(Json::Null);
        ci_tools::page::finish(&mut payload, tool, args, false);
        payload.sort_keys();
        let text = if payload == Json::Null {
            reply.text.clone()
        } else {
            payload.to_text()
        };
        let text = without_now(&text).replace(root, "{ROOT}");
        total += 1;
        if text != wanted || reply.is_error != is_error {
            wrong.push(format!(
                "{tool} {}\n  было: {wanted}\n  порт: {text}",
                args.to_text()
            ));
        }
    }
    assert!(total > 300, "вызовов {total}");
    assert!(
        wrong.is_empty(),
        "расхождений {} из {total}:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}
