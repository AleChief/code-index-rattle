//! Чтение репозитория git без запуска `git`: объекты, pack-файлы, ссылки, история, diff.

mod answer;
pub mod approxidate;
mod args;
pub mod attr;
mod changes;
pub mod clock;
pub mod config;
mod difftool;
pub mod encoding;
pub mod entry_points;
pub mod ere;
mod failure;
pub mod files;
pub mod follow;
pub mod form_diff;
pub mod functions;
mod history;
pub mod inflate;
pub mod moment;
pub mod object;
pub mod odb;
pub mod oid;
pub mod pack;
pub mod paged;
pub mod patch;
pub mod pathspec;
mod place;
pub mod refs;
pub mod rename;
pub mod repo;
pub mod revparse;
pub mod sha1;
mod snapshot;
mod specs;
pub mod staged;
pub mod treediff;
pub mod tz;
pub mod upstream;
pub mod userdiff;
pub mod walk;
pub mod wildmatch;
pub mod xdiff;

use std::time::Instant;

use args::Args;
use ci_base::index::Index;
use ci_bsl_base::MetadataModule;
use ci_json::Json;
use ci_tools::bindings::Bindings;
use ci_tools::{Limits, Reply, ToolSpec};
use clock::Clock;
use failure::{GitError, LATE};
use place::Place;

/// Репозиторий, для которого включён git.
pub struct GitRepo<'a> {
    pub alias: &'a str,
    pub index: &'a Index,
    /// `git_path` из настройки; без него git ищется от корня индекса.
    pub git_path: Option<&'a str>,
    /// Язык репозитория из настройки или определённый по папке; неизвестный — пусто.
    /// От него зависит обход к точкам входа.
    pub language: &'a str,
    pub bindings: &'a dyn Bindings,
    /// Модули 1С (`BslData::modules`): по ним файл относится к объекту метаданных.
    /// Пусто — объект определяется только по раскладке папок.
    pub modules: &'a [MetadataModule],
}

/// Описания инструментов git для `tools/list`.
pub fn specs() -> Vec<ToolSpec> {
    let mut out = Vec::new();
    for (name, description, schema) in specs::TOOLS {
        out.push(ToolSpec {
            name,
            description: description.to_string(),
            input_schema: Json::parse(schema).unwrap_or(Json::Null),
        });
    }
    out
}

/// Ошибка в аргументах, если она есть. Оригинал находит её раньше, чем ищет репозиторий.
pub fn check_args(name: &str, args: &Json) -> Option<Reply> {
    match Args::parse(name, args) {
        Ok(_) => None,
        Err(text) => Some(Reply {
            text,
            is_error: true,
        }),
    }
}

/// Ответ для репозитория, у которого в настройке нет `git = true`.
pub fn disabled(alias: &str) -> Reply {
    let message = format!("git-слой для репозитория {alias} не включён");
    let error = GitError::new(alias, message.as_str()).with_hint(
        "включите git = true в записи [[paths]] daemon.toml (при необходимости задайте \
         git_path). При запуске serve с --path без --config этот файл не применяется. Чтобы \
         использовать записи [[paths]], запустите serve --config <путь к daemon.toml>",
    );
    Reply {
        text: error.to_text(),
        is_error: false,
    }
}

/// Выполнить инструмент без срока: см. `call_until`.
pub fn call(repo: &GitRepo, name: &str, args: &Json, limits: &Limits) -> Option<Reply> {
    call_until(repo, name, args, limits, None)
}

/// Выполнить инструмент. `None` — это не инструмент git. Пределы ответа из `limits`
/// оригинал к инструментам git не применяет: у них свои `limit` и `max_chars`.
///
/// После `until` работа прекращается сама, на каком бы шаге ни была: поток, который
/// обслуживает вызов, снаружи не остановить.
pub fn call_until(
    repo: &GitRepo,
    name: &str,
    args: &Json,
    _limits: &Limits,
    until: Option<Instant>,
) -> Option<Reply> {
    if !args::is_tool(name) {
        return None;
    }
    let args = match Args::parse(name, args) {
        Ok(args) => args,
        Err(text) => {
            return Some(Reply {
                text,
                is_error: true,
            });
        }
    };
    let clock = Clock::new(until);
    let mut answer = match Place::discover(repo, clock) {
        Ok(mut place) => {
            let answer = run(repo, &mut place, name, &args);
            match place.repo.trouble.take() {
                Some(trouble) => Err(place.failed(trouble.as_str())),
                None => answer,
            }
        }
        Err(error) => Err(error),
    };
    if clock.is_over() {
        answer = Err(GitError::new(repo.alias, LATE));
    }
    let text = match (ci_tools::damage(repo.index, repo.bindings), answer) {
        (Some(error), _) => error.to_text(),
        (None, Err(error)) => error.to_text(),
        (None, Ok(text)) => text,
    };
    Some(Reply {
        text,
        is_error: false,
    })
}

fn run(repo: &GitRepo, place: &mut Place, name: &str, args: &Args) -> Result<String, GitError> {
    match name {
        "git_log" => history::git_log(place, args),
        "git_show_file" => snapshot::git_show_file(place, args),
        "git_changed_files" => changes::git_changed_files(place, args),
        "git_changes_by_object" => changes::git_changes_by_object(repo, place, args),
        "git_diff" => difftool::git_diff(place, args),
        _ => functions::git_changed_functions(repo, place, args),
    }
}
