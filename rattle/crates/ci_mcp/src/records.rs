//! Записи индекса в том виде, в каком их печатают команды.
//!
//! `id` у оригинала — номер строки в SQLite. Базы у порта нет, поэтому номера идут по порядку:
//! файлы по пути, записи внутри файла по месту. Номер файла — тот же, что `file_id` у
//! инструментов MCP.

use crate::fields::field;
use ci_base::index::{Category, Index, Ref};
use ci_json::Json;
use ci_tools::store::{self, Kind, Symbols};

/// Сколько записей каждого вида лежит в файлах до этого.
pub struct Ids {
    functions: Vec<usize>,
    classes: Vec<usize>,
    calls: Vec<usize>,
    imports: Vec<usize>,
    variables: Vec<usize>,
}

fn number(value: usize) -> Json {
    Json::Int(i64::try_from(value).unwrap_or(i64::MAX))
}

fn maybe(value: &Option<String>) -> Json {
    match value {
        Some(text) => Json::text(text.as_str()),
        None => Json::Null,
    }
}

fn id(before: &[usize], at: Ref) -> Json {
    match before.get(at.file) {
        Some(before) => number(before + at.item + 1),
        None => Json::Null,
    }
}

fn file_id(at: Ref) -> Json {
    number(at.file + 1)
}

impl Ids {
    pub fn of(index: &Index) -> Ids {
        let mut ids = Ids {
            functions: Vec::new(),
            classes: Vec::new(),
            calls: Vec::new(),
            imports: Vec::new(),
            variables: Vec::new(),
        };
        let (mut functions, mut classes, mut calls, mut imports, mut variables) = (0, 0, 0, 0, 0);
        for entry in &index.files {
            ids.functions.push(functions);
            ids.classes.push(classes);
            ids.calls.push(calls);
            ids.imports.push(imports);
            ids.variables.push(variables);
            functions += entry.functions;
            classes += entry.classes;
            calls += entry.calls;
            imports += entry.imports;
            variables += entry.variables;
        }
        ids
    }

    pub fn definition(&self, index: &Index, kind: Kind, at: Ref) -> Json {
        match kind {
            Kind::Function => self.function(index, at),
            Kind::Class => self.class(index, at),
        }
    }

    fn function(&self, index: &Index, at: Ref) -> Json {
        let Some(row) = store::function(index, at) else {
            return Json::Null;
        };
        Json::Object(vec![
            field("id", id(self.functions.as_slice(), at)),
            field("file_id", file_id(at)),
            field("name", Json::text(row.name.as_str())),
            field("qualified_name", maybe(&row.qualified_name)),
            field("line_start", number(row.line_start)),
            field("line_end", number(row.line_end)),
            field("args", maybe(&row.args)),
            field("return_type", maybe(&row.return_type)),
            field("docstring", maybe(&row.docstring)),
            field("body", Json::text(index.body(at.file, &row.body).as_str())),
            field("is_async", Json::Bool(row.is_async)),
            field("node_hash", Json::text(row.node_hash.as_str())),
            field("override_type", maybe(&row.override_type)),
            field("override_target", maybe(&row.override_target)),
        ])
    }

    fn class(&self, index: &Index, at: Ref) -> Json {
        let Some(row) = store::class(index, at) else {
            return Json::Null;
        };
        Json::Object(vec![
            field("id", id(self.classes.as_slice(), at)),
            field("file_id", file_id(at)),
            field("name", Json::text(row.name.as_str())),
            field("line_start", number(row.line_start)),
            field("line_end", number(row.line_end)),
            field("bases", maybe(&row.bases)),
            field("docstring", maybe(&row.docstring)),
            field("body", Json::text(index.body(at.file, &row.body).as_str())),
            field("node_hash", Json::text(row.node_hash.as_str())),
        ])
    }

    pub fn call(&self, index: &Index, at: Ref) -> Json {
        let Some(row) = store::call(index, at) else {
            return Json::Null;
        };
        Json::Object(vec![
            field("id", id(self.calls.as_slice(), at)),
            field("file_id", file_id(at)),
            field("caller", Json::text(row.caller.as_str())),
            field("callee", Json::text(row.callee.as_str())),
            field("line", number(row.line)),
        ])
    }

    pub fn import(&self, index: &Index, at: Ref) -> Json {
        let Some(row) = store::import(index, at) else {
            return Json::Null;
        };
        Json::Object(vec![
            field("id", id(self.imports.as_slice(), at)),
            field("file_id", file_id(at)),
            field("module", maybe(&row.module)),
            field("name", maybe(&row.name)),
            field("alias", maybe(&row.alias)),
            field("line", number(row.line)),
            field("kind", Json::text(row.kind.as_str())),
        ])
    }

    fn variable(&self, index: &Index, at: Ref) -> Json {
        let Some(row) = store::variable(index, at) else {
            return Json::Null;
        };
        Json::Object(vec![
            field("id", id(self.variables.as_slice(), at)),
            field("file_id", file_id(at)),
            field("name", Json::text(row.name.as_str())),
            field("value", maybe(&row.value)),
            field("line", number(row.line)),
        ])
    }

    pub fn symbols(&self, index: &Index, found: &Symbols) -> Json {
        let mut functions = Vec::new();
        for at in &found.functions {
            functions.push(self.function(index, *at));
        }
        let mut classes = Vec::new();
        for at in &found.classes {
            classes.push(self.class(index, *at));
        }
        let mut variables = Vec::new();
        for at in &found.variables {
            variables.push(self.variable(index, *at));
        }
        let mut imports = Vec::new();
        for at in &found.imports {
            imports.push(self.import(index, *at));
        }
        Json::Object(vec![
            field("functions", Json::Array(functions)),
            field("classes", Json::Array(classes)),
            field("variables", Json::Array(variables)),
            field("imports", Json::Array(imports)),
        ])
    }

    /// Карта файла.
    pub fn summary(&self, index: &Index, file: usize) -> Json {
        let Some(entry) = index.files.get(file) else {
            return Json::Null;
        };
        let about = Json::Object(vec![
            field("id", number(file + 1)),
            field("path", Json::text(entry.path.as_str())),
            field("content_hash", Json::text(entry.content_hash.as_str())),
            field("language", Json::text(entry.language.as_str())),
            field("lines_total", number(entry.lines_total)),
            field("indexed_at", Json::text(entry.indexed_at.as_str())),
            field("mtime", Json::Int(entry.mtime)),
            field("file_size", Json::Int(entry.size)),
        ]);
        let all = |count: usize| {
            let mut list = Vec::new();
            let mut item = 0;
            while item < count {
                list.push(Ref { file, item });
                item += 1;
            }
            list
        };
        let found = Symbols {
            functions: all(entry.functions),
            classes: all(entry.classes),
            variables: all(entry.variables),
            imports: all(entry.imports),
        };
        let mut fields = vec![field("file", about)];
        let symbols = self.symbols(index, &found);
        for name in ["functions", "classes", "imports", "variables"] {
            let list = symbols.get(name).cloned().unwrap_or(Json::Null);
            fields.push(field(name, list));
        }
        Json::Object(fields)
    }
}

/// Находка инструмента MCP в форме команды.
pub fn found(item: &Json) -> Json {
    let mut fields = Vec::new();
    for name in ["path", "snippet"] {
        let value = item.get(name).cloned().unwrap_or(Json::Null);
        fields.push(field(name, value));
    }
    Json::Object(fields)
}

/// Имя поля, подпись и число записей — по таблице оригинала на строку.
pub fn totals(index: &Index) -> [(&'static str, &'static str, usize); 7] {
    let (mut functions, mut classes, mut imports, mut calls) = (0, 0, 0, 0);
    let (mut variables, mut texts) = (0, 0);
    for entry in &index.files {
        functions += entry.functions;
        classes += entry.classes;
        imports += entry.imports;
        calls += entry.calls;
        variables += entry.variables;
        if entry.category == Category::Text || entry.also_text {
            texts += 1;
        }
    }
    [
        ("total_files", "Файлов:", index.files.len()),
        ("total_functions", "Функций:", functions),
        ("total_classes", "Классов:", classes),
        ("total_imports", "Импортов:", imports),
        ("total_calls", "Вызовов:", calls),
        ("total_variables", "Переменных:", variables),
        ("total_text_files", "Текст. файлов:", texts),
    ]
}

/// Текстовый вид команды `query`; пусто — ничего не найдено.
pub fn describe(index: &Index, found: &Symbols) -> String {
    let mut out = String::new();
    let title = |name: &str, count: usize| format!("\n  {name} ({count}):\n");
    if !found.functions.is_empty() {
        out.push_str(title("Функции", found.functions.len()).as_str());
    }
    for at in &found.functions {
        if let Some(row) = store::function(index, *at) {
            out.push_str(
                format!(
                    "    {}{}  {}  строки {}-{}  (file_id={})\n",
                    row.qualified_name.as_deref().unwrap_or(row.name.as_str()),
                    if row.is_async { " [async]" } else { "" },
                    row.args.as_deref().unwrap_or("()"),
                    row.line_start,
                    row.line_end,
                    at.file + 1
                )
                .as_str(),
            );
        }
    }
    if !found.classes.is_empty() {
        out.push_str(title("Классы", found.classes.len()).as_str());
    }
    for at in &found.classes {
        if let Some(row) = store::class(index, *at) {
            let bases = match row.bases.as_deref() {
                None | Some("") => String::new(),
                Some(bases) => format!(" ({bases})"),
            };
            out.push_str(
                format!(
                    "    {}{bases}  строки {}-{}  (file_id={})\n",
                    row.name,
                    row.line_start,
                    row.line_end,
                    at.file + 1
                )
                .as_str(),
            );
        }
    }
    if !found.variables.is_empty() {
        out.push_str(title("Переменные", found.variables.len()).as_str());
    }
    for at in &found.variables {
        if let Some(row) = store::variable(index, *at) {
            out.push_str(
                format!(
                    "    {}  =  {}  строка {}  (file_id={})\n",
                    row.name,
                    row.value.as_deref().unwrap_or("<нет значения>"),
                    row.line,
                    at.file + 1
                )
                .as_str(),
            );
        }
    }
    if !found.imports.is_empty() {
        out.push_str(title("Импорты", found.imports.len()).as_str());
    }
    for at in &found.imports {
        if let Some(row) = store::import(index, *at) {
            let alias = match &row.alias {
                Some(alias) => format!(" as {alias}"),
                None => String::new(),
            };
            out.push_str(
                format!(
                    "    {} from {}{alias}  строка {}  (file_id={})\n",
                    row.name.as_deref().unwrap_or("*"),
                    row.module.as_deref().unwrap_or("?"),
                    row.line,
                    at.file + 1
                )
                .as_str(),
            );
        }
    }
    out
}
