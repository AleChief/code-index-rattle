//! Разбор командной строки: имена команд, параметры и коды выхода — как у оригинала.
//!
//! Правила те же, что у `clap`: `--имя значение`, `--имя=значение`, `-pзначение`, `--` кончает
//! параметры, повтор одиночного параметра — ошибка. Ошибка разбора — код 2 и stderr.

/// Параметр `--long`.
pub struct Param {
    pub long: &'static str,
    /// Однобуквенное имя; пусто — его нет.
    pub short: &'static str,
    /// Как значение названо в справке; пусто — у параметра нет значения.
    pub value: &'static str,
    /// Пусто — значения по умолчанию нет.
    pub default: &'static str,
    pub kind: Kind,
    pub about: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Text,
    /// Можно повторять.
    Many,
    Flag,
    Port,
    Count,
    Integer,
}

/// Команда. У вложенных имя из двух слов: `daemon run`.
pub struct Spec {
    pub name: &'static str,
    /// Позиционные аргументы; необязательный записан в квадратных скобках.
    pub words: &'static [&'static str],
    pub params: &'static [Param],
    pub about: &'static str,
}

/// Разобранная команда.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Parsed {
    pub name: String,
    pub words: Vec<String>,
    /// Параметры в порядке появления; у флагов значение пустое.
    values: Vec<(String, String)>,
    /// Значения по умолчанию для непереданных.
    defaults: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Run(Parsed),
    /// Справка или версия: напечатать в stdout.
    Print(String),
    /// Справка вместо команды или ошибка: в stderr, код 2.
    Refuse(String),
}

pub const PROGRAM: &str = "ci_mcp";
const ABOUT: &str = "Индексатор кода с протоколом MCP — перенос code-index на Rattle";
const HELP_HINT: &str = "For more information, try '--help'.";
const HELP_ABOUT: &str = "Print this message or the help of the given subcommand(s)";

const fn text(
    long: &'static str,
    short: &'static str,
    value: &'static str,
    default: &'static str,
    about: &'static str,
) -> Param {
    Param {
        long,
        short,
        value,
        default,
        kind: Kind::Text,
        about,
    }
}

const fn flag(long: &'static str, short: &'static str, about: &'static str) -> Param {
    Param {
        long,
        short,
        value: "",
        default: "",
        kind: Kind::Flag,
        about,
    }
}

const PATH: Param = text("path", "p", "PATH", ".", "Путь к проекту");
const LANGUAGE: Param = text("language", "l", "LANGUAGE", "", "Фильтр по языку");
const UNUSED_LANGUAGE: Param = text(
    "language",
    "l",
    "LANGUAGE",
    "",
    "Фильтр по языку (не используется при точном поиске, для совместимости)",
);
const JSON: Param = flag("json", "", "Вывод в JSON вместо текста");
const LIMIT: Param = Param {
    long: "limit",
    short: "",
    value: "LIMIT",
    default: "20",
    kind: Kind::Count,
    about: "Максимум результатов",
};
const PLACES: Param = Param {
    long: "path",
    short: "p",
    value: "ALIAS=DIR",
    default: "",
    kind: Kind::Many,
    about: "Корневые директории проектов: `alias=dir` или просто `dir` (alias=\"default\"). \
            Можно указать несколько раз. Если нет ни `--path`, ни `--config`, берётся текущая \
            директория",
};

pub static SPECS: [Spec; 24] = [
    Spec {
        name: "serve",
        words: &[],
        params: &[
            PLACES,
            text(
                "transport",
                "t",
                "TRANSPORT",
                "stdio",
                "Транспорт: `stdio` (один клиент) или `http` (общий сервер)",
            ),
            text(
                "host",
                "",
                "HOST",
                "",
                "HTTP: адрес привязки. По умолчанию `[me].ip` из `serve.toml`, а без него `127.0.0.1`",
            ),
            Param {
                long: "port",
                short: "",
                value: "PORT",
                default: "8011",
                kind: Kind::Port,
                about: "HTTP: порт привязки",
            },
            text(
                "config",
                "",
                "FILE",
                "",
                "Путь к `daemon.toml`: список репозиториев берётся из `[[paths]]`. Если указан и \
                 `--path`, пути берутся из него, а из файла — остальные настройки",
            ),
            text(
                "serve-config",
                "",
                "FILE",
                "",
                "Путь к `serve.toml`. По умолчанию `$CODE_INDEX_HOME/serve.toml`. Если файл есть, \
                 сервер принимает запросы только с перечисленных в нём адресов",
            ),
        ],
        about: "Запустить MCP-сервер (read-only)",
    },
    Spec {
        name: "index",
        words: &["[PATH]"],
        params: &[
            text(
                "path",
                "p",
                "PATH",
                "",
                "Путь к директории — именованная форма",
            ),
            flag(
                "force",
                "f",
                "Принудительная полная переиндексация (игнорировать хеши)",
            ),
            text(
                "out",
                "",
                "FILE",
                "",
                "Записать индекс в другой файл, не трогая индекс проекта (нет в оригинале)",
            ),
        ],
        about: "Проиндексировать директорию (однократно)",
    },
    Spec {
        name: "stats",
        words: &[],
        params: &[PATH, JSON],
        about: "Показать статистику индекса",
    },
    Spec {
        name: "query",
        words: &["SYMBOL"],
        params: &[PATH, LANGUAGE, JSON],
        about: "Быстрый поиск символа (функции, классы, переменные, импорты по точному имени)",
    },
    Spec {
        name: "init",
        words: &[],
        params: &[PATH],
        about: "Создать конфигурацию .code-index/config.json с настройками по умолчанию",
    },
    Spec {
        name: "clean",
        words: &[],
        params: &[PATH],
        about: "Удалить из индекса файлы, которых нет на диске",
    },
    Spec {
        name: "search-function",
        words: &["QUERY"],
        params: &[PATH, LANGUAGE, LIMIT],
        about: "Полнотекстовый поиск функций по имени/телу",
    },
    Spec {
        name: "search-class",
        words: &["QUERY"],
        params: &[PATH, LANGUAGE, LIMIT],
        about: "Полнотекстовый поиск классов по имени/телу",
    },
    Spec {
        name: "get-function",
        words: &["NAME"],
        params: &[PATH, UNUSED_LANGUAGE],
        about: "Получить функцию по точному имени",
    },
    Spec {
        name: "get-class",
        words: &["NAME"],
        params: &[PATH, UNUSED_LANGUAGE],
        about: "Получить класс по точному имени",
    },
    Spec {
        name: "get-callers",
        words: &["FUNCTION_NAME"],
        params: &[PATH, LANGUAGE],
        about: "Кто вызывает данную функцию (callers)",
    },
    Spec {
        name: "get-callees",
        words: &["FUNCTION_NAME"],
        params: &[PATH, LANGUAGE],
        about: "Что вызывает данная функция (callees)",
    },
    Spec {
        name: "get-imports",
        words: &[],
        params: &[
            PATH,
            Param {
                long: "file-id",
                short: "",
                value: "FILE_ID",
                default: "",
                kind: Kind::Integer,
                about: "ID файла в индексе",
            },
            text("module", "m", "MODULE", "", "Имя модуля"),
            LANGUAGE,
        ],
        about: "Получить импорты файла или модуля",
    },
    Spec {
        name: "get-file-summary",
        words: &["FILE"],
        params: &[PATH],
        about: "Карта файла: все функции, классы, импорты, переменные",
    },
    Spec {
        name: "search-text",
        words: &["QUERY"],
        params: &[PATH, LANGUAGE, LIMIT],
        about: "Полнотекстовый поиск по текстовым файлам",
    },
    Spec {
        name: "grep-body",
        words: &[],
        params: &[
            PATH,
            text(
                "pattern",
                "",
                "PATTERN",
                "",
                "Буквальная подстрока для поиска",
            ),
            text(
                "regex",
                "",
                "REGEX",
                "",
                "Регулярное выражение для поиска. Альтернатива --pattern",
            ),
            LANGUAGE,
            Param {
                long: "limit",
                short: "",
                value: "LIMIT",
                default: "100",
                kind: Kind::Count,
                about: "Максимум результатов",
            },
        ],
        about: "Поиск подстроки или regex в телах функций и классов",
    },
    Spec {
        name: "enrich",
        words: &[],
        params: &[
            text(
                "path",
                "p",
                "PATH",
                ".",
                "Путь к репозиторию 1С, для которого уже выполнен `index`",
            ),
            text(
                "config",
                "",
                "FILE",
                "",
                "Путь к `daemon.toml` с секцией `[enrichment]`. По умолчанию \
                 `$CODE_INDEX_HOME/daemon.toml`",
            ),
            Param {
                long: "limit",
                short: "",
                value: "LIMIT",
                default: "",
                kind: Kind::Count,
                about: "Обработать не больше стольких процедур",
            },
            flag(
                "reenrich",
                "",
                "Обработать и те процедуры, у которых слова уже есть",
            ),
            flag(
                "confirm",
                "",
                "Отправить тексты процедур модели; без ключа видно только, сколько их",
            ),
        ],
        about: "Получить у языковой модели слова для поиска процедур 1С",
    },
    Spec {
        name: "call",
        words: &["TOOL", "[JSON]"],
        params: &[
            PLACES,
            text(
                "config",
                "",
                "FILE",
                "",
                "Путь к `daemon.toml`: репозитории и настройки, как у `serve`",
            ),
        ],
        about: "Вызвать один инструмент MCP и напечатать его ответ (нет в оригинале)",
    },
    Spec {
        name: "daemon run",
        words: &[],
        params: &[],
        about: "Запустить демон в foreground (вызывается Scheduled Task / systemd / launchd)",
    },
    Spec {
        name: "daemon start",
        words: &[],
        params: &[],
        about: "Объяснить, как запустить демон в фоне: сам порт процессов не запускает",
    },
    Spec {
        name: "daemon status",
        words: &[],
        params: &[flag(
            "json",
            "",
            "Вывод в JSON вместо человекочитаемого текста",
        )],
        about: "Показать статус демона (GET /health)",
    },
    Spec {
        name: "daemon reload",
        words: &[],
        params: &[],
        about: "Попросить демон перечитать конфиг (POST /reload)",
    },
    Spec {
        name: "daemon stop",
        words: &[],
        params: &[],
        about: "Остановить демон (POST /stop)",
    },
    Spec {
        name: "daemon",
        words: &[],
        params: &[],
        about: "Управление фоновым демоном индексации",
    },
];

impl Parsed {
    /// Последнее переданное значение или значение по умолчанию.
    pub fn get(&self, long: &str) -> Option<&str> {
        for (name, value) in self.values.iter().rev() {
            if name.as_str() == long {
                return Some(value.as_str());
            }
        }
        for (name, value) in &self.defaults {
            if name.as_str() == long {
                return Some(value.as_str());
            }
        }
        None
    }

    pub fn all(&self, long: &str) -> Vec<String> {
        let mut out = Vec::new();
        for (name, value) in &self.values {
            if name.as_str() == long {
                out.push(value.clone());
            }
        }
        out
    }

    /// Передан ли параметр явно.
    pub fn has(&self, long: &str) -> bool {
        self.values.iter().any(|(name, _)| name.as_str() == long)
    }

    /// Число: разбор командной строки его уже проверил.
    pub fn number(&self, long: &str) -> Option<i64> {
        self.get(long)?.parse::<i64>().ok()
    }

    pub fn word(&self, at: usize) -> &str {
        match self.words.get(at) {
            Some(word) => word.as_str(),
            None => "",
        }
    }
}

fn find(name: &str) -> Option<&'static Spec> {
    SPECS.iter().find(|spec| spec.name == name)
}

/// Прямые подкоманды: `group` пусто — верхний уровень.
fn children(group: &str) -> Vec<(&'static str, &'static str)> {
    let mut out = Vec::new();
    for spec in &SPECS {
        match spec.name.split_once(' ') {
            Some((parent, name)) if parent == group => out.push((name, spec.about)),
            None if group.is_empty() => out.push((spec.name, spec.about)),
            _ => {}
        }
    }
    out.push(("help", HELP_ABOUT));
    out
}

fn columns(rows: &[(String, String)]) -> String {
    let mut width = 0;
    for (name, _) in rows {
        width = width.max(name.chars().count());
    }
    let mut out = String::new();
    for (name, about) in rows {
        let gap = width - name.chars().count() + 2;
        out.push_str(format!("  {name}{}{about}\n", " ".repeat(gap)).as_str());
    }
    out
}

fn usage(spec: &Spec) -> String {
    let mut out = format!("Usage: {PROGRAM} {}", spec.name);
    if !spec.params.is_empty() {
        out.push_str(" [OPTIONS]");
    }
    for word in spec.words {
        out.push(' ');
        if word.starts_with('[') {
            out.push_str(word);
        } else {
            out.push_str(format!("<{word}>").as_str());
        }
    }
    out
}

fn group_usage(group: &str) -> String {
    if group.is_empty() {
        format!("Usage: {PROGRAM} <COMMAND>")
    } else {
        format!("Usage: {PROGRAM} {group} <COMMAND>")
    }
}

fn group_help(group: &str) -> String {
    let about = match find(group) {
        Some(spec) => spec.about,
        None => ABOUT,
    };
    let mut rows = Vec::new();
    for (name, about) in children(group) {
        rows.push((name.to_string(), about.to_string()));
    }
    let mut options = vec![("-h, --help".to_string(), "Print help".to_string())];
    if group.is_empty() {
        options.push(("-V, --version".to_string(), "Print version".to_string()));
    }
    format!(
        "{about}\n\n{}\n\nCommands:\n{}\nOptions:\n{}",
        group_usage(group),
        columns(&rows),
        columns(&options)
    )
}

fn shown(param: &Param) -> String {
    if param.value.is_empty() {
        format!("--{}", param.long)
    } else {
        format!("--{} <{}>", param.long, param.value)
    }
}

fn command_help(spec: &Spec) -> String {
    let mut rows = Vec::new();
    for param in spec.params {
        let name = if param.short.is_empty() {
            format!("    {}", shown(param))
        } else {
            format!("-{}, {}", param.short, shown(param))
        };
        let about = if param.default.is_empty() {
            param.about.to_string()
        } else {
            format!("{} [default: {}]", param.about, param.default)
        };
        rows.push((name, about));
    }
    rows.push(("-h, --help".to_string(), "Print help".to_string()));
    format!(
        "{}\n\n{}\n\nOptions:\n{}",
        spec.about,
        usage(spec),
        columns(&rows)
    )
}

fn help(name: &str) -> String {
    match find(name) {
        Some(spec) if name != "daemon" => command_help(spec),
        _ => group_help(name),
    }
}

/// Отказ с подсказкой, как его пишет `clap`.
fn refuse(reason: &str, usage: &str) -> Outcome {
    let usage = if usage.is_empty() {
        String::new()
    } else {
        format!("{usage}\n\n")
    };
    Outcome::Refuse(format!("error: {reason}\n\n{usage}{HELP_HINT}\n"))
}

fn unknown_command(name: &str, group: &str) -> Outcome {
    let reason = format!("unrecognized subcommand '{name}'");
    refuse(reason.as_str(), group_usage(group).as_str())
}

pub fn parse(arguments: &[String], version: &str) -> Outcome {
    let mut group = String::new();
    let mut at = 0;
    loop {
        let Some(argument) = arguments.get(at) else {
            return Outcome::Refuse(help(group.as_str()));
        };
        at += 1;
        match argument.as_str() {
            "-h" | "--help" => return Outcome::Print(help(group.as_str())),
            "-V" | "--version" if group.is_empty() => {
                return Outcome::Print(format!("{PROGRAM} {version}\n"));
            }
            "help" => return help_command(group.as_str(), &arguments[at..]),
            _ => {}
        }
        if argument.starts_with('-') && argument.len() > 1 {
            let reason = format!("unexpected argument '{argument}' found");
            return refuse(reason.as_str(), group_usage(group.as_str()).as_str());
        }
        let name = if group.is_empty() {
            argument.clone()
        } else {
            format!("{group} {argument}")
        };
        match find(name.as_str()) {
            Some(_) if name == "daemon" => group = name,
            Some(spec) if group.is_empty() == !name.contains(' ') => {
                return command(spec, &arguments[at..]);
            }
            _ => return unknown_command(argument.as_str(), group.as_str()),
        }
    }
}

fn help_command(group: &str, rest: &[String]) -> Outcome {
    let mut name = group.to_string();
    for word in rest {
        let next = if name.is_empty() {
            word.clone()
        } else {
            format!("{name} {word}")
        };
        if find(next.as_str()).is_none() {
            return unknown_command(word.as_str(), name.as_str());
        }
        name = next;
    }
    Outcome::Print(help(name.as_str()))
}

fn param_of(spec: &'static Spec, argument: &str) -> Option<(&'static Param, Option<String>)> {
    if let Some(rest) = argument.strip_prefix("--") {
        let (name, value) = match rest.split_once('=') {
            Some((name, value)) => (name, Some(value.to_string())),
            None => (rest, None),
        };
        let found = spec.params.iter().find(|param| param.long == name)?;
        return Some((found, value));
    }
    let rest = argument.strip_prefix('-')?;
    let first = rest.chars().next()?;
    let after = &rest[first.len_utf8()..];
    let mut letter = String::new();
    letter.push(first);
    let found = spec
        .params
        .iter()
        .find(|param| param.short == letter.as_str())?;
    if after.is_empty() {
        return Some((found, None));
    }
    let value = after.strip_prefix('=').unwrap_or(after);
    Some((found, Some(value.to_string())))
}

fn command(spec: &'static Spec, arguments: &[String]) -> Outcome {
    let mut parsed = Parsed {
        name: spec.name.to_string(),
        ..Parsed::default()
    };
    let usage = usage(spec);
    let mut only_words = false;
    // Остаток слитных ключей: после `-f` в `-fp` остаётся `-p`.
    let mut glued = None;
    let mut at = 0;
    while glued.is_some() || at < arguments.len() {
        let taken = match glued.take() {
            Some(rest) => rest,
            None => {
                at += 1;
                arguments[at - 1].clone()
            }
        };
        let argument = taken.as_str();
        if only_words || !argument.starts_with('-') || argument == "-" {
            if parsed.words.len() == spec.words.len() {
                let reason = format!("unexpected argument '{argument}' found");
                return refuse(reason.as_str(), usage.as_str());
            }
            parsed.words.push(argument.to_string());
            continue;
        }
        if argument == "--" {
            only_words = true;
            continue;
        }
        // `clap` принимает `-hx` как `-h`: справка раньше всего.
        if argument == "--help" || argument.starts_with("-h") {
            return Outcome::Print(help(spec.name));
        }
        let Some((param, attached)) = param_of(spec, argument) else {
            return refuse(
                unexpected(spec, first_key(argument)).as_str(),
                usage.as_str(),
            );
        };
        if param.kind != Kind::Many && parsed.has(param.long) {
            let reason = format!(
                "the argument '{}' cannot be used multiple times",
                shown(param)
            );
            return refuse(reason.as_str(), usage.as_str());
        }
        if param.kind == Kind::Flag {
            if let Some(value) = attached {
                if !argument.starts_with("--") {
                    let rest = format!("-{}", &argument[2..]);
                    let key = first_key(rest.as_str());
                    if key != "-h" && param_of(spec, key).is_none() {
                        return refuse(unexpected(spec, key).as_str(), usage.as_str());
                    }
                    parsed.values.push((param.long.to_string(), String::new()));
                    glued = Some(rest);
                    continue;
                }
                let reason = format!(
                    "unexpected value '{value}' for '{}' found; no more were expected",
                    shown(param)
                );
                return refuse(reason.as_str(), usage.as_str());
            }
            parsed.values.push((param.long.to_string(), String::new()));
            continue;
        }
        let value = match attached {
            Some(value) => value,
            None => {
                match arguments.get(at) {
                    Some(next) if !next.starts_with('-') || next == "-" => {}
                    Some(next) if next != "--" && param_of(spec, next).is_none() => {
                        return refuse(unexpected(spec, next).as_str(), usage.as_str());
                    }
                    _ => {
                        let reason = format!(
                            "a value is required for '{}' but none was supplied",
                            shown(param)
                        );
                        return refuse(reason.as_str(), "");
                    }
                }
                at += 1;
                arguments[at - 1].clone()
            }
        };
        if let Err(reason) = check(param, value.as_str()) {
            let reason = format!("invalid value '{value}' for '{}': {reason}", shown(param));
            return refuse(reason.as_str(), "");
        }
        parsed.values.push((param.long.to_string(), value));
    }
    finish(spec, parsed)
}

/// `-x` из `-xyz`: в слитных ключах виноват первый незнакомый. Ключ из слова не меняется.
fn first_key(argument: &str) -> &str {
    match argument.char_indices().nth(2) {
        Some((end, _)) if !argument.starts_with("--") => &argument[..end],
        _ => argument,
    }
}

fn check(param: &Param, value: &str) -> Result<(), String> {
    let digits = "invalid digit found in string";
    match param.kind {
        Kind::Port => match value.parse::<i64>() {
            Ok(port) if (0..=65535).contains(&port) => Ok(()),
            Ok(port) => Err(format!("{port} is not in 0..=65535")),
            Err(_) => Err(digits.to_string()),
        },
        Kind::Count => match value.parse::<u64>() {
            Ok(count) if i64::try_from(count).is_ok() => Ok(()),
            _ => Err(digits.to_string()),
        },
        Kind::Integer => match value.parse::<i64>() {
            Ok(_) => Ok(()),
            Err(_) => Err(digits.to_string()),
        },
        Kind::Text | Kind::Many | Kind::Flag => Ok(()),
    }
}

fn unexpected(spec: &Spec, argument: &str) -> String {
    let mut reason = format!("unexpected argument '{argument}' found");
    if !spec.words.is_empty() {
        let tip = format!("\n\n  tip: to pass '{argument}' as a value, use '-- {argument}'");
        reason.push_str(tip.as_str());
    }
    reason
}

fn finish(spec: &'static Spec, mut parsed: Parsed) -> Outcome {
    let mut missing = String::new();
    let mut words = String::new();
    let mut at = parsed.words.len();
    while at < spec.words.len() {
        if !spec.words[at].starts_with('[') {
            missing.push_str(format!("\n  <{}>", spec.words[at]).as_str());
            words.push_str(format!(" <{}>", spec.words[at]).as_str());
        }
        at += 1;
    }
    if !missing.is_empty() {
        let reason = format!("the following required arguments were not provided:{missing}");
        let usage = format!("Usage: {PROGRAM} {}{words}", spec.name);
        return refuse(reason.as_str(), usage.as_str());
    }
    if spec.name == "index" && !parsed.words.is_empty() && parsed.has("path") {
        let reason = "the argument '[PATH]' cannot be used with '--path <PATH>'";
        return refuse(reason, format!("Usage: {PROGRAM} index <PATH>").as_str());
    }
    for param in spec.params {
        if !param.default.is_empty() {
            parsed
                .defaults
                .push((param.long.to_string(), param.default.to_string()));
        }
    }
    Outcome::Run(parsed)
}
