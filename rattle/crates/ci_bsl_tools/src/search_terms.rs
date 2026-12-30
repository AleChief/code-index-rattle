//! `search_terms` — поиск процедур по словам: имя процедуры, имя и синоним объекта,
//! комментарий.

use crate::BslRepo;
use crate::cap::{wrap_error, wrap_with_meta};
use crate::common::empty_index_hint;
use crate::json::{count, object, set, str_of, text};
use crate::names::by_bytes;
use crate::pages;
use crate::trigrams::{self, Query};
use ci_bsl_graph::terms::{fold_text, split_identifier};
use ci_json::Json;
use ci_tools::Limits;
use ci_tools::page::{PageInfo, requested_offset, span};
use std::cmp::Ordering;

const OPERATORS: [&str; 6] = [" AND ", " OR ", " NOT ", "\"", "(", "*"];

const NO_TERMS: &str = "Таблица термов пуста — репо ещё не переиндексировано версией с \
    механическим обогащением (0.30.0+). Нужна полная переиндексация \
    (`bsl-indexer index <path> --force`); до неё используйте \
    grep_body/grep_code/search_function/get_function.";

const NO_MATCHES: &str = "0 совпадений. Триграммный поиск: запрос должен быть ≥3 символов; \
    слово ищется подстрокой, поэтому дайте его основу ('отправ' вместо \
    'отправка'), синоним понятия или OR-комбинацию. Точное имя \
    символа → find_symbol/get_function.";

/// Сколько лучших по BM25 совпадений пересортировывается по `relevance`.
const RERANK_POOL: usize = 1000;

/// Меньше — выше в выдаче: слов запроса не нашлось в термах, не нашлось в имени
/// процедуры, лишних слов в имени.
type Relevance = (usize, usize, usize);

/// BM25 снижает оценку длинным строкам, и процедура с подробным комментарием уходила
/// ниже одноимённой без комментария. Поэтому сначала считаются сами совпадения, имя
/// важнее комментария, а BM25 решает при равенстве.
fn relevance(words: &[String], proc_key: &str, terms: &str) -> Relevance {
    if words.is_empty() {
        return (0, 0, 0);
    }
    let name = match proc_key.rsplit_once("::") {
        Some((_, name)) => name,
        None => proc_key,
    };
    let name_words = split_identifier(name);
    let name_text = name_words.join(" ");
    let mut missed_terms = 0;
    let mut missed_name = 0;
    for word in words {
        if !terms.contains(word.as_str()) {
            missed_terms += 1;
        }
        if !name_text.contains(word.as_str()) {
            missed_name += 1;
        }
    }
    let mut extra = 0;
    for own in &name_words {
        if !words
            .iter()
            .any(|word: &String| own.contains(word.as_str()))
        {
            extra += 1;
        }
    }
    (missed_terms, missed_name, extra)
}

/// Слова запроса без операторов. Слово короче трёх символов тройками не найти.
fn plain_words(query: &str) -> Vec<String> {
    let mut out = Vec::new();
    for operator in OPERATORS {
        if query.contains(operator) {
            return out;
        }
    }
    for word in fold_text(query).split_whitespace() {
        if word.chars().nth(2).is_some() {
            out.push(word.to_string());
        }
    }
    out
}

/// Запрос с операторами остаётся как есть, слова без них объединяются через `OR`:
/// в FTS5 соседние слова означают «и», и длинный запрос почти всегда пуст.
fn rewrite(query: &str, words: &[String]) -> String {
    for operator in OPERATORS {
        if query.contains(operator) {
            return query.replace('ё', "е").replace('Ё', "Е");
        }
    }
    if words.is_empty() {
        return fold_text(query);
    }
    let mut quoted = Vec::with_capacity(words.len());
    for word in words {
        quoted.push(format!("\"{word}\""));
    }
    quoted.join(" OR ")
}

/// Сколько лучших совпадений взять, чтобы порядок не зависел от страницы: пересортировка
/// идёт порциями по `RERANK_POOL`.
fn pool_size(offset: usize, limit: usize, reranks: bool) -> usize {
    let need = offset.saturating_add(limit).saturating_add(1);
    if reranks {
        (need / RERANK_POOL + 1).saturating_mul(RERANK_POOL)
    } else {
        need
    }
}

fn rerank(found: &mut [(Relevance, Json)]) {
    let mut start = 0;
    while start < found.len() {
        let end = found.len().min(start + RERANK_POOL);
        // Сортировка устойчивая: при равенстве остаётся порядок BM25.
        found[start..end].sort_by(|a, b| a.0.cmp(&b.0));
        start = end;
    }
}

/// Найденная строка таблицы слов.
struct Hit {
    score: f64,
    proc_key: String,
    terms: String,
    signature: String,
}

/// Лучшие `pool` строк. При равных оценках порядок задаёт имя процедуры: номера строк
/// меняются с каждой перестройкой. Имя достаётся только строкам, которые проходят по оценке.
fn best_rows(repo: &BslRepo, query: &Query, pool: usize) -> Vec<Hit> {
    let mut scored = trigrams::search(query, repo.data);
    if pool > 0 && pool < scored.len() {
        let edge = scored[pool - 1].1;
        scored.retain(|row: &(usize, f64)| row.1 <= edge);
    }
    // Подряд строки читаются быстрее.
    scored.sort_by(|a, b| a.0.cmp(&b.0));
    let mut reader = repo.data.terms_reader();
    let mut out = Vec::with_capacity(scored.len());
    for (at, score) in scored {
        let row = reader.row(at);
        out.push(Hit {
            score,
            proc_key: row.proc_key.as_str().to_string(),
            terms: row.terms.as_str().to_string(),
            signature: row.signature.as_str().to_string(),
        });
    }
    out.sort_by(|a, b| match a.score.total_cmp(&b.score) {
        Ordering::Equal => by_bytes(a.proc_key.as_str(), b.proc_key.as_str()),
        other => other,
    });
    out.truncate(pool);
    out
}

/// Лучшие совпадения запроса FTS5 по одному BM25.
pub fn by_rank(repo: &BslRepo, query: &str, limit: usize) -> Vec<Json> {
    let mut out = Vec::new();
    if let Ok(parsed) = Query::parse(query) {
        for row in best_rows(repo, &parsed, limit) {
            out.push(object(vec![
                ("proc_key", text(row.proc_key.as_str())),
                ("signature", text(row.signature.as_str())),
                ("score", Json::Float(row.score)),
            ]));
        }
    }
    out
}

pub fn run(repo: &BslRepo, args: &Json, limits: &Limits) -> Json {
    let query = match str_of(args, "query") {
        Some(query) if !query.trim().is_empty() => query,
        _ => {
            let message = text("missing or empty parameter 'query' (string)");
            return wrap_error(object(vec![("error", message)]));
        }
    };
    let limit = match args.get("limit") {
        Some(limit) => ci_proved::bound(limit.as_i64().unwrap_or(20), 1, 200) as usize,
        None => 20,
    };
    let offset = requested_offset(args);
    let words = plain_words(query);
    let rewritten = rewrite(query, &words);
    let parsed = match Query::parse(rewritten.as_str()) {
        Ok(parsed) => parsed,
        Err(message) => {
            let error = format!("FTS-запрос '{query}' отвергнут: {message}");
            return wrap_error(object(vec![("error", Json::String(error))]));
        }
    };
    let pool = pool_size(offset, limit, !words.is_empty());
    let mut found = Vec::new();
    for row in best_rows(repo, &parsed, pool) {
        let order = relevance(&words, row.proc_key.as_str(), row.terms.as_str());
        let item = object(vec![
            ("proc_key", text(row.proc_key.as_str())),
            ("terms", text(row.terms.as_str())),
            ("signature", text(row.signature.as_str())),
            ("score", Json::Float(row.score)),
        ]);
        found.push((order, item));
    }
    rerank(&mut found);
    let page = span(found.len(), offset, limit);
    let info = PageInfo::open(offset, page.to - page.from, page.has_more);
    let mut results = Vec::new();
    for (_, item) in found.drain(page.from..page.to) {
        results.push(item);
    }
    let is_empty = results.is_empty();
    let mut out = object(vec![
        ("query", text(query)),
        ("fts_query", text(rewritten.as_str())),
        ("results", Json::Array(results)),
    ]);
    pages::put(&info, &mut out);
    if info.has_more {
        set(&mut out, "truncated", Json::Bool(true));
        set(&mut out, "limit", count(limit));
    }
    if is_empty {
        let hint = match empty_index_hint(repo) {
            Some(hint) => hint,
            None if repo.data.terms_count() == 0 => NO_TERMS,
            None => NO_MATCHES,
        };
        set(&mut out, "hint", text(hint));
    }
    wrap_with_meta("search_terms", out, Vec::new(), limits)
}
