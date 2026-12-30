//! Команды над индексом одной папки: `index`, `stats`, `query`, `clean`, `init`, поиски.
//!
//! Читающие команды берут сохранённый индекс вместе с файлом изменений и блокировок не
//! берут, пишущие (`index`, `clean`) занимают блокировку владельца.

use crate::bodies::{self, Query};
use crate::cli::Parsed;
use crate::records;
use ci_base::index::Index;
use ci_base::paths::{INDEX_FILE, data_file, repo_file};
use ci_config::home;
use ci_daemon::extra::Extra;
use ci_daemon::keeper::Keeper;
use ci_daemon::lock::{self, Lock, LockError};
use ci_daemon::{changes, languages, log, pretty};
use ci_index::Problem;
use ci_json::Json;
use ci_tools::bindings::NoBindings;
use ci_tools::store::{self, Kind};
use ci_tools::{Limits, Scope};
use std::io::ErrorKind;
use std::time::Instant;

/// Содержимое `config.json` по умолчанию — то же, что пишет оригинал. Поля, которых порт
/// не читает, оставлены: файл общий, и оригинал по нему работает.
const DEFAULT_CONFIG: &str = r#"{
  "exclude_dirs": [],
  "exclude_file_patterns": [],
  "extra_text_extensions": [],
  "max_file_size": 1048576,
  "max_code_file_size_bytes": 5242880,
  "grep_code_trigram": false,
  "max_files": 0,
  "bulk_threshold": 10,
  "languages": [
    "python",
    "javascript",
    "typescript",
    "java",
    "rust",
    "go",
    "bsl",
    "php",
    "c",
    "cpp",
    "csharp",
    "ruby",
    "swift",
    "html"
  ],
  "repo_language": null,
  "batch_size": 2000,
  "chunk_budget_bytes": 536870912,
  "storage_mode": "auto",
  "memory_max_percent": 50,
  "memory_estimate_factor": 2.0,
  "debounce_ms": 1500,
  "quick_window_ms": 50,
  "batch_ms": 30000,
  "bulk_batch_threshold": 8000,
  "flush_interval_sec": 30,
  "defer_fts": false
}"#;

/// Папки, которые исключаются всегда.
const EXCLUDE_DIRS: &str = "node_modules, .venv, __pycache__, .git, .code-index, target, \
    .mypy_cache, .pytest_cache, .tox, dist, build, obj, out, publish, .vs, .worktrees, venv, env, \
    .env";

/// Выполняет команду и возвращает текст для stdout.
pub fn run(command: &Parsed) -> Result<String, String> {
    match command.name.as_str() {
        "index" => index(command),
        "init" => init(path_of(command)),
        "clean" => clean(path_of(command)),
        name => {
            let root = home::canonical(path_of(command));
            if name == "get-imports" && !command.has("file-id") && !command.has("module") {
                return Err("Укажите --file-id <ID> или --module <имя_модуля>".to_string());
            }
            if name == "grep-body" && !command.has("pattern") && !command.has("regex") {
                return Err("Укажите --pattern <подстрока> или --regex <выражение>".to_string());
            }
            let index = load(root.as_str())?;
            read(command, root.as_str(), &index)
        }
    }
}

fn path_of(command: &Parsed) -> &str {
    command.get("path").unwrap_or(".")
}

/// Сохранённый индекс папки.
pub fn load(root: &str) -> Result<Index, String> {
    match changes::load(root) {
        Ok(loaded) => Ok(loaded.index),
        Err(error) => Err(format!("Не удалось открыть индекс (readonly): {error}")),
    }
}

pub fn acquire(root: &str, who: &str) -> Result<Lock, LockError> {
    if let Err(error) = std::fs::create_dir_all(data_file(root, "")) {
        return Err(LockError::Failed(format!(
            "Не удалось создать директорию {:?}: {error}",
            data_file(root, "")
        )));
    }
    lock::acquire(data_file(root, ci_base::paths::LOCK_FILE).as_str(), who)
}

fn index(command: &Parsed) -> Result<String, String> {
    let given = if command.words.is_empty() {
        path_of(command)
    } else {
        command.word(0)
    };
    let root = home::canonical(given);
    match std::fs::metadata(root.as_str()) {
        Ok(found) if found.is_dir() => {}
        Ok(_) => return Err(format!("{given}: это не папка")),
        Err(error) => return Err(format!("{given}: {error}")),
    }
    if let Some(file) = command.get("out") {
        return index_elsewhere(root.as_str(), file);
    }
    let lock = match acquire(root.as_str(), "Индексация пути") {
        Ok(lock) => lock,
        Err(LockError::Failed(message)) => return Err(message),
        Err(busy) => {
            return Err(format!(
                "{busy}. Базу {} сейчас пишет другой процесс — демон code-index или другая \
                 команда index; повторите, когда он освободит её (для папки демона — после \
                 `daemon stop` или исключения её из daemon.toml)",
                data_file(root.as_str(), INDEX_FILE)
            ));
        }
    };
    let started = Instant::now();
    let mut keeper = Keeper::new(root.as_str(), ci_index::default_options(), Some(lock));
    let outcome = if command.has("force") {
        keeper.rebuild()
    } else {
        keeper.start().map(|_| ())
    };
    if let Err(message) = outcome {
        keeper.release();
        return Err(message);
    }
    let index = keeper.index()?;
    let core = started.elapsed();
    let extras = Instant::now();
    if command.has("force") {
        if let Err(error) = ci_bsl::forget(root.as_str()) {
            log::warn(format!("[{root}] прежние данные 1С не удалены: {error}"));
        }
    }
    let language = languages::language_of(&None, root.as_str());
    let mut extra = Extra::open(&index, root.as_str(), language.as_deref())?;
    let saved = extra.save(&index);
    let extras = extras.elapsed();
    let too_big = ci_index::count_big_texts(root.as_str(), &ci_index::default_options());
    let summary = totals(&keeper, too_big.unwrap_or(0));
    let problems = keeper.problems().to_vec();
    drop(index);
    let flush = Instant::now();
    keeper.finish()?;
    if let Err(error) = saved {
        return Err(format!("данные языка не сохранены: {error}"));
    }
    let flush = flush.elapsed();
    Ok(format!(
        "Индексация завершена за {} мс (ядро {} + extras {} + сброс на диск {})\n{summary}{}",
        (core + extras + flush).as_millis(),
        core.as_millis(),
        extras.as_millis(),
        flush.as_millis(),
        errors(problems.as_slice())
    ))
}

/// Тексты сверх предела размера обход отсеивает сам, поэтому найденными они не считаются.
fn totals(keeper: &Keeper, too_big: usize) -> String {
    let stats = keeper.stats();
    let indexed = stats.added + stats.changed;
    let scanned = indexed + stats.unchanged + keeper.skipped();
    counts(
        scanned,
        indexed,
        stats.unchanged,
        keeper.skipped() + too_big,
        stats.removed,
    )
}

fn counts(
    scanned: usize,
    indexed: usize,
    unchanged: usize,
    skipped: usize,
    removed: usize,
) -> String {
    format!(
        "  Найдено файлов:        {scanned}\n  Проиндексировано:      {indexed}\n  Без изменений:         {unchanged}\n  Не индексируется:      {skipped}\n  Удалено из индекса:    {removed}\n"
    )
}

fn errors(problems: &[Problem]) -> String {
    if problems.is_empty() {
        return String::new();
    }
    let mut out = format!("  Ошибок:                {}\n", problems.len());
    for problem in problems {
        out.push_str(format!("    [ERR] {}: {}\n", problem.path, problem.message).as_str());
    }
    out
}

/// Куда на самом деле пишется файл, которого может ещё не быть.
fn target_of(file: &str) -> String {
    if home::exists(file) {
        return home::canonical(file);
    }
    match file.rsplit_once('/') {
        Some(("", _)) => file.to_string(),
        Some((folder, name)) => home::join(home::canonical(folder).as_str(), name),
        None => home::join(home::canonical(".").as_str(), file),
    }
}

/// `--out`: индекс в чужом файле репозитория не касается, поэтому и блокировки не берёт.
fn index_elsewhere(root: &str, file: &str) -> Result<String, String> {
    let own = data_file(root, INDEX_FILE);
    if target_of(file) == target_of(own.as_str()) {
        return Err(format!(
            "--out указывает на индекс проекта {own}: вызовите index без --out"
        ));
    }
    let started = Instant::now();
    let built = ci_index::build_into(root, &ci_index::default_options(), file);
    let (index, problems) = match built {
        Ok(built) => built,
        Err(error) => return Err(error.to_string()),
    };
    let took = started.elapsed().as_millis();
    let files = index.files.len();
    Ok(format!(
        "Индексация завершена за {took} мс (ядро {took} + extras 0 + сброс на диск 0)\n{}{}",
        counts(files, files, 0, 0, 0),
        errors(problems.as_slice())
    ))
}

fn init(path: &str) -> Result<String, String> {
    let root = home::canonical(path);
    let file = repo_file(root.as_str(), "config.json");
    if home::exists(file.as_str()) {
        return Ok(format!(
            "Конфигурация уже существует: {file}\nДля перезаписи удалите файл вручную.\n"
        ));
    }
    let folder = repo_file(root.as_str(), "");
    if let Err(error) = std::fs::create_dir_all(folder.as_str()) {
        return Err(format!("{folder}: {error}"));
    }
    if let Err(error) = std::fs::write(file.as_str(), DEFAULT_CONFIG) {
        return Err(format!("{file}: {error}"));
    }
    Ok(format!(
        "Создан файл конфигурации: {file}\nОтредактируйте его при необходимости:\n  \
         exclude_dirs          — дополнительные директории для исключения (встроенно исключаются \
         всегда: {EXCLUDE_DIRS})\n  extra_text_extensions — дополнительные расширения для \
         FTS-индексации\n  max_file_size         — макс. размер текстового файла в байтах (по \
         умолчанию 1 МБ, не влияет на код)\n  max_files             — лимит файлов (0 = без \
         лимита)\n"
    ))
}

/// Удаляет из индекса файлы, которых точно нет на диске. Недоступные остаются.
fn clean(path: &str) -> Result<String, String> {
    let root = home::canonical(path);
    // Без индекса чистить нечего; и папку для него создавать незачем.
    let _ = load(root.as_str())?;
    let lock = match acquire(root.as_str(), "Очистка пути") {
        Ok(lock) => lock,
        Err(error) => return Err(error.to_string()),
    };
    let outcome = clean_locked(root.as_str());
    lock.release();
    outcome
}

fn clean_locked(root: &str) -> Result<String, String> {
    let index = load(root)?;
    let total = index.files.len();
    let mut out = String::new();
    let mut gone = Vec::new();
    let mut unreachable = 0;
    for entry in &index.files {
        match std::fs::symlink_metadata(format!("{root}/{}", entry.path)) {
            Ok(_) => {}
            Err(error) if is_gone(error.kind()) => {
                out.push_str(format!("  Удалён: {}\n", entry.path).as_str());
                gone.push(entry.path.clone());
            }
            Err(error) => {
                unreachable += 1;
                log::warn(format!(
                    "clean: {} недоступен ({error}) — запись оставлена в индексе",
                    entry.path
                ));
            }
        }
    }
    if !gone.is_empty() {
        let removed = gone.len();
        let file = data_file(root, INDEX_FILE);
        if let Err(error) = save_without(&index, &gone, file.as_str()) {
            return Err(format!("{file}: {error}"));
        }
        // Прежние изменения уже в индексе, а новый отпечаток с ними не сходится.
        let _ = std::fs::remove_file(changes::changes_file(root));
        out.push_str(done(total, removed).as_str());
    } else {
        out.push_str(done(total, 0).as_str());
    }
    if unreachable > 0 {
        out.push_str(
            format!(
                "  Не удалось проверить {unreachable} файл(ов) (нет доступа, файл занят или том \
                 недоступен) — их записи оставлены. Повторите очистку, когда путь снова будет \
                 доступен.\n"
            )
            .as_str(),
        );
    }
    Ok(out)
}

fn save_without(index: &Index, gone: &[String], file: &str) -> std::io::Result<()> {
    ci_index::save(&index.without(gone)?, file)?;
    Ok(())
}

fn done(total: usize, removed: usize) -> String {
    format!("Очистка завершена: проверено {total} файлов, удалено {removed} записей.\n")
}

fn is_gone(kind: ErrorKind) -> bool {
    matches!(kind, ErrorKind::NotFound | ErrorKind::NotADirectory)
}

fn lines(value: &Json) -> String {
    format!("{}\n", pretty::print(value))
}

/// Предел выдачи: число уже проверено при разборе командной строки.
fn limit_of(command: &Parsed) -> usize {
    match command.number("limit") {
        Some(limit) => usize::try_from(limit).unwrap_or(usize::MAX),
        None => usize::MAX,
    }
}

fn read(command: &Parsed, root: &str, index: &Index) -> Result<String, String> {
    let language = command.get("language");
    let word = command.word(0);
    let ids = records::Ids::of(index);
    let mut items = Vec::new();
    match command.name.as_str() {
        "stats" => return Ok(stats(root, index, command.has("json"))),
        "query" => return Ok(query(index, &ids, word, language, command.has("json"))),
        "search-function" | "search-class" => {
            let kind = if command.name == "search-function" {
                Kind::Function
            } else {
                Kind::Class
            };
            let limit = limit_of(command);
            let mut scope = Scope::single();
            for at in store::search(index, kind, word, limit, language, &mut scope)? {
                items.push(ids.definition(index, kind, at));
            }
        }
        "get-function" => {
            for at in store::by_name(index, Kind::Function, word) {
                items.push(ids.definition(index, Kind::Function, at));
            }
        }
        "get-class" => {
            for at in store::by_name(index, Kind::Class, word) {
                items.push(ids.definition(index, Kind::Class, at));
            }
        }
        "get-callers" | "get-callees" => {
            let by_caller = command.name == "get-callees";
            for at in store::calls(index, by_caller, word, language, None) {
                items.push(ids.call(index, at));
            }
        }
        "get-imports" => {
            let found = match command.number("file-id") {
                Some(id) => match usize::try_from(id) {
                    Ok(id) if id > 0 => store::imports_of_file(index, id - 1),
                    _ => Vec::new(),
                },
                None => {
                    let module = command.get("module").unwrap_or("");
                    store::imports_of_module(index, module, language)
                }
            };
            for at in found {
                items.push(ids.import(index, at));
            }
        }
        "get-file-summary" => {
            return Ok(match store::resolve_path(index, word)? {
                Some(file) => lines(&ids.summary(index, file)),
                None => "null\n".to_string(),
            });
        }
        "search-text" => items = search_text(command, index)?,
        "grep-body" => {
            let limit = match command.number("limit") {
                Some(limit) => usize::try_from(limit).unwrap_or(0),
                None => usize::MAX,
            };
            let query = Query {
                pattern: command.get("pattern"),
                regex: command.get("regex"),
                language: command.get("language"),
                limit,
            };
            items = bodies::grep(index, &query)?;
        }
        name => return Err(format!("команда {name} не выполняется над индексом")),
    }
    Ok(lines(&Json::Array(items)))
}

/// Находки инструмента `search_text`.
fn search_text(command: &Parsed, index: &Index) -> Result<Vec<Json>, String> {
    let mut args = vec![("query".to_string(), Json::text(command.word(0)))];
    if let Some(language) = command.get("language") {
        args.push(("language".to_string(), Json::text(language)));
    }
    if let Some(limit) = command.number("limit") {
        args.push(("limit".to_string(), Json::Int(limit)));
    }
    // Команде печатать можно сколько угодно: предел ответа нужен модели, а не человеку.
    let limits = Limits {
        response_bytes: 0,
        ..Limits::standard()
    };
    let args = Json::Object(args);
    let reply = ci_tools::call_bound("default", index, "search_text", &args, &limits, &NoBindings);
    if reply.is_error {
        return Err(reply.text);
    }
    let answer = match Json::parse(reply.text.as_str()) {
        Ok(answer) => answer,
        Err(_) => return Err(reply.text),
    };
    if let Some(error) = answer.get("error").and_then(Json::as_str) {
        // Имя инструмента команде ни к чему.
        let error = error.strip_prefix("search_text: ").unwrap_or(error);
        return Err(error.to_string());
    }
    let mut out = Vec::new();
    if let Some(Json::Array(items)) = answer.get("result") {
        for item in items {
            out.push(records::found(item));
        }
    }
    Ok(out)
}

fn stats(root: &str, index: &Index, is_json: bool) -> String {
    let totals = records::totals(index);
    if is_json {
        let mut fields = Vec::new();
        for (name, _, count) in totals {
            fields.push((name.to_string(), Json::Int(count as i64)));
        }
        return lines(&Json::Object(fields));
    }
    let mut out = format!(
        "Статистика индекса: {}\n─────────────────────────────────────\n",
        data_file(root, INDEX_FILE)
    );
    for (_, title, count) in totals {
        out.push_str(format!("  {title:<14} {count}\n").as_str());
    }
    out
}

fn query(
    index: &Index,
    ids: &records::Ids,
    symbol: &str,
    language: Option<&str>,
    is_json: bool,
) -> String {
    let found = store::find_symbol(index, symbol, language);
    if is_json {
        return lines(&ids.symbols(index, &found));
    }
    let text = records::describe(index, &found);
    if text.is_empty() {
        return format!("Символ '{symbol}' не найден в индексе.\n");
    }
    format!("Результаты поиска символа '{symbol}':\n{text}")
}
