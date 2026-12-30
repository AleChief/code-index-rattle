//! Ответы порта для сверки с оригиналом: таблицы его индекса приходят из stdin
//! (`original dump КОРЕНЬ`), вызовы лежат в файле.
//!
//! `port КОРЕНЬ ВЫЗОВЫ.jsonl < таблицы > ответы.jsonl`

#[path = "../../../crates/ci_bsl_tools/tests/support/mod.rs"]
mod support;

use ci_json::Json;
use std::io::{BufRead, Write};
use support::Loader;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut loader = Loader::default();
    let mut table = String::new();
    let mut columns = Vec::new();
    for line in std::io::stdin().lock().lines() {
        let line = Json::parse(&line.unwrap()).unwrap();
        match line.get("table") {
            Some(name) => {
                table = name.as_str().unwrap().to_string();
                let names = line.get("columns").unwrap().as_array().unwrap();
                columns = names.iter().map(|name| name.as_str().unwrap().to_string()).collect();
            }
            None => loader.add(&table, &columns, line.as_array().unwrap()),
        }
    }
    let tables = loader.finish(&args[1]);
    let repo = tables.repo();
    let mut out = std::io::stdout().lock();
    for line in std::fs::read_to_string(&args[2]).unwrap().lines() {
        let call = Json::parse(line).unwrap();
        let kind = call.get("kind").unwrap().as_str().unwrap();
        let started = std::time::Instant::now();
        let answer = support::answer(&repo, kind, call.get("args").unwrap());
        let ms = started.elapsed().as_millis();
        writeln!(out, "{{\"ms\":{ms},\"out\":{}}}", answer.to_text()).unwrap();
    }
}
