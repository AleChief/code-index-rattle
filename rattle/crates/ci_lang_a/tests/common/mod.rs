//! Печать разбора в том же виде, что у `rattle/compare/ci_lang_a/expected.py`.

use ci_base::types::ParseResult;

fn one(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t")
}

fn opt(text: &Option<String>) -> String {
    match text {
        Some(value) => one(value.as_str()),
        None => "-".to_string(),
    }
}

pub fn render(r: &ParseResult) -> String {
    let mut out = String::new();
    for f in &r.functions {
        out.push_str(&format!(
            "F {} | {} | {}-{} | {} | {} | {} | {} | {}\n",
            one(&f.name),
            opt(&f.qualified_name),
            f.line_start,
            f.line_end,
            opt(&f.args),
            opt(&f.return_type),
            opt(&f.docstring),
            if f.is_async { "async" } else { "-" },
            &f.node_hash[..12]
        ));
    }
    for c in &r.classes {
        out.push_str(&format!(
            "C {} | {}-{} | {} | {} | {}\n",
            one(&c.name),
            c.line_start,
            c.line_end,
            opt(&c.bases),
            opt(&c.docstring),
            &c.node_hash[..12]
        ));
    }
    for i in &r.imports {
        out.push_str(&format!(
            "I {} | {} | {} | {} | {}\n",
            opt(&i.module),
            opt(&i.name),
            opt(&i.alias),
            i.kind,
            i.line
        ));
    }
    for v in &r.variables {
        out.push_str(&format!(
            "V {} | {} | {}\n",
            one(&v.name),
            opt(&v.value),
            v.line
        ));
    }
    for c in &r.calls {
        out.push_str(&format!(
            "L {} > {} : {}\n",
            one(&c.caller),
            one(&c.callee),
            c.line
        ));
    }
    out.push_str(&format!("N {}\n", r.lines_total));
    out
}

/// Сверяет каждый кусок `source` (между строками `----`) с ожиданием эталона.
/// Возвращает число кусков.
pub fn check(language: &str, path: &str, source: &str, expected: &str) -> usize {
    let pieces: Vec<&str> = source.split("\n----\n").collect();
    let answers: Vec<&str> = expected.split("----\n").collect();
    assert_eq!(
        pieces.len(),
        answers.len(),
        "{path}: кусков и ожиданий поровну"
    );
    let mut at = 0;
    while at < pieces.len() {
        let result = ci_lang_a::parse(language, pieces[at], path).expect("язык поддержан");
        assert_eq!(
            answers[at],
            render(&result),
            "{path}, кусок {at}: слева эталон\n{}",
            pieces[at]
        );
        at += 1;
    }
    at
}
