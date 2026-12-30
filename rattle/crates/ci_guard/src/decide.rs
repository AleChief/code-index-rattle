//! Решения по инструментам Read, Grep и Glob и общий вход для всех.

use crate::commands;
use crate::guard::{BINARY_EXT, Guard};
use crate::shell::{MAX_COMMAND, strip_heredocs};
use ci_json::Json;
use std::path::Path;

#[derive(Debug, Clone, PartialEq)]
pub enum Decision {
    Deny(String),
    Allow,
}

/// Строковое поле или пустая строка.
pub fn field<'a>(input: &'a Json, key: &str) -> &'a str {
    match input.get(key) {
        Some(value) => value.as_str().unwrap_or(""),
        None => "",
    }
}

/// `None` — воздержаться: решает следующий хук или сам клиент.
pub fn decide(guard: &mut Guard, tool: &str, input: &Json, cwd: Option<&str>) -> Option<Decision> {
    if field(input, "command").len() > MAX_COMMAND {
        return None;
    }
    match tool {
        "Read" => read(guard, input),
        "Grep" => grep(guard, input, cwd),
        "Glob" => glob(guard, input, cwd),
        "Bash" => {
            let command = field(input, "command");
            let decision = commands::bash(guard, command, cwd);
            if decision.is_some() {
                return decision;
            }
            // Codex CLI на Windows присылает команды PowerShell под именем «Bash».
            commands::powershell(guard, strip_heredocs(command).as_str(), cwd)
        }
        "PowerShell" => commands::powershell(guard, field(input, "command"), cwd),
        _ => None,
    }
}

fn read(guard: &mut Guard, input: &Json) -> Option<Decision> {
    let file = field(input, "file_path");
    let hit = guard.roots.find(file)?;
    // Гейту Edit достаточно прочитать одну первую строку. Любое другое чтение, даже
    // нескольких строк, идёт через индекс.
    let limit = input.get("limit").and_then(|value: &Json| value.as_i64());
    let offset = input.get("offset").and_then(|value: &Json| value.as_i64());
    if limit == Some(1) && (offset.is_none() || offset == Some(0) || offset == Some(1)) {
        return Some(Decision::Allow);
    }
    if !guard.is_blockable(hit.root, hit.rel.as_str()) {
        return None;
    }
    let (alias, rel) = (guard.alias(&hit), hit.rel);
    let read_file = guard.tool("read_file");
    let get_function = guard.tool("get_function");
    let get_file_summary = guard.tool("get_file_summary");
    Some(Decision::Deny(format!(
        "Read запрещён на индексированном пути (repo='{alias}'). Файл в индексе — \
         MCP отдаёт его в 3-10× дешевле по токенам. Возьми инструменты code-index \
         (как назван сервер в этой сессии — видно по списку инструментов): \
         {read_file}(repo=\"{alias}\", path=\"{rel}\", line_start=N, line_end=M). \
         Функцию целиком: {get_function}(repo=\"{alias}\", function_name=\"...\"). \
         Карту файла: {get_file_summary}(repo=\"{alias}\", path=\"{rel}\"). \
         Для гейта Edit допустим Read(file_path=\"{file}\", offset=1, limit=1)."
    )))
}

fn grep(guard: &mut Guard, input: &Json, cwd: Option<&str>) -> Option<Decision> {
    let path = field(input, "path");
    let glob = field(input, "glob");
    if !path.is_empty() && !Path::new(path.replace('\\', "/").as_str()).exists() {
        return None;
    }
    // Без пути поиск идёт от каталога сессии.
    let place = if path.is_empty() {
        cwd.unwrap_or("")
    } else {
        path
    };
    let hit = guard.roots.find(place)?;
    // `Grep(glob=".env")` из корня указывает на файл вне индекса так же, как `path=".../.env"`.
    if guard.is_excluded(hit.root, hit.rel.as_str())
        || (!glob.is_empty() && guard.is_excluded(hit.root, glob))
    {
        return None;
    }
    let alias = guard.alias(&hit);
    let (grep_code, grep_text) = (guard.tool("grep_code"), guard.tool("grep_text"));
    Some(Decision::Deny(format!(
        "Grep запрещён на индексированном пути (repo='{alias}'). Используй инструменты code-index: \
         {grep_code}(repo=\"{alias}\", regex=\"...\", language=\"...\") по коду или \
         {grep_text}(repo=\"{alias}\", regex=\"...\", path_glob=\"...\") по yaml/md/json."
    )))
}

fn glob(guard: &mut Guard, input: &Json, cwd: Option<&str>) -> Option<Decision> {
    let path = field(input, "path");
    let pattern = field(input, "pattern");
    let lowered = pattern.to_lowercase();
    for extension in BINARY_EXT {
        if lowered.ends_with(*extension) {
            return None; // list_files такого файла не вернёт
        }
    }
    // Образец сам бывает путём, а относительный образец считается от каталога сессии.
    let session = if path.is_empty() {
        cwd.unwrap_or("")
    } else {
        ""
    };
    for candidate in [path, pattern, session] {
        let hit = match guard.roots.find(candidate) {
            Some(hit) => hit,
            None => continue,
        };
        let target = if hit.rel.is_empty() {
            pattern
        } else {
            hit.rel.as_str()
        };
        if guard.is_excluded(hit.root, target)
            || (!pattern.is_empty() && guard.is_excluded(hit.root, pattern))
        {
            return None;
        }
        let (alias, list_files) = (guard.alias(&hit), guard.tool("list_files"));
        return Some(Decision::Deny(format!(
            "Glob запрещён на индексированном пути (repo='{alias}'). Используй инструмент \
             code-index {list_files}(repo=\"{alias}\", pattern=\"...\", language=\"...\")."
        )));
    }
    None
}
