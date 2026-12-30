//! Русские имена видов (`ОбщийМодуль.X`) и прежние имена внешних отчётов и обработок в запросе.
//!
//! До 1.28.0 их формы, схемы и связи лежали под именами объектов конфигурации (`Report.X`).
//! Такое имя, если в конфигурации его нет, заменяется нынешним. Имя, которое носят
//! несколько, сравнивается по образцу `имя (*)`, чтобы нашлись все.

use crate::hints::searched_proc_tables;
use ci_bsl_graph::meta_forms::{SqlPart, sql_parts};
use ci_bsl_store::Tables;
use ci_bsl_tools::common::resolve_object_name;
use ci_bsl_tools::externals::{FormerRef, former_external_ref};
use ci_bsl_tools::names::sql_object_ref;
use ci_json::Json;

/// Запрос с нынешними именами.
pub struct Renamed {
    pub sql: String,
    pub params: Vec<Json>,
    /// Замены: было, стало.
    pub replaced: Vec<(String, String)>,
    /// Точные имена там, где сравнение по образцу не подошло.
    pub namesakes: Vec<String>,
}

enum Operator {
    Glob,
    Like,
    List,
}

/// Запрос читает таблицы, где имена внешних объектов сменились. Ссылки из кода по-прежнему
/// хранятся под именем из кода, поэтому запрос к ним не переписывается.
fn reads_only_object_names(sql: &str) -> bool {
    let lower = sql.to_lowercase();
    let mut reads = false;
    for table in ["metadata_objects", "metadata_forms", "dcs_", "data_links"] {
        reads = reads || lower.contains(table);
    }
    reads && !lower.contains("metadata_code_usages") && !searched_proc_tables(sql)
}

/// Место последней незакрытой скобки вне кавычек.
fn open_bracket(text: &str) -> Option<usize> {
    let mut open = Vec::new();
    let mut quote = None;
    for (at, ch) in text.char_indices() {
        match (quote, ch) {
            (Some(known), _) if known == ch => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(ch),
            (None, '(') => open.push(at),
            (None, ')') => {
                open.pop();
            }
            _ => {}
        }
    }
    open.last().copied()
}

/// Стоит ли значение в списке `IN (…)`.
fn is_in_list(lower: &str) -> bool {
    let bracket = match open_bracket(lower) {
        Some(at) => at,
        None => return false,
    };
    match lower[..bracket].trim_end().strip_suffix("in") {
        Some(before) => before.ends_with(char::is_whitespace),
        None => false,
    }
}

const EQUALITIES: [(&str, &str); 4] = [
    ("!=", " NOT GLOB "),
    ("<>", " NOT GLOB "),
    ("==", " GLOB "),
    ("=", " GLOB "),
];

/// Каким сравнением кончается начало запроса `out`. Равенство заменяется на `GLOB`.
fn pattern_operator(out: &mut String) -> Option<Operator> {
    let text = out.trim_end();
    for (equality, pattern) in EQUALITIES {
        if let Some(left) = text.strip_suffix(equality) {
            if left.ends_with('<') || left.ends_with('>') {
                return None;
            }
            let left = left.len();
            out.truncate(left);
            out.push_str(pattern);
            return Some(Operator::Glob);
        }
    }
    let lower = text.to_ascii_lowercase();
    if lower.ends_with("like") {
        Some(Operator::Like)
    } else if lower.ends_with("glob") {
        Some(Operator::Glob)
    } else if (lower.ends_with('(') || lower.ends_with(',')) && is_in_list(lower.as_str()) {
        Some(Operator::List)
    } else {
        None
    }
}

fn sql_list(names: &[String]) -> String {
    let mut quoted = Vec::with_capacity(names.len());
    for name in names {
        quoted.push(format!("'{}'", name.replace('\'', "''")));
    }
    quoted.join(", ")
}

/// Чем заменить значение.
enum Change {
    /// Тем же одним значением.
    Value(String),
    /// Списком значений в `IN (…)`.
    List(String),
}

struct Rename<'a> {
    data: &'a Tables,
    /// Заменять ли имена, а не только ключи графа.
    objects: bool,
    out: String,
    namesakes: Vec<String>,
}

impl Rename<'_> {
    /// `is_param` — значение из `params`: оно сравнивается как передано, так ищут текст из кода.
    fn change(&mut self, value: &str, is_param: bool) -> Option<Change> {
        if !is_param {
            if let Some(name) = sql_object_ref(value) {
                // В запросе по коду `'Роль.Записать'` бывает вызовом метода переменной.
                if self.objects || resolve_object_name(self.data, value).is_some() {
                    return Some(Change::Value(name));
                }
            }
        }
        // В таблицах кода заменяется только ключ графа: имя без `::` там написано в коде.
        if !self.objects && !value.contains("::") {
            return None;
        }
        let (head, tail, mut names) = match former_external_ref(self.data, value)? {
            FormerRef::One(name) => return Some(Change::Value(name)),
            FormerRef::Several { head, tail, names } => (head, tail, names),
        };
        match pattern_operator(&mut self.out) {
            Some(Operator::Glob) => Some(Change::Value(format!("{head} (*){tail}"))),
            Some(Operator::Like) => Some(Change::Value(format!("{head} (%){tail}"))),
            Some(Operator::List) => Some(Change::List(sql_list(&names))),
            None => {
                self.namesakes.append(&mut names);
                None
            }
        }
    }
}

/// Номер параметра с нуля. Номер вне границ отвергнет выполнение запроса.
fn param_index(token: &str, last: &mut usize) -> usize {
    let number = token[1..]
        .parse::<usize>()
        .unwrap_or(*last + 1)
        .min(1 << 20);
    *last = (*last).max(number);
    number.saturating_sub(1)
}

pub fn rename(data: &Tables, sql: &str, params: Vec<Json>) -> Renamed {
    let mut work = Rename {
        data,
        objects: reads_only_object_names(sql),
        out: String::with_capacity(sql.len()),
        namesakes: Vec::new(),
    };
    let mut bound = params.clone();
    let mut replaced = Vec::new();
    let mut renamed = Vec::new();
    let mut last = 0;
    for part in sql_parts(sql) {
        let token = part.text();
        let text = match part {
            SqlPart::Other(_) => None,
            SqlPart::Quoted(_) => match work.change(&token[1..token.len() - 1], false) {
                Some(Change::Value(new)) => {
                    let quote = &token[..1];
                    Some(format!("{quote}{new}{quote}"))
                }
                Some(Change::List(list)) => Some(list),
                None => None,
            },
            SqlPart::Param(_) => {
                let index = param_index(token, &mut last);
                let value = match params.get(index) {
                    Some(value) => value.as_str().unwrap_or(""),
                    None => "",
                };
                match work.change(value, true) {
                    Some(Change::Value(new)) => {
                        renamed.push((value.to_string(), new.clone()));
                        bound[index] = Json::String(new);
                        None
                    }
                    Some(Change::List(list)) => Some(format!("{token}, {list}")),
                    None => None,
                }
            }
        };
        match text {
            Some(text) => {
                work.out.push_str(text.as_str());
                replaced.push((token.to_string(), text));
            }
            None => work.out.push_str(token),
        }
    }
    replaced.append(&mut renamed);
    Renamed {
        sql: work.out,
        params: bound,
        replaced,
        namesakes: work.namesakes,
    }
}
