//! Инструменты 1С без сервера: от исходных файлов до ответа. На диск ничего не пишет.
//!
//! `calls ПАПКА ВЫЗОВЫ.jsonl > ОТВЕТЫ.jsonl`, строка вызова — `{"name": …, "args": {…}}`,
//! строка ответа — `{"ms": …, "text": …}` или `null`, если ответить должен `ci_tools`.
//! `calls ПАПКА` печатает названия инструментов.

use ci_json::Json;
use ci_tools::Limits;
use std::io::Write;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let index = ci_index::build_index(&args[1], &ci_index::default_options()).unwrap();
    let bsl = ci_bsl::open(&index, &index.root).unwrap();
    let mut out = std::io::stdout().lock();
    if args.len() < 3 {
        for spec in bsl.specs() {
            writeln!(out, "{}", spec.name).unwrap();
        }
        return;
    }
    let alias = "repo";
    for line in std::fs::read_to_string(&args[2]).unwrap().lines() {
        let call = Json::parse(line).unwrap();
        let name = call.get("name").unwrap().as_str().unwrap();
        let arguments = call.get("args").unwrap();
        let started = Instant::now();
        let reply = ci_bsl::call(alias, &index, &bsl, name, arguments, &Limits::standard());
        let ms = started.elapsed().as_millis();
        match reply {
            Some(reply) => {
                let text = Json::String(reply.text).to_text();
                writeln!(out, "{{\"ms\":{ms},\"text\":{text}}}").unwrap();
            }
            None => writeln!(out, "null").unwrap(),
        }
    }
}
