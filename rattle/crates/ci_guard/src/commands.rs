//! Решения по командам Bash и PowerShell: чтение одного файла и поиск по каталогу.

use crate::decide::Decision;
use crate::guard::{BINARY_EXT, Guard};
use crate::paths::{PATHS_CASE_INSENSITIVE, fold_path, is_absolute, join, unify};
use crate::places::has_explicit_path;
use crate::shell::{
    Lines, Vars, awk_read, dir_change, parse_assignment, sed_read, shell_words, split_chain,
    strip_here_strings, strip_heredocs,
};
use std::path::Path;

/// Утилиты поиска и списка. `cat`, `head` и другие чтения одного файла сюда не входят:
/// их запрет требует проверки самого файла.
const BASH_SEARCH: &[&str] = &["grep ", "rg ", "find ", "ls "];
const BASH_LISTING: &[&str] = &["ls "];

/// Командлеты PowerShell того же назначения вместе с псевдонимами.
const PS_SEARCH: &[&str] = &[
    "select-string ",
    "sls ",
    "get-childitem ",
    "gci ",
    "ls ",
    "dir ",
    "findstr ",
];
const PS_LISTING: &[&str] = &["ls ", "dir ", "gci ", "get-childitem "];

pub fn bash(guard: &mut Guard, cmd: &str, cwd: Option<&str>) -> Option<Decision> {
    if cmd.is_empty() {
        return None;
    }
    let original = unify(cmd);
    let folded = fold_path(original.as_str());
    let decision = bash_file_read(guard, cmd, folded.as_str(), cwd);
    if decision.is_some() {
        return decision;
    }
    // Регистр нужен ключам: `-E` и `-e` у grep и rg значат разное.
    let chain = strip_heredocs(original.as_str());
    search(guard, chain.as_str(), original.as_str(), cwd, false)
}

pub fn powershell(guard: &mut Guard, cmd: &str, cwd: Option<&str>) -> Option<Decision> {
    if cmd.is_empty() {
        return None;
    }
    let cmd = strip_here_strings(cmd);
    let original = unify(cmd.as_str());
    let folded = fold_path(original.as_str());
    let decision = ps_file_read(guard, cmd.as_str(), folded.as_str(), cwd);
    if decision.is_some() {
        return decision;
    }
    search(guard, folded.as_str(), original.as_str(), cwd, true)
}

fn starts_with_any(text: &str, starts: &[&str]) -> bool {
    for start in starts {
        if text.starts_with(*start) {
            return true;
        }
    }
    false
}

/// Ищет в цепочке первое звено поиска. Просматривается вся цепочка, а не только начало: самая
/// частая форма — `cd <репо> && grep -rn "x" src/`, и `cd` меняет каталог для следующих звеньев.
fn search(
    guard: &mut Guard,
    chain: &str,
    original: &str,
    cwd: Option<&str>,
    is_powershell: bool,
) -> Option<Decision> {
    let (searches, listings) = if is_powershell {
        (PS_SEARCH, PS_LISTING)
    } else {
        (BASH_SEARCH, BASH_LISTING)
    };
    let mut base = cwd.unwrap_or("").to_string();
    let mut vars = Vars::default();
    for part in split_chain(chain) {
        let spelled = vars.expand(part.trim());
        let part = fold_path(spelled.as_str());
        // `root="/c/tmp"` — не команда, а значение для следующих звеньев.
        if let Some((name, value)) = parse_assignment(spelled.as_str(), is_powershell) {
            vars.set(name, value);
            continue;
        }
        if let Some(folder) = dir_change(part.as_str(), base.as_str(), guard.home.as_deref()) {
            base = folder;
            continue;
        }
        // История git индексом не покрыта: `git grep` начинается не с имени утилиты.
        let head = part.to_lowercase();
        if !starts_with_any(head.as_str(), searches) {
            continue;
        }
        // Размер и дату существующих файлов list_files не отдаёт, и запрет завёл бы в тупик.
        if starts_with_any(head.as_str(), listings) && lists_files(part.as_str(), base.as_str()) {
            continue;
        }
        let label = if is_powershell {
            "PowerShell-чтение"
        } else {
            "Bash-чтение"
        };
        return redirect(guard, spelled.as_str(), original, base.as_str(), label);
    }
    None
}

/// Есть ли у звена `ls` цели и все ли они — существующие файлы. Голый `ls`, каталог и маска
/// остаются списком.
fn lists_files(link: &str, base: &str) -> bool {
    let mut has_target = false;
    for word in link.split_whitespace().skip(1) {
        if word.starts_with('-') {
            continue;
        }
        let target = word.trim_matches('"').trim_matches('\'');
        if target.is_empty() || target.contains('*') || target.contains('?') {
            return false;
        }
        let path = if is_absolute(target) {
            target.to_string()
        } else {
            join(base, target)
        };
        if !Path::new(path.as_str()).is_file() {
            return false;
        }
        has_target = true;
    }
    has_target
}

/// Находит индексированный каталог звена поиска, отсеивает исключения проекта и запрещает
/// с подсказкой про инструменты code-index. `spelled` — звено в исходном регистре.
fn redirect(
    guard: &mut Guard,
    spelled: &str,
    original: &str,
    base: &str,
    label: &str,
) -> Option<Decision> {
    let folded = fold_path(spelled);
    let link = folded.as_str();
    // Нераскрытая подстановка: цель неизвестна, а запрет по каталогу сессии мог бы не иметь
    // к команде отношения.
    if link.contains('$') || link.contains('`') {
        return None;
    }
    let lowered = link.to_lowercase();
    for extension in BINARY_EXT {
        if lowered.contains(*extension) {
            return None;
        }
    }
    let root = target_root(guard, spelled, link, base)?;
    for word in link.split_whitespace().skip(1) {
        if word.starts_with('-') {
            continue;
        }
        let word = original_word(word, original)
            .trim_matches('"')
            .trim_matches('\'');
        // Абсолютный путь считается от своего корня, остальные слова — от найденного.
        let (place, rel) = match guard.roots.find(word) {
            Some(hit) => (hit.root, hit.rel),
            None => (root, word.to_string()),
        };
        if !rel.is_empty() && guard.is_excluded(place, rel.as_str()) {
            return None;
        }
    }
    let alias = guard.roots.list[root].alias.clone();
    let grep_code = guard.tool("grep_code");
    let grep_text = guard.tool("grep_text");
    let read_file = guard.tool("read_file");
    let list_files = guard.tool("list_files");
    let get_stats = guard.tool("get_stats");
    Some(Decision::Deny(format!(
        "{label} по индексированному пути (repo='{alias}') запрещено. На индексированных \
         файлах MCP дешевле в 3-10×: инструменты code-index {grep_code}/{grep_text}/{read_file}/\
         {list_files}(repo=\"{alias}\", ...). Список репо — {get_stats}()."
    )))
}

/// Каталог, чей путь есть в звене; если явного пути нет — каталог, в котором звено выполняется.
fn target_root(guard: &Guard, spelled: &str, link: &str, base: &str) -> Option<usize> {
    for &root in &guard.roots.longest_first {
        if contains_path(link, guard.roots.list[root].path.as_str()) {
            return Some(root);
        }
    }
    if has_explicit_path(spelled) {
        return None;
    }
    Some(guard.roots.find(base)?.root)
}

/// Встречается ли `prefix` на границе пути, а не как часть более длинного имени:
/// `code-index` не должен находиться в `code-index-guard`.
pub fn contains_path(text: &str, prefix: &str) -> bool {
    let mut rest = text;
    while let Some(at) = rest.find(prefix) {
        let found = &rest[at..];
        match found.as_bytes().get(prefix.len()) {
            Some(byte) if byte.is_ascii_alphanumeric() || *byte == b'-' || *byte == b'_' => {}
            _ => return true,
        }
        // Совпадения могут перекрываться, поэтому сдвиг на один знак.
        let mut chars = found.chars();
        chars.next();
        rest = chars.as_str();
    }
    false
}

/// Слово звена в исходном написании команды: звено разобрано после `fold_path`, а индекс
/// хранит путь как есть. Слово, которого в команде нет (раскрытая переменная), не меняется.
fn original_word<'a>(word: &'a str, original: &'a str) -> &'a str {
    if PATHS_CASE_INSENSITIVE {
        for candidate in original.split_whitespace() {
            if fold_path(candidate) == word {
                return candidate;
            }
        }
    }
    word
}

/// Всё, что сложнее чтения одного файла: конвейер, перенаправление, подстановка, цепочка, маска.
fn is_compound(cmd: &str) -> bool {
    cmd.contains("&&")
        || cmd.contains(|c: char| {
            c == '|'
                || c == '>'
                || c == '<'
                || c == '`'
                || c == '$'
                || c == ';'
                || c == '*'
                || c == '?'
                || c == '~'
        })
}

/// Чтение одного файла через `cat`, `head`, `tail`, `sed` или `awk`.
fn bash_file_read(
    guard: &mut Guard,
    cmd: &str,
    folded: &str,
    cwd: Option<&str>,
) -> Option<Decision> {
    let start = folded.trim_start().to_lowercase();
    let mut util = "";
    for name in ["sed", "awk", "cat", "head", "tail"] {
        if let Some(rest) = start.strip_prefix(name) {
            if rest.starts_with(' ') {
                util = name;
            }
        }
    }
    let (lines, file) = match util {
        "" => return None,
        "sed" | "awk" => {
            // Скрипт в кавычках содержит `<`, `$` и `&&`, поэтому слова делятся по кавычкам.
            let words = shell_words(cmd)?;
            let args = words.get(1..)?;
            let (lines, file) = if util == "sed" {
                sed_read(args)?
            } else {
                awk_read(args)?
            };
            (lines, file.replace('\\', "/"))
        }
        _ => plain_read(cmd, util)?,
    };
    if let Lines::Range(first, last) = lines {
        if first < 1 || last.unwrap_or(first) < first {
            return None;
        }
    }
    deny_file_read(guard, "Bash-чтение", util, file.as_str(), lines, cwd)
}

/// `cat ФАЙЛ`, `head -n N ФАЙЛ`, `tail -N ФАЙЛ`: ровно один файл и известные ключи.
fn plain_read(cmd: &str, util: &str) -> Option<(Lines, String)> {
    if is_compound(cmd) {
        return None;
    }
    let words: Vec<&str> = cmd.split_whitespace().collect();
    let mut file: Option<&str> = None;
    let mut count: i64 = 10;
    let mut i = 1;
    while i < words.len() {
        let word = words[i];
        if let Some(key) = word.strip_prefix('-') {
            // Любой ключ `cat` меняет вывод.
            if util == "cat" {
                return None;
            }
            if key == "n" {
                i += 1;
                count = words.get(i)?.parse::<i64>().ok()?;
            } else if let Some(number) = key.strip_prefix('n') {
                count = number.parse::<i64>().ok()?;
            } else if !key.is_empty() && key.bytes().all(|byte: u8| byte.is_ascii_digit()) {
                count = key.parse::<i64>().ok()?;
            } else {
                return None;
            }
        } else if file.is_none() {
            file = Some(word);
        } else {
            return None;
        }
        i += 1;
    }
    let file = file?.trim_matches('"').trim_matches('\'');
    if count <= 0 {
        return None;
    }
    let lines = match util {
        "head" => Lines::Range(1, Some(count)),
        "tail" => Lines::Last(count),
        _ => Lines::All,
    };
    Some((lines, file.to_string()))
}

/// Чтение одного файла через `Get-Content` и его псевдонимы.
fn ps_file_read(guard: &mut Guard, cmd: &str, folded: &str, cwd: Option<&str>) -> Option<Decision> {
    let start = folded.trim_start().to_lowercase();
    let mut util = "";
    for name in ["get-content", "gc", "cat", "type"] {
        if let Some(rest) = start.strip_prefix(name) {
            if rest.starts_with(' ') {
                util = name;
            }
        }
    }
    if util.is_empty() || is_compound(cmd) {
        return None;
    }
    let words: Vec<&str> = cmd.split_whitespace().collect();
    let mut file: Option<&str> = None;
    let mut head: Option<i64> = None;
    let mut tail: Option<i64> = None;
    let mut i = 1;
    while i < words.len() {
        let word = words[i];
        let key = if word.starts_with('-') {
            word.to_lowercase()
        } else {
            String::new()
        };
        match key.as_str() {
            "" | "-path" | "-literalpath" => {
                if !key.is_empty() {
                    i += 1;
                }
                if file.is_some() {
                    return None;
                }
                file = Some(*words.get(i)?);
            }
            "-totalcount" | "-first" | "-head" => {
                i += 1;
                head = Some(words.get(i)?.parse::<i64>().ok()?);
            }
            "-tail" | "-last" => {
                i += 1;
                tail = Some(words.get(i)?.parse::<i64>().ok()?);
            }
            // Вывод файла не меняют.
            "-raw" | "-force" | "-nonewline" => {}
            "-encoding" => i += 1,
            _ => return None,
        }
        i += 1;
    }
    let mut file = file?.trim_matches('"').trim_matches('\'').to_string();
    if file.contains(":\\") {
        file = file.replace('\\', "/");
    }
    if head.unwrap_or(1) <= 0 || tail.unwrap_or(1) <= 0 {
        return None;
    }
    let lines = match (head, tail) {
        (Some(count), _) => Lines::Range(1, Some(count)),
        (None, Some(count)) => Lines::Last(count),
        (None, None) => Lines::All,
    };
    deny_file_read(guard, "PowerShell-чтение", util, file.as_str(), lines, cwd)
}

/// Запрещает чтение одного файла с подсказкой `read_file` на те же строки. Воздерживается,
/// если файла в индексе нет или индекс отстал.
fn deny_file_read(
    guard: &mut Guard,
    label: &str,
    util: &str,
    file: &str,
    lines: Lines,
    cwd: Option<&str>,
) -> Option<Decision> {
    let path = if is_absolute(file) {
        file.to_string()
    } else {
        join(cwd?, file)
    };
    let hit = guard.roots.find(path.as_str())?;
    if !guard.is_blockable(hit.root, hit.rel.as_str()) {
        return None;
    }
    let (alias, rel) = (guard.alias(&hit), hit.rel);
    let (read_file, stat_file) = (guard.tool("read_file"), guard.tool("stat_file"));
    let place = format!("repo=\"{alias}\", path=\"{rel}\"");
    let how = match lines {
        Lines::All => format!("{read_file}({place})"),
        Lines::Range(first, None) => format!("{read_file}({place}, line_start={first})"),
        Lines::Range(first, Some(last)) => {
            format!("{read_file}({place}, line_start={first}, line_end={last})")
        }
        Lines::Last(count) => format!(
            "{stat_file}({place}) для lines_total, затем \
             {read_file}({place}, line_start=lines_total-{count}+1)"
        ),
    };
    Some(Decision::Deny(format!(
        "{label} '{util}' по индексированному файлу (repo='{alias}') запрещено. \
         MCP отдаёт дешевле и точнее, инструментами code-index: {how}."
    )))
}
