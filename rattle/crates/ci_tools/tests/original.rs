//! Ответы живого оригинала 1.29.1 на 395 вызовов: те же файлы, те же аргументы, тот же JSON.
//!
//! Эталон снимает `compare/ci_tools/fixture.py`. Не сравниваются номера строк базы
//! (`id`, `file_id`), время индексации, размеры сжатого текста и замечания сервера
//! о ключах и языке. Репозиторий `onec` записан без языка 1С: привязки 1С сверяет `ci_bsl_tools`.

#[path = "common/fixtures.rs"]
mod fixtures;

use ci_json::Json;
use ci_tools::check;

const SKIPPED: [&str; 8] = [
    "id",
    "file_id",
    "indexed_at",
    "compressed_bytes",
    "search_param_conflict",
    "unknown_params",
    "unknown_params_note",
    "unknown_language",
];

fn strip(value: &mut Json) {
    match value {
        Json::Object(fields) => {
            fields.retain(|field| !SKIPPED.contains(&field.0.as_str()));
            for (_, inner) in fields {
                strip(inner);
            }
        }
        Json::Array(items) => {
            for item in items {
                strip(item);
            }
        }
        _ => {}
    }
}

/// Причину ошибки в выражении оригинал теряет, а порт дописывает: см. DIFFERENCES.md.
fn without_reason(answer: &mut Json) {
    let Json::Object(fields) = answer else {
        return;
    };
    for (key, value) in fields {
        let Some(text) = value.as_str() else {
            continue;
        };
        if key != "error" {
            continue;
        }
        if let Some((start, reason)) = text.split_once("невалидный regex: ") {
            assert!(reason.contains("\nerror: "), "причины нет: {text}");
            *value = Json::String(format!("{start}невалидный regex"));
        }
    }
}

/// Совпадает ли ответ порта с эталоном; иначе — чем он отличается.
fn mismatch(case: &Json, text: &str, is_error: bool) -> Option<String> {
    if let Some(refusal) = case.get("refusal") {
        // Перечень неизвестных ключей дописывает к отказу сервер.
        let refusal = refusal.as_str().unwrap();
        // `isError` у ответа с полем `error` ставит сервер.
        let is_error = is_error || text.starts_with(r#"{"error":"#);
        let fits = refusal == text || refusal.starts_with(format!("{text}. Ключ").as_str());
        if is_error && fits {
            return None;
        }
        return Some(format!("отказ: {refusal}\n  порт: {text}"));
    }
    if is_error {
        return Some(format!("порт отказал: {text}"));
    }
    if let Some(raw) = case.get("raw") {
        if raw.as_str() == Some(text) {
            return None;
        }
        return Some(format!("текст: {raw:?}\n  порт: {text}"));
    }
    let mut wanted = case.get("answer").unwrap().clone();
    strip(&mut wanted);
    wanted.sort_keys();
    let wanted = wanted.to_text();
    let mut found = match Json::parse(text) {
        Ok(found) => found,
        Err(_) => return Some(format!("порт ответил не JSON: {text}")),
    };
    strip(&mut found);
    without_reason(&mut found);
    found.sort_keys();
    if found.to_text() == wanted {
        return None;
    }
    Some(format!("было: {wanted}\n  порт: {}", found.to_text()))
}

#[test]
fn answers_like_the_original() {
    let folder = fixtures::Folder::new("original");
    let repos = folder.repos();
    let mut wrong = Vec::new();
    let mut total = 0;
    for line in fixtures::read("answers.jsonl").lines() {
        let case = Json::parse(line).unwrap();
        let tool = case.get("tool").unwrap().as_str().unwrap();
        let args = case.get("args").unwrap();
        let mut reply = ci_tools::call(&repos, tool, args);
        // Значения сервер проверяет до вызова.
        if let Err(message) = check::core(tool, args).and_then(|_| check::negative(args, &[])) {
            reply.text = Json::Object(vec![("error".to_string(), Json::String(message))]).to_text();
            reply.is_error = true;
        }
        if let Ok(mut payload) = Json::parse(reply.text.as_str()) {
            // Продолжение страницы дописывает сервер.
            if ci_tools::page::finish(&mut payload, tool, args, false) {
                reply.text = payload.to_text();
            }
        }
        total += 1;
        if let Some(text) = mismatch(&case, reply.text.as_str(), reply.is_error) {
            wrong.push(format!("{tool} {}\n  {text}", args.to_text()));
        }
    }
    assert_eq!(total, 395);
    assert!(
        wrong.is_empty(),
        "расхождений {}:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}
