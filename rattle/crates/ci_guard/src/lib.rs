//! Хук PreToolUse: отправляет чтение и поиск по индексированным каталогам в инструменты
//! code-index, но запрещает только то, что они действительно отдадут.
//!
//! Контракт:
//!   - stdin  — JSON `{tool_name, tool_input, cwd}`;
//!   - stdout — `{"hookSpecificOutput": {"hookEventName": "PreToolUse",
//!     "permissionDecision": "deny"|"allow", "permissionDecisionReason": …}}` либо ничего:
//!     воздержаться, решит следующий хук или клиент;
//!   - код выхода — всегда 0, при любой ошибке stdout пуст.
//!
//! Паника завершила бы процесс с другим кодом, а перехватить её нельзя, поэтому на чужом
//! вводе код паниковать не должен.
//!
//! Каталоги берутся из конфига (`config`). Файл проверяется по индексу порта (`guard`):
//! его там нет, он больше предела или на диске новее — хук воздерживается. Индекс никто
//! не обслуживает — каталог не сторожится.

pub mod commands;
pub mod config;
pub mod decide;
pub mod guard;
pub mod journal;
pub mod paths;
pub mod places;
pub mod recent;
pub mod shell;

use ci_json::Json;
use config::Config;
use decide::{Decision, field};
use guard::Guard;
use journal::Event;
use paths::{Roots, fold_path, unify};
use std::io::Write;
use std::time::Instant;

/// Пояснение в stderr: клиент показывает его в подробном режиме, на решение оно не влияет.
pub(crate) fn note(text: &str) {
    let _ = writeln!(std::io::stderr(), "[code-index-guard] {text}");
}

/// Ответ хука на JSON из stdin или `None` — воздержаться.
pub fn answer(config: &Config, input: &str, prefix: &str, started: Instant) -> Option<String> {
    let payload = Json::parse(input).ok()?;
    let tool = payload.get("tool_name")?.as_str()?;
    let nothing = Json::Null;
    let tool_input = payload.get("tool_input").unwrap_or(&nothing);
    let cwd = payload.get("cwd").and_then(|value: &Json| value.as_str());
    let mut guard = Guard::new(config, prefix, home_dir());
    let decision = decide::decide(&mut guard, tool, tool_input, cwd);
    let (name, reason) = match &decision {
        Some(Decision::Deny(reason)) => ("deny", Some(reason.as_str())),
        Some(Decision::Allow) => ("allow", None),
        None => ("skip", None),
    };
    if let Some(events_db) = &config.events_db {
        let details = match target_repo(config.clone(), tool, tool_input, cwd) {
            Some(alias) => object("repo", Json::String(alias)),
            None => Json::Null,
        };
        let target = target_text(tool, tool_input);
        let event = Event {
            decision: name,
            input: &payload,
            target: Some(target.as_str()),
            reason,
            details,
            started,
        };
        journal::record(events_db.as_str(), &event);
    }
    decision.as_ref()?;
    let mut fields = vec![
        ("hookEventName".to_string(), Json::text("PreToolUse")),
        ("permissionDecision".to_string(), Json::text(name)),
    ];
    if let Some(reason) = reason {
        fields.push(("permissionDecisionReason".to_string(), Json::text(reason)));
    }
    Some(object("hookSpecificOutput", Json::Object(fields)).to_text())
}

/// Ответ на `--list-roots`: список каталогов в контекст сессии (хук SessionStart). Модель
/// видит границы индекса до первого вызова и не теряет ход на запрет. `None` — каталогов нет.
///
/// Список тот же, по которому принимаются решения, чтобы снимок не расходился с поведением.
pub fn roots_context(config: &Config, prefix: &str, started: Instant) -> Option<String> {
    if let Some(events_db) = &config.events_db {
        let input = object("hook_event_name", Json::text("SessionStart"));
        let event = Event {
            decision: "inject",
            input: &input,
            target: None,
            reason: None,
            details: object("roots", Json::Int(config.roots.len() as i64)),
            started,
        };
        journal::record(events_db.as_str(), &event);
    }
    if config.roots.is_empty() {
        return None;
    }
    // Названы действия, а не инструменты: «PowerShell заблокирован» было бы неправдой.
    let mut text = format!(
        "Каталоги в индексе code-index. В них хук отклоняет ТОЛЬКО чтение файлов, поиск по \
         содержимому и обход каталогов нативными средствами: Read, Grep, Glob; Bash cat/head/tail/\
         sed/awk/grep/rg/find/ls; PowerShell Get-Content/Select-String/Get-ChildItem/findstr. \
         Вместо них сразу бери инструменты code-index (repo = алиас справа): {prefix}read_file, \
         {prefix}grep_code, {prefix}grep_text, {prefix}list_files, {prefix}get_function. \
         Всё прочее по этим путям не затронуто — запуск, сборка, \
         git, копирование, правка файлов (Edit/Write). Путей, которых нет в списке, запрет не касается.\n\n"
    );
    for root in &config.roots {
        text.push_str(root.path.as_str());
        if !root.alias.is_empty() {
            text.push_str(" → ");
            text.push_str(root.alias.as_str());
        }
        text.push('\n');
    }
    let fields = vec![
        ("additionalContext".to_string(), Json::String(text)),
        ("hookEventName".to_string(), Json::text("SessionStart")),
    ];
    Some(object("hookSpecificOutput", Json::Object(fields)).to_text())
}

fn object(name: &str, value: Json) -> Json {
    Json::Object(vec![(name.to_string(), value)])
}

/// Домашний каталог для `cd ~`: `USERPROFILE`, иначе `HOME`, в том же виде, что и пути команды.
fn home_dir() -> Option<String> {
    for name in ["USERPROFILE", "HOME"] {
        if let Ok(value) = std::env::var(name) {
            if !value.trim().is_empty() {
                let path = unify(value.as_str());
                return Some(fold_path(path.trim_end_matches('/')));
            }
        }
    }
    None
}

/// Цель вызова для журнала: файл, образец с путём или первые 200 знаков команды.
fn target_text(tool: &str, input: &Json) -> String {
    match tool {
        "Read" => field(input, "file_path").to_string(),
        "Grep" | "Glob" => {
            let pattern = field(input, "pattern");
            let path = field(input, "path");
            let space = if pattern.is_empty() || path.is_empty() {
                ""
            } else {
                " "
            };
            format!("{pattern}{space}{path}")
        }
        "Bash" | "PowerShell" => {
            let mut text = String::new();
            for c in field(input, "command").chars().take(200) {
                text.push(c);
            }
            text
        }
        _ => String::new(),
    }
}

/// Имя каталога, к которому относится вызов. Для журнала годится любой каталог конфига,
/// даже если его сейчас некому обслужить.
fn target_repo(config: Config, tool: &str, input: &Json, cwd: Option<&str>) -> Option<String> {
    let roots = Roots::new(config.roots);
    let cwd = cwd.unwrap_or("");
    let candidates = match tool {
        "Read" => [field(input, "file_path"), "", ""],
        "Grep" => [field(input, "path"), cwd, ""],
        "Glob" => [field(input, "path"), field(input, "pattern"), cwd],
        _ => ["", "", ""],
    };
    for candidate in candidates {
        if let Some(hit) = roots.find(candidate) {
            return Some(roots.list[hit.root].alias.clone());
        }
    }
    // У Bash и PowerShell путь внутри команды.
    let command = fold_path(unify(field(input, "command")).as_str());
    for &root in &roots.longest_first {
        if command.contains(roots.list[root].path.as_str()) {
            return Some(roots.list[root].alias.clone());
        }
    }
    None
}
