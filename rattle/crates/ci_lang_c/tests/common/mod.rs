//! Печать разбора в том же виде, что у `rattle/compare/ci_lang_c/expected.py`.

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
            "F {} | {} | {}-{} | {} | {} | {} | {} | {} | {} | {}\n",
            one(&f.name),
            opt(&f.qualified_name),
            f.line_start,
            f.line_end,
            opt(&f.args),
            opt(&f.return_type),
            opt(&f.docstring),
            if f.is_async { "async" } else { "-" },
            opt(&f.override_type),
            opt(&f.override_target),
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
    if let Some(i) = &r.incomplete {
        out.push_str(&format!(
            "X {} | {}\n",
            i.line.unwrap_or(0),
            i.missing.join(", ")
        ));
    }
    out.push_str(&format!("N {}\n", r.lines_total));
    out
}

/// Сверить разбор с ожиданием эталона.
#[allow(dead_code)]
pub fn check(language: &str, name: &str, source: &str, expected: &str) {
    let result = match ci_lang_c::parse(language, source, name) {
        Some(result) => result,
        None => panic!("{name}: язык {language} не разобран"),
    };
    let got = render(&result);
    let mut a = expected.lines();
    let mut b = got.lines();
    loop {
        let (x, y) = (a.next(), b.next());
        assert_eq!(x, y, "{name}: слева эталон, справа порт");
        if x.is_none() {
            return;
        }
    }
}
