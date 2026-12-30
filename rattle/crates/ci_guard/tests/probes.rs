//! Набор проб оригинала (`tests/probes/probes.json`) на временных репозиториях.

mod common;

use ci_json::Json;
use common::{Folder, config, payload, verdict};

#[test]
fn original_probes() {
    let folder = Folder::new();
    for name in ["one", "two", "three"] {
        folder.write(
            format!("{name}/Cargo.toml").as_str(),
            b"[package]\nname = \"x\"\n",
        );
        folder.write(format!("{name}/Cargo.lock").as_str(), b"# lock\n");
        folder.write(format!("{name}/.gitignore").as_str(), b"target\n");
        folder.write(format!("{name}/README.md").as_str(), b"# x\n");
        folder.write(format!("{name}/src/main.rs").as_str(), b"fn main() {}\n");
        folder.write(format!("{name}/target/release/x.d").as_str(), b"x\n");
        folder.index(name);
    }
    folder.write("plain/readme.txt", b"x\n");
    let (one, two, three) = (folder.path("one"), folder.path("two"), folder.path("three"));
    let roots = config(&[
        (one.as_str(), "one"),
        (two.as_str(), "two"),
        (three.as_str(), "three"),
    ]);
    let places = [
        ("{REPO1}", one.clone()),
        ("{REPO2}", two.clone()),
        ("{REPO3}", three.clone()),
        ("{NOINDEX}", folder.path("plain")),
        ("{NOREPO}", folder.path("absent")),
    ];
    let mut text = include_str!("probes.json").to_string();
    for (name, path) in &places {
        text = text.replace(name, path.as_str());
    }
    let probes = Json::parse(text.as_str()).unwrap();
    let mut failures = Vec::new();
    let probes = probes.as_array().unwrap();
    for probe in probes {
        let word = |key: &str| probe.get(key).and_then(|v: &Json| v.as_str()).unwrap_or("");
        let input = match probe.get("input") {
            Some(input) => input.clone(),
            None => common::object(&[("command", Json::text(word("cmd")))]),
        };
        // Единственный ключ запуска в наборе — `--mcp-prefix`.
        let prefix = match probe.get("args").and_then(|v: &Json| v.as_array()) {
            Some(args) => args[1].as_str().unwrap(),
            None => "",
        };
        let call = payload(word("tool"), input, word("cwd"));
        let (decision, answer) = verdict(&roots, call.as_str(), prefix);
        let wanted = word("want");
        if decision != wanted || !answer.contains(word("contains")) {
            failures.push(format!("{}: ждали {wanted}, вышло {decision}", word("n")));
        }
    }
    assert!(probes.len() > 70);
    assert!(failures.is_empty(), "{failures:#?}");
}
