//! Поиск, часть которого выполняет сервер на другой машине.
//!
//! Обычный вызов уходит на другую машину целиком: `forward` готовит его аргументы. В наборе
//! репозиториев к вызову добавляются остатки общих пределов (`Request`), а в ответе
//! возвращается расход (`Response`): так набор на нескольких машинах просматривает не
//! больше, чем на одной. Форматы — те же, что у оригинала, машины могут работать на разных
//! программах. Сетью занимается `ci_mcp`.

use crate::args::Args;
use crate::json::{count, error, object, ordered, set};
use crate::scope::{Budget, Limits, Scope, Stop, Usage};
use crate::source::Source;
use crate::{Reply, body, grep, multi};
use ci_json::Json;

/// Больше этого другая машина искать не станет.
pub const MAX_TIME_MS: u64 = 30_000;
/// Запас на служебные поля ответа.
const SHELL_BYTES: usize = 4096;

/// Причины остановки: имя в обмене между машинами и значение.
const STOPS: [(&str, Stop); 7] = [
    ("Files", Stop::Files),
    ("CompressedBytes", Stop::CompressedBytes),
    ("UncompressedBytes", Stop::UncompressedBytes),
    ("Matches", Stop::Matches),
    ("Cancelled", Stop::Cancelled),
    ("ResponseBytes", Stop::ResponseBytes),
    ("RemoteUsageUnknown", Stop::RemoteUsageUnknown),
];

/// Аргументы для другой машины.
#[derive(Debug, Clone, PartialEq)]
pub struct Forwarded {
    /// Только основные имена ключей: сервер прежней версии запасных не знает.
    pub args: Json,
    /// Почему ответ может оказаться пустым. Другая машина этого не узнает: `pattern` ей
    /// приходит уже регулярным выражением.
    empty_hint: Option<String>,
}

/// Готовит аргументы. Ошибка — готовый ответ: другую машину спрашивать незачем.
pub fn forward(tool: &str, args: &Json) -> Result<Forwarded, Reply> {
    let is_multi = multi::is_multi(tool);
    let refuse = |message: String| {
        Err(Reply {
            text: if is_multi {
                ordered(error(message.as_str()))
            } else {
                message
            },
            is_error: !is_multi,
        })
    };
    let args = match Args::parse(tool, args) {
        Ok(args) => args,
        Err(message) => return refuse(message),
    };
    let mut fields = args.fields();
    let mut empty_hint = None;
    match tool {
        "find_symbol" | "get_function" | "get_class" => {
            let glob = args.first(&["path_glob", "path"]);
            replace(&mut fields, "path_glob", glob, &["path"]);
        }
        "list_files" => {
            let pattern = args.first(&["pattern", "glob", "path_glob"]);
            replace(&mut fields, "pattern", pattern, &["glob", "path_glob"]);
            let prefix = args.first(&["path_prefix", "path"]);
            replace(&mut fields, "path_prefix", prefix, &["path"]);
        }
        "grep_body" => {
            // Машина прежней версии искала строки выражением, а тела — подстрокой: ей уходит
            // только то, чем ищем на самом деле.
            let (pattern, regex) = body::criterion(&args);
            replace(&mut fields, "pattern", pattern, &["query"]);
            replace(&mut fields, "regex", regex, &[]);
            let glob = args.first_filled(&["path_glob", "glob"]);
            replace(&mut fields, "path_glob", glob, &["glob"]);
        }
        "grep_code" | "grep_text" => {
            let regex = args.first_filled(&["regex", "query"]);
            let literal = args.first_filled(&["pattern"]);
            let regex = match (regex, &literal) {
                (Some(regex), _) => regex,
                (None, Some(text)) => {
                    if tool == "grep_code" {
                        empty_hint = grep::literal_hint(text.as_str());
                    }
                    format!("(?i){}", ci_match::escape(text.as_str()))
                }
                (None, None) => return refuse(format!("{tool}: укажите regex либо pattern")),
            };
            replace(&mut fields, "regex", Some(regex), &["query", "pattern"]);
            let glob = args.first_filled(&["path_glob", "glob"]);
            replace(&mut fields, "path_glob", glob, &["glob"]);
        }
        "get_call_tree" => {
            if let Some(depth) = args.int("max_depth").or(args.int("depth")) {
                set(&mut fields, "max_depth", Json::Int(depth));
            }
            fields.retain(|field| field.0 != "depth");
        }
        "read_file" => {
            for (name, spare) in [("line_start", "start_line"), ("line_end", "end_line")] {
                if let Some(line) = args.int(name).or(args.int(spare)) {
                    set(&mut fields, name, Json::Int(line));
                }
                fields.retain(|field| field.0 != spare);
            }
        }
        _ => {}
    }
    Ok(Forwarded {
        args: Json::Object(fields),
        empty_hint,
    })
}

/// Массового режима между машинами нет: у имени символа одни правила на все инструменты.
fn rules_of(tool: &str) -> &str {
    match tool {
        "get_function" | "get_class" => "find_symbol",
        tool => tool,
    }
}

/// Проверяет аргументы, которые прислала другая машина. Ошибка — её текст.
pub fn check(tool: &str, args: &Json) -> Result<(), String> {
    match Args::parse(rules_of(tool), args) {
        Ok(_) => Ok(()),
        Err(message) => Err(message),
    }
}

/// Запасные имена, которые сводит к основным отправитель. Приёмник оригинала их не читает.
fn spare_of(tool: &str) -> &'static [&'static str] {
    match tool {
        "find_symbol" | "get_function" | "get_class" => &["path"],
        "grep_body" | "grep_code" | "grep_text" => &["glob"],
        "get_call_tree" => &["depth"],
        "read_file" => &["start_line", "end_line"],
        _ => &[],
    }
}

/// Проверенные аргументы другой машины под основными именами. Ошибка — ответ вместо
/// данных: искать нечего.
pub fn receive(tool: &str, args: &Json) -> Result<Json, String> {
    if tool == "grep_body" {
        let has_any =
            |name: &str| matches!(args.get(name), Some(value) if value.as_str().is_some());
        if !has_any("pattern") && !has_any("regex") && !has_any("query") {
            return Err("grep_body: Необходимо указать pattern или regex".to_string());
        }
    }
    let mut args = args.clone();
    if let Json::Object(fields) = &mut args {
        let spare = spare_of(tool);
        fields.retain(|field| !spare.contains(&field.0.as_str()));
    }
    match forward(rules_of(tool), &args) {
        Ok(forwarded) => Ok(forwarded.args),
        Err(_) => Err(format!(
            "{tool}: укажите regex= (синтаксис crate regex) либо pattern= (буквальная подстрока)."
        )),
    }
}

/// Ставит `name`, если значение есть, и убирает запасные ключи.
fn replace(fields: &mut Vec<(String, Json)>, name: &str, value: Option<String>, spare: &[&str]) {
    fields.retain(|field| field.0 != name && !spare.contains(&field.0.as_str()));
    if let Some(value) = value {
        fields.push((name.to_string(), Json::String(value)));
    }
}

impl Forwarded {
    /// Аргументы без изменений: у инструментов 1С запасных ключей нет.
    pub fn plain(args: Json) -> Forwarded {
        Forwarded {
            args,
            empty_hint: None,
        }
    }

    /// Дописывает к пустому ответу его причину. Подсказка другой машины остаётся.
    pub fn explain(&self, payload: &mut Json) {
        let Some(hint) = &self.empty_hint else {
            return;
        };
        let shown = match payload.get("shown") {
            Some(shown) => Some(shown),
            None => match payload.get("result") {
                Some(result) => result.get("shown"),
                None => None,
            },
        };
        if shown != Some(&Json::Int(0)) {
            return;
        }
        let hint = match payload.get("hint") {
            Some(Json::String(known)) if !known.trim().is_empty() => format!("{hint} {known}"),
            _ => hint.clone(),
        };
        if let Json::Object(fields) = payload {
            set(fields, "hint", Json::String(hint));
        }
    }
}

// ---- Поиск с остатками пределов

/// Поиск по одному репозиторию набора.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub tool: String,
    pub args: Json,
    pub budget: Budget,
    pub header_budget: Budget,
    pub limit: usize,
    pub response_bytes: usize,
    pub time_ms: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Response {
    pub payload: Json,
    pub usage: Usage,
    pub header_usage: Usage,
}

type Fields<'a> = &'a Json;

fn wanted<'a>(value: Fields<'a>, name: &str) -> Result<&'a Json, String> {
    match value.get(name) {
        Some(value) => Ok(value),
        None => Err(format!("missing field `{name}`")),
    }
}

fn size(value: Fields, name: &str) -> Result<usize, String> {
    match wanted(value, name)? {
        Json::Int(number) => match usize::try_from(*number) {
            Ok(number) => Ok(number),
            Err(_) => Err(format!("{name}: invalid value: integer `{number}`")),
        },
        // «Без предела» у оригинала — 2^64−1, такие числа читаются дробными.
        Json::Float(number) if *number >= 9.2e18 => Ok(usize::MAX),
        _ => Err(format!("{name}: invalid type, expected usize")),
    }
}

fn read_budget(value: Fields, name: &str) -> Result<Budget, String> {
    let value = wanted(value, name)?;
    Ok(Budget {
        files: size(value, "max_files")?,
        compressed: size(value, "max_compressed_bytes")?,
        bytes: size(value, "max_uncompressed_bytes")?,
        matches: size(value, "max_matches")?,
    })
}

fn budget_json(budget: &Budget) -> Json {
    object(vec![
        ("max_files", count(budget.files)),
        ("max_compressed_bytes", count(budget.compressed)),
        ("max_uncompressed_bytes", count(budget.bytes)),
        ("max_matches", count(budget.matches)),
    ])
}

fn read_usage(value: Fields, name: &str) -> Result<Usage, String> {
    let value = wanted(value, name)?;
    let stopped = match value.get("stopped") {
        None | Some(Json::Null) => None,
        Some(Json::String(text)) => {
            let mut found = None;
            for (name, stop) in STOPS {
                if name == text.as_str() {
                    found = Some(stop);
                }
            }
            if found.is_none() {
                return Err(format!("stopped: unknown variant `{text}`"));
            }
            found
        }
        Some(_) => return Err("stopped: invalid type".to_string()),
    };
    Ok(Usage {
        files: size(value, "files")?,
        compressed: size(value, "compressed_bytes")?,
        bytes: size(value, "uncompressed_bytes")?,
        matches: size(value, "matches")?,
        stopped,
        unreadable: size(value, "unreadable")?,
        oversize: size(value, "oversize")?,
    })
}

fn usage_json(usage: &Usage) -> Json {
    let mut stopped = Json::Null;
    for (name, stop) in STOPS {
        if usage.stopped == Some(stop) {
            stopped = Json::text(name);
        }
    }
    object(vec![
        ("files", count(usage.files)),
        ("compressed_bytes", count(usage.compressed)),
        ("uncompressed_bytes", count(usage.bytes)),
        ("matches", count(usage.matches)),
        ("stopped", stopped),
        ("unreadable", count(usage.unreadable)),
        ("oversize", count(usage.oversize)),
        ("dependent_files", Json::Array(Vec::new())),
    ])
}

fn fits(asked: &Budget, most: &Budget) -> bool {
    asked.files <= most.files && asked.compressed <= most.compressed && asked.bytes <= most.bytes
}

impl Request {
    pub fn to_json(&self) -> Json {
        object(vec![
            ("tool", Json::text(self.tool.as_str())),
            ("args", self.args.clone()),
            ("budget", budget_json(&self.budget)),
            ("header_budget", budget_json(&self.header_budget)),
            ("limit", count(self.limit)),
            ("max_response_bytes", count(self.response_bytes)),
            (
                "timeout_ms",
                Json::Int(i64::try_from(self.time_ms).unwrap_or(i64::MAX)),
            ),
        ])
    }

    pub fn from_json(value: &Json) -> Result<Request, String> {
        let tool = match wanted(value, "tool")? {
            Json::String(tool) => tool.clone(),
            _ => return Err("tool: invalid type, expected a string".to_string()),
        };
        Ok(Request {
            tool,
            args: wanted(value, "args")?.clone(),
            budget: read_budget(value, "budget")?,
            header_budget: read_budget(value, "header_budget")?,
            limit: size(value, "limit")?,
            response_bytes: size(value, "max_response_bytes")?,
            time_ms: size(value, "timeout_ms")? as u64,
        })
    }

    /// Не просит ли другая машина больше, чем положено одному поиску.
    pub fn is_modest(&self, limits: &Limits) -> bool {
        self.limit > 0
            && self.limit <= multi::most_hits(self.tool.as_str())
            && fits(&self.budget, &Budget::multi_repo())
            && fits(&self.header_budget, &Budget::headers())
            && self.response_bytes > 0
            && self.response_bytes <= limits.response_bytes_hard
            && self.time_ms > 0
            && self.time_ms <= MAX_TIME_MS
    }

    /// Аргументы инструмента с пределами из запроса.
    pub fn own_args(&self) -> Json {
        let mut args = self.args.clone();
        if let Json::Object(fields) = &mut args {
            set(fields, "limit", count(self.limit));
            set(fields, "max_response_bytes", count(self.response_bytes));
        }
        multi::mark_set(self.tool.as_str(), &mut args);
        args
    }

    /// Сколько байт может занять ответ вместе со служебными полями.
    pub fn most_bytes(&self) -> usize {
        self.response_bytes.saturating_add(SHELL_BYTES)
    }

    /// Ищет в своём репозитории по просьбе другой машины.
    pub fn answer(&self, source: &Source, limits: &Limits) -> Response {
        let mut scope = Scope {
            budget: self.budget,
            header_budget: self.header_budget,
            response_bytes: self.response_bytes / 2,
            ..Scope::multi(self.limit)
        };
        let tool = self.tool.as_str();
        let payload = multi::payload_of(source, tool, &self.own_args(), &mut scope, limits);
        Response {
            payload,
            usage: scope.usage,
            header_usage: scope.header_usage,
        }
    }
}

impl Response {
    /// Ответ, на который поиск ничего не израсходовал: отказ или данные 1С.
    pub fn of(mut payload: Json) -> Response {
        multi::take_meta(&mut payload);
        Response {
            payload,
            usage: Usage::default(),
            header_usage: Usage::default(),
        }
    }

    /// Поиск не уложился в срок, и расход его неизвестен.
    pub fn late() -> Response {
        let mut response = Response::of(object(vec![
            ("error", Json::text("tool_timeout")),
            ("complete", Json::Bool(false)),
        ]));
        response.usage.stopped = Some(Stop::RemoteUsageUnknown);
        response
    }

    pub fn to_json(&self) -> Json {
        object(vec![
            ("payload", self.payload.clone()),
            ("usage", usage_json(&self.usage)),
            ("header_usage", usage_json(&self.header_usage)),
        ])
    }

    /// Читает ответ на `request`. Расход и число находок сверх разрешённого — ошибка.
    pub fn from_json(value: &Json, request: &Request) -> Result<Response, String> {
        let response = Response {
            payload: wanted(value, "payload")?.clone(),
            usage: read_usage(value, "usage")?,
            header_usage: read_usage(value, "header_usage")?,
        };
        let is_within = |usage: &Usage, budget: &Budget| {
            usage.files <= budget.files
                && usage.compressed <= budget.compressed
                && usage.bytes <= budget.bytes
        };
        let shown = multi::shown_in(request.tool.as_str(), &response.payload);
        if is_within(&response.usage, &request.budget)
            && is_within(&response.header_usage, &request.header_budget)
            && shown <= request.limit
        {
            Ok(response)
        } else {
            Err("bounded_search: invalid SearchUsage or limit".to_string())
        }
    }
}
