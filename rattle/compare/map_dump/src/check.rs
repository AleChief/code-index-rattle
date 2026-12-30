//! Сверка словарей индекса с его записями.

use crate::object;
use ci_base::index::{Category, Index, Ref};
use ci_base::segment::{Names, Texts};
use ci_bsl_store::Tables;
use ci_json::Json;
use ci_words::pieces::Pieces;
use ci_words::tokens::tokenize;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write};

/// Ключ словаря и записи, у которых он есть.
type Expected = BTreeMap<String, BTreeSet<(usize, usize)>>;

struct Report<'a> {
    out: &'a mut dyn Write,
}

impl Report<'_> {
    fn put(&mut self, key: &str, table: &str, title: &str, wrong: &[String]) -> io::Result<()> {
        let shown: Vec<&str> = wrong.iter().take(3).map(|text| text.as_str()).collect();
        let actual = if wrong.is_empty() {
            "ok".to_string()
        } else {
            format!("расхождений {}: {}", wrong.len(), shown.join("; "))
        };
        let line = object(vec![
            ("check", Json::text(key)),
            ("table", Json::text(table)),
            ("title", Json::text(title)),
            ("ok", Json::Bool(wrong.is_empty())),
            ("actual", Json::String(actual)),
        ]);
        writeln!(self.out, "{}", line.to_text())
    }
}

fn places(found: &[Ref]) -> BTreeSet<(usize, usize)> {
    found.iter().map(|at| (at.file, at.item)).collect()
}

fn differ(
    what: &str,
    want: &BTreeSet<(usize, usize)>,
    got: &BTreeSet<(usize, usize)>,
) -> Option<String> {
    if want == got {
        return None;
    }
    let missing: Vec<_> = want.difference(got).take(3).collect();
    let extra: Vec<_> = got.difference(want).take(3).collect();
    Some(format!("«{what}»: нет {missing:?}, лишние {extra:?}"))
}

/// Слова текстов: у `docs` номер записи и её столбцы.
fn words(
    report: &mut Report,
    index: &Index,
    kind: Texts,
    table: &str,
    docs: &[((usize, usize), Vec<String>)],
) -> io::Result<()> {
    let mut expected = Expected::new();
    let mut total = 0u64;
    for (at, columns) in docs {
        for column in columns {
            for token in tokenize(column.as_str()) {
                total += 1;
                expected.entry(token).or_default().insert(*at);
            }
        }
    }
    let mut wrong = Vec::new();
    let mut lost: BTreeSet<(usize, usize)> = BTreeSet::new();
    for (token, want) in &expected {
        let phrase = [token.clone()];
        let mut got = BTreeSet::new();
        for found in index.matches(kind, &phrase, false) {
            got.insert((found.at.file, found.at.item));
        }
        lost.extend(want.difference(&got).copied());
        wrong.extend(differ(token, want, &got));
    }
    let totals = index.totals(kind);
    if totals != (docs.len(), total) {
        wrong.push(format!(
            "записей и слов {totals:?} вместо {:?}",
            (docs.len(), total)
        ));
    }
    let title = format!("{table}: слова в поиске те же, что в записях");
    report.put(&format!("fts.{table}"), table, &title, &wrong)?;
    // Записи, которые поиск знает целиком: по ним карта считает `ftscount`.
    let mut known = Vec::new();
    let mut row = 0;
    for (at, _) in docs {
        row += 1;
        if !lost.contains(at) {
            known.push(Json::Int(if kind == Texts::Files {
                at.0 as i64 + 1
            } else {
                row
            }));
        }
    }
    let line = object(vec![
        ("known", Json::text(table)),
        ("rows", Json::Array(known)),
    ]);
    writeln!(report.out, "{}", line.to_text())
}

fn text(value: &Option<String>) -> String {
    value.clone().unwrap_or_default()
}

fn names(
    report: &mut Report,
    index: &Index,
    kind: Names,
    key: &str,
    table: &str,
    expected: &Expected,
) -> io::Result<()> {
    let mut wrong = Vec::new();
    for (name, want) in expected {
        let got = places(&index.places(kind, name.as_str()));
        wrong.extend(differ(name, want, &got));
    }
    // И обратно: имён, которых в записях нет, в словаре быть не должно.
    for (name, refs) in index.select(kind, "", &|_| true) {
        if !expected.contains_key(&name) {
            wrong.push(format!("«{name}»: лишнее имя, записи {:?}", places(&refs)));
        }
    }
    let title = format!("{table}: поиск по имени ({key}) находит все записи");
    report.put(&format!("names.{key}"), table, &title, &wrong)
}

fn add(expected: &mut Expected, name: &str, at: (usize, usize)) {
    expected.entry(name.to_string()).or_default().insert(at);
}

/// Отбор файлов для `grep_*`: файл со словом обязан попасть в отобранные.
fn grep(report: &mut Report, index: &Index) -> io::Result<()> {
    for (category, key, table) in [
        (Category::Code, "code", "file_contents"),
        (Category::Text, "text", "text_contents"),
    ] {
        let mut expected: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
        for (file, info) in index.files.iter().enumerate() {
            let is_wanted = match category {
                Category::Code => info.category == Category::Code && !info.oversize,
                Category::Text => info.is_text(),
            };
            if is_wanted {
                for token in tokenize(index.text(file).as_str()) {
                    expected.entry(token).or_default().insert(file);
                }
            }
        }
        let mut wrong = Vec::new();
        for (token, files) in &expected {
            let piece: Vec<Vec<char>> = token.chars().map(|c| vec![c]).collect();
            let Some(pieces) = Pieces::of(&[piece]) else {
                continue;
            };
            let Some(flags) = index.files_with(category, &pieces) else {
                continue;
            };
            for file in files {
                if !flags[*file] {
                    wrong.push(format!("«{token}»: пропущен {}", index.files[*file].path));
                }
            }
        }
        let title = format!("{table}: отбор файлов для grep не теряет ни одного слова");
        report.put(&format!("grep.{key}"), table, &title, &wrong)?;
    }
    Ok(())
}

fn code(report: &mut Report, index: &Index) -> io::Result<()> {
    let kinds = [
        (Names::Functions, "functions", "functions"),
        (Names::Qualified, "qualified", "functions"),
        (Names::Overriders, "overriders", "functions"),
        (Names::Classes, "classes", "classes"),
        (Names::Variables, "variables", "variables"),
        (Names::Imports, "imports", "imports"),
        (Names::Modules, "modules", "imports"),
        (Names::Callees, "callees", "calls"),
        (Names::Callers, "callers", "calls"),
    ];
    let mut all: Vec<Expected> = vec![Expected::new(); kinds.len()];
    let mut functions = Vec::new();
    let mut classes = Vec::new();
    let mut files = Vec::new();
    for (file, info) in index.files.iter().enumerate() {
        let rows = index.rows(file);
        for (item, row) in rows.functions.iter().enumerate() {
            let at = (file, item);
            add(&mut all[0], &row.name, at);
            if let Some(name) = &row.qualified_name {
                add(&mut all[1], name, at);
            }
            if let (Some(_), Some(name)) = (&row.override_type, &row.override_target) {
                add(&mut all[2], name, at);
            }
            functions.push((
                at,
                vec![
                    row.name.clone(),
                    text(&row.qualified_name),
                    text(&row.docstring),
                    index.body(file, &row.body),
                ],
            ));
        }
        for (item, row) in rows.classes.iter().enumerate() {
            add(&mut all[3], &row.name, (file, item));
            let columns = vec![
                row.name.clone(),
                text(&row.docstring),
                index.body(file, &row.body),
            ];
            classes.push(((file, item), columns));
        }
        for (item, row) in rows.variables.iter().enumerate() {
            add(&mut all[4], &row.name, (file, item));
        }
        for (item, row) in rows.imports.iter().enumerate() {
            for name in [&row.name, &row.alias].into_iter().flatten() {
                add(&mut all[5], name, (file, item));
            }
            if let Some(module) = &row.module {
                add(&mut all[6], module, (file, item));
            }
        }
        let calls = index.calls(file);
        for item in 0..calls.len() {
            if let Some(call) = calls.get(item) {
                add(&mut all[7], call.callee, (file, item));
                add(&mut all[8], call.caller, (file, item));
            }
        }
        if info.is_text() {
            files.push(((file, 0), vec![index.text(file).to_string()]));
        }
    }
    words(report, index, Texts::Functions, "functions", &functions)?;
    words(report, index, Texts::Classes, "classes", &classes)?;
    words(report, index, Texts::Files, "text_contents", &files)?;
    for (at, (kind, key, table)) in kinds.into_iter().enumerate() {
        names(report, index, kind, key, table, &all[at])?;
    }
    grep(report, index)
}

/// Списки данных 1С: рёбра графа, экспортные процедуры и тройки букв в словах процедур.
fn bsl(report: &mut Report, tables: &Tables) -> io::Result<()> {
    let mut from: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut to: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for edge in tables.call_graph() {
        if edge.call_type == "direct" {
            let shown = format!("{edge:?}");
            from.entry(edge.caller_proc_key.as_str())
                .or_default()
                .push(shown.clone());
            if let Some(key) = &edge.callee_proc_key {
                to.entry(key.as_str()).or_default().push(shown);
            }
        }
    }
    for (expected, is_from, key) in [(&from, true, "edges_from"), (&to, false, "edges_to")] {
        let mut wrong = Vec::new();
        for (name, want) in expected {
            let got = if is_from {
                tables.edges_from(name)
            } else {
                tables.edges_to(name)
            };
            let got: Vec<String> = got.iter().map(|edge| format!("{edge:?}")).collect();
            if got != *want {
                wrong.push(format!("{name}: {} рёбер вместо {}", got.len(), want.len()));
            }
        }
        let title = "proc_call_graph: рёбра процедуры находятся все";
        report.put(&format!("lists.{key}"), "proc_call_graph", title, &wrong)?;
    }
    let mut exports: BTreeMap<String, usize> = BTreeMap::new();
    for row in tables.exported_procs() {
        *exports.entry(row.name.to_lowercase()).or_default() += 1;
    }
    let mut wrong = Vec::new();
    for (name, count) in &exports {
        let got = tables.exports(name.as_str()).len();
        if got != *count {
            wrong.push(format!("{name}: {got} вместо {count}"));
        }
    }
    let title = "exported_procs: экспортная процедура находится по имени";
    report.put("lists.exports", "exported_procs", title, &wrong)?;

    let mut trigrams: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
    let terms = tables.terms();
    for (row, terms) in terms.iter().enumerate() {
        let letters: Vec<char> = terms.terms.chars().map(ci_bsl_store::fold).collect();
        for three in letters.windows(3) {
            trigrams
                .entry(three.iter().collect())
                .or_default()
                .insert(row);
        }
    }
    let mut wrong = Vec::new();
    let mut lost: BTreeSet<usize> = BTreeSet::new();
    for (three, want) in &trigrams {
        let got: BTreeSet<usize> = tables.with_trigram(three.as_str()).into_iter().collect();
        lost.extend(want.difference(&got));
        if got != *want {
            wrong.push(format!("«{three}»: {} вместо {}", got.len(), want.len()));
        }
    }
    let title = "procedure_enrichment: слова в поиске те же, что в записях";
    let table = "procedure_enrichment";
    report.put("fts.procedure_enrichment", table, title, &wrong)?;
    let mut known = Vec::new();
    for row in 0..terms.len() {
        if !lost.contains(&row) {
            known.push(Json::Int(row as i64 + 1));
        }
    }
    let line = object(vec![
        ("known", Json::text(table)),
        ("rows", Json::Array(known)),
    ]);
    writeln!(report.out, "{}", line.to_text())
}

fn error_of(read: io::Result<()>) -> Vec<String> {
    match read {
        Ok(()) => Vec::new(),
        Err(error) => vec![error.to_string()],
    }
}

pub fn all(out: &mut dyn Write, index: &Index, tables: &Tables) -> io::Result<()> {
    let mut report = Report { out };
    let whole = error_of(index.verify());
    report.put(
        "file",
        "files",
        "Файл индекса цел: суммы страниц сошлись",
        &whole,
    )?;
    let whole = error_of(tables.verify());
    let title = "Файл данных 1С цел: суммы страниц сошлись";
    report.put("bsl", "metadata_objects", title, &whole)?;
    code(&mut report, index)?;
    bsl(&mut report, tables)
}
