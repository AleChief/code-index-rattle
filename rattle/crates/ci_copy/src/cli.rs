//! Разбор командной строки. Правила и тексты ошибок — как у `clap` в оригинале.

pub const PROGRAM: &str = "ci_copy";
const HINT: &str = "For more information, try '--help'.\n";
/// Меньшая похожесть имён подсказки не даёт.
const LIKENESS: f64 = 0.7;

/// Аргументы программы: номер в `ARGS`.
type Id = usize;

const SOURCE: Id = 0;
const DEST: Id = 1;
const WORKTREE: Id = 2;
const BRANCH: Id = 3;
const COMMIT: Id = 4;
const INDEX_HOME: Id = 5;
const PORT: Id = 6;
const ALIAS: Id = 7;
const LANGUAGE: Id = 8;
const HELP: Id = 9;
const VERSION: Id = 10;

struct Arg {
    /// Пусто — аргумент без имени.
    long: &'static str,
    /// Пусто — у ключа нет значения.
    value: &'static str,
    requires: &'static [Id],
    about: &'static str,
}

static ARGS: [Arg; 11] = [
    Arg {
        long: "",
        value: "SOURCE",
        requires: &[],
        about: "Корень исходного рабочего дерева Git",
    },
    Arg {
        long: "",
        value: "DEST",
        requires: &[],
        about: "Каталог копии",
    },
    Arg {
        long: "worktree",
        value: "",
        requires: &[BRANCH],
        about: "Создать отдельное рабочее дерево Git",
    },
    Arg {
        long: "branch",
        value: "BRANCH",
        requires: &[WORKTREE],
        about: "Имя новой ветки рабочего дерева",
    },
    Arg {
        long: "commit",
        value: "COMMIT",
        requires: &[WORKTREE],
        about: "Коммит для рабочего дерева (по умолчанию HEAD)",
    },
    Arg {
        long: "index-home",
        value: "INDEX_HOME",
        requires: &[PORT, ALIAS],
        about: "Каталог конфигурации индекса копии",
    },
    Arg {
        long: "port",
        value: "PORT",
        requires: &[INDEX_HOME],
        about: "Порт сервера копии",
    },
    Arg {
        long: "alias",
        value: "ALIAS",
        requires: &[INDEX_HOME],
        about: "Алиас проекта",
    },
    Arg {
        long: "language",
        value: "LANGUAGE",
        requires: &[INDEX_HOME],
        about: "Язык проекта",
    },
    Arg {
        long: "help",
        value: "",
        requires: &[],
        about: "Print help",
    },
    Arg {
        long: "version",
        value: "",
        requires: &[],
        about: "Print version",
    },
];

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cli {
    pub source: String,
    pub dest: String,
    pub worktree: bool,
    pub branch: Option<String>,
    pub commit: Option<String>,
    pub index_home: Option<String>,
    pub port: Option<u16>,
    pub alias: Option<String>,
    pub language: Option<String>,
}

pub enum Outcome {
    Run(Box<Cli>),
    /// Справка или версия — в stdout.
    Print(String),
    Refuse(String),
}

/// Как аргумент назван в сообщениях.
fn shown(id: Id) -> String {
    let arg = &ARGS[id];
    if arg.long.is_empty() {
        format!("<{}>", arg.value)
    } else if arg.value.is_empty() {
        format!("--{}", arg.long)
    } else {
        format!("--{} <{}>", arg.long, arg.value)
    }
}

/// Аргументы, которых требует `start`, — прямо и через другие.
fn required_by(start: Id) -> Vec<Id> {
    let mut stack = vec![start];
    let mut done: Vec<Id> = Vec::new();
    let mut out = Vec::new();
    while let Some(id) = stack.pop() {
        if done.contains(&id) {
            continue;
        }
        done.push(id);
        for next in ARGS[id].requires {
            stack.push(*next);
            out.push(*next);
        }
    }
    out
}

/// Перечень для сообщения: требуемые вместе с тем, чего требуют они, затем `more`;
/// переданные (`present`) пропускаются, позиционные — в конце.
fn listed(required: &[Id], more: &[Id], present: &[Id]) -> Vec<String> {
    let mut order: Vec<Id> = Vec::new();
    for id in required {
        for next in required_by(*id) {
            if !order.contains(&next) {
                order.push(next);
            }
        }
        if !order.contains(id) {
            order.push(*id);
        }
    }
    for id in more {
        if !order.contains(id) {
            order.push(*id);
        }
    }
    order.retain(|id: &Id| !present.contains(id));
    let mut out = Vec::new();
    for id in &order {
        if *id != SOURCE && *id != DEST {
            out.push(shown(*id));
        }
    }
    for id in [SOURCE, DEST] {
        if order.contains(&id) {
            out.push(shown(id));
        }
    }
    out
}

/// Строка `Usage` с теми аргументами, что переданы.
fn usage(required: &[Id], used: &[Id]) -> String {
    if used.is_empty() {
        return format!("Usage: {PROGRAM} [OPTIONS] <SOURCE> <DEST>");
    }
    format!("Usage: {PROGRAM} {}", listed(required, used, &[]).join(" "))
}

fn refusal(message: &str, usage: Option<String>) -> String {
    match usage {
        Some(usage) => format!("error: {message}\n\n{usage}\n\n{HINT}"),
        None => format!("error: {message}\n\n{HINT}"),
    }
}

fn no_value(id: Id) -> String {
    let name = shown(id);
    refusal(
        format!("a value is required for '{name}' but none was supplied").as_str(),
        None,
    )
}

fn unknown(name: &str, similar: Option<Id>, is_after_dashes: bool, usage: String) -> String {
    let tip = match similar {
        Some(id) => format!(
            "\n\n  tip: a similar argument exists: '--{}'",
            ARGS[id].long
        ),
        None if is_after_dashes => String::new(),
        None => format!("\n\n  tip: to pass '{name}' as a value, use '-- {name}'"),
    };
    refusal(
        format!("unexpected argument '{name}' found{tip}").as_str(),
        Some(usage),
    )
}

pub fn help() -> String {
    let mut out = format!(
        "Копировать проект вместе с готовым индексом\n\n{}\n\nArguments:\n",
        usage(&[], &[])
    );
    for id in [SOURCE, DEST] {
        out.push_str(format!("  {:<8}  {}\n", shown(id), ARGS[id].about).as_str());
    }
    out.push_str("\nOptions:\n");
    for id in WORKTREE..ARGS.len() {
        let letter = match id {
            HELP => "-h, ",
            VERSION => "-V, ",
            _ => "    ",
        };
        out.push_str(format!("  {letter}{:<25}  {}\n", shown(id), ARGS[id].about).as_str());
    }
    out
}

struct Parser {
    cli: Cli,
    /// Переданные аргументы в порядке появления.
    used: Vec<Id>,
    /// Последний аргумент, если его значение отдельное слово: оно проверяется, когда дойдёт
    /// очередь следующего.
    pending: Option<(Id, Option<String>)>,
}

impl Parser {
    /// Принять отложенный ключ.
    fn settle(&mut self) -> Result<(), String> {
        let (id, value) = match self.pending.take() {
            Some(pending) => pending,
            None => return Ok(()),
        };
        match value {
            Some(value) => self.accept(id, value),
            None => Err(no_value(id)),
        }
    }

    fn accept(&mut self, id: Id, value: String) -> Result<(), String> {
        if self.used.contains(&id) {
            let name = shown(id);
            return Err(refusal(
                format!("the argument '{name}' cannot be used multiple times").as_str(),
                Some(usage(&[], &[])),
            ));
        }
        if value.is_empty() && (id == SOURCE || id == DEST || id == INDEX_HOME) {
            return Err(no_value(id));
        }
        match id {
            SOURCE => self.cli.source = value,
            DEST => self.cli.dest = value,
            WORKTREE => self.cli.worktree = true,
            BRANCH => self.cli.branch = Some(value),
            COMMIT => self.cli.commit = Some(value),
            INDEX_HOME => self.cli.index_home = Some(value),
            PORT => self.cli.port = Some(port(value.as_str())?),
            ALIAS => self.cli.alias = Some(value),
            LANGUAGE => self.cli.language = Some(value),
            _ => {}
        }
        self.used.push(id);
        Ok(())
    }

    fn long(&mut self, word: &str) -> Result<Option<Outcome>, String> {
        let (name, attached) = match word.split_once('=') {
            Some((name, value)) => (name, Some(value.to_string())),
            None => (word, None),
        };
        let mut found = None;
        for id in WORKTREE..ARGS.len() {
            if ARGS[id].long == name {
                found = Some(id);
            }
        }
        let id = match found {
            Some(id) => id,
            None => return Err(self.unknown_long(name)),
        };
        let has_value = !ARGS[id].value.is_empty();
        match attached {
            // Лишнее значение важнее ошибок в предыдущем аргументе.
            Some(value) if !has_value => return Err(self.unneeded(id, value.as_str())),
            Some(value) => {
                self.settle()?;
                self.accept(id, value)?;
            }
            None => {
                self.settle()?;
                match id {
                    HELP => return Ok(Some(Outcome::Print(help()))),
                    VERSION => return Ok(Some(Outcome::Print(version()))),
                    _ if has_value => self.pending = Some((id, None)),
                    _ => self.accept(id, String::new())?,
                }
            }
        }
        Ok(None)
    }

    /// Незнакомый ключ важнее ошибки в предыдущем аргументе, но сам аргумент в `Usage`
    /// попадает, если у него есть значение и он там не второй раз.
    fn unknown_long(&mut self, name: &str) -> String {
        if let Some((id, Some(_))) = self.pending.take() {
            if self.used.contains(&id) {
                self.used.retain(|other: &Id| *other != id);
            } else {
                self.used.push(id);
            }
        }
        let similar = similar(name);
        if let Some(id) = similar {
            if !self.used.contains(&id) {
                self.used.push(id);
            }
        }
        unknown(
            format!("--{name}").as_str(),
            similar,
            false,
            usage(&[SOURCE, DEST], &self.used),
        )
    }

    fn unneeded(&self, id: Id, value: &str) -> String {
        let name = shown(id);
        let mut usage = format!("Usage: {PROGRAM}");
        if self.used.is_empty() {
            usage.push_str(format!(" {name} <SOURCE> <DEST>").as_str());
        } else {
            if id == HELP || id == VERSION {
                usage.push_str(format!(" {name}").as_str());
            }
            let mut names = vec!["SOURCE".to_string(), "DEST".to_string()];
            for other in WORKTREE..HELP {
                names.push(shown(other));
            }
            usage.push_str(format!(" <{}>", names.join("|")).as_str());
        }
        refusal(
            format!("unexpected value '{value}' for '{name}' found; no more were expected")
                .as_str(),
            Some(usage),
        )
    }

    fn positional(&mut self, word: &str) -> Result<(), String> {
        let is_last = match &self.pending {
            Some((id, _)) => *id == DEST,
            None => false,
        };
        if is_last || self.used.contains(&DEST) {
            return Err(unknown(word, None, true, usage(&[], &[])));
        }
        self.settle()?;
        let id = if self.used.contains(&SOURCE) {
            DEST
        } else {
            SOURCE
        };
        self.pending = Some((id, Some(word.to_string())));
        Ok(())
    }

    fn finish(mut self) -> Result<Outcome, String> {
        self.settle()?;
        let mut required = vec![SOURCE, DEST];
        for id in &self.used {
            for next in required_by(*id) {
                if !required.contains(&next) {
                    required.push(next);
                }
            }
        }
        let mut missing = Vec::new();
        for id in &required {
            if !self.used.contains(id) {
                missing.push(*id);
            }
        }
        if missing.is_empty() {
            return Ok(Outcome::Run(Box::new(self.cli)));
        }
        let mut message = "the following required arguments were not provided:".to_string();
        for name in listed(&required, &missing, &self.used) {
            message.push_str(format!("\n  {name}").as_str());
        }
        let mut used = self.used.clone();
        used.extend_from_slice(&missing);
        Err(refusal(message.as_str(), Some(usage(&required, &used))))
    }
}

pub fn version() -> String {
    format!(
        "{PROGRAM} {} (перенос code-index-copy {})\n",
        crate::VERSION,
        crate::ORIGINAL_VERSION
    )
}

fn port(value: &str) -> Result<u16, String> {
    let name = shown(PORT);
    let refuse = |cause: String| {
        refusal(
            format!("invalid value '{value}' for '{name}': {cause}").as_str(),
            None,
        )
    };
    match value.parse::<i64>() {
        Ok(number) if (1..=65535).contains(&number) => Ok(number as u16),
        Ok(number) => Err(refuse(format!("{number} is not in 1..=65535"))),
        Err(error) => Err(refuse(error.to_string())),
    }
}

/// Самый похожий ключ.
fn similar(name: &str) -> Option<Id> {
    let mut best: Option<(Id, f64)> = None;
    for id in WORKTREE..ARGS.len() {
        let likeness = jaro(name, ARGS[id].long);
        let is_better = match best {
            // Из одинаково похожих берётся последний.
            Some((_, known)) => likeness >= known,
            None => true,
        };
        if likeness > LIKENESS && is_better {
            best = Some((id, likeness));
        }
    }
    best.map(|(id, _): (Id, f64)| id)
}

/// Сходство Джаро: доля общих букв на близких местах с поправкой на перестановки.
fn jaro(left: &str, right: &str) -> f64 {
    let left: Vec<char> = left.chars().collect();
    let right: Vec<char> = right.chars().collect();
    if left.is_empty() || right.is_empty() {
        return if left.len() == right.len() { 1.0 } else { 0.0 };
    }
    let reach = (left.len().max(right.len()) / 2).saturating_sub(1);
    let mut taken = vec![false; right.len()];
    let mut common: Vec<char> = Vec::new();
    for at in 0..left.len() {
        let from = at.saturating_sub(reach);
        let to = (at + reach + 1).min(right.len());
        for other in from..to {
            if !taken[other] && left[at] == right[other] {
                taken[other] = true;
                common.push(left[at]);
                break;
            }
        }
    }
    if common.is_empty() {
        return 0.0;
    }
    let mut moved = 0;
    let mut at = 0;
    for other in 0..right.len() {
        if taken[other] {
            if common[at] != right[other] {
                moved += 1;
            }
            at += 1;
        }
    }
    let count = common.len() as f64;
    let swaps = (moved / 2) as f64;
    (count / left.len() as f64 + count / right.len() as f64 + (count - swaps) / count) / 3.0
}

pub fn parse(arguments: &[String]) -> Outcome {
    match parse_words(arguments) {
        Ok(outcome) => outcome,
        Err(message) => Outcome::Refuse(message),
    }
}

fn parse_words(arguments: &[String]) -> Result<Outcome, String> {
    let mut parser = Parser {
        cli: Cli::default(),
        used: Vec::new(),
        pending: None,
    };
    let mut is_after_dashes = false;
    for word in arguments {
        let word = word.as_str();
        if !is_after_dashes {
            if word == "--" {
                is_after_dashes = true;
                continue;
            }
            if let Some(rest) = word.strip_prefix("--") {
                if let Some(outcome) = parser.long(rest)? {
                    return Ok(outcome);
                }
                continue;
            }
            if word.len() > 1 && word.starts_with('-') {
                return parser.short(word);
            }
        }
        if let Some((_, value)) = &mut parser.pending {
            if value.is_none() && !is_after_dashes {
                *value = Some(word.to_string());
                continue;
            }
        }
        parser.positional(word)?;
    }
    parser.finish()
}

impl Parser {
    /// Однобуквенных ключей два, и оба кончают разбор.
    fn short(&mut self, word: &str) -> Result<Outcome, String> {
        let letter = match word.chars().nth(1) {
            Some(letter) => letter,
            None => '-',
        };
        if letter == 'h' || letter == 'V' {
            self.settle()?;
            return Ok(Outcome::Print(if letter == 'h' {
                help()
            } else {
                version()
            }));
        }
        Err(unknown(
            format!("-{letter}").as_str(),
            None,
            false,
            usage(&[], &[]),
        ))
    }
}
