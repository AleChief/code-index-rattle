//! Есть ли в звене поиска явный путь: абсолютный, от домашнего каталога или с буквой диска.
//!
//! Образец поиска путём не считается: `grep -rn "//TODO" .` ищет в текущей папке. Когда неясно,
//! образец это, значение ключа или путь, слово не считается путём: лишний отказ безопаснее
//! лишнего пропуска.

/// Ключи, значение которых может стоять отдельным словом: `-A 3`, `--include "*.rs"`. У grep и
/// rg они разные: `-E` у rg — кодировка, а у grep — вид образца.
struct ValuedKeys {
    short: &'static str,
    long: &'static [&'static str],
}

const GREP_VALUED: ValuedKeys = ValuedKeys {
    short: "ABCDdefm",
    long: &[
        "after-context",
        "before-context",
        "binary-files",
        "context",
        "devices",
        "directories",
        "exclude",
        "exclude-dir",
        "exclude-from",
        "file",
        "group-separator",
        "include",
        "include-dir",
        "label",
        "max-count",
        "regexp",
    ],
};

const RG_VALUED: ValuedKeys = ValuedKeys {
    short: "ABCEMTdefgjmrt",
    long: &[
        "after-context",
        "before-context",
        "color",
        "colors",
        "context",
        "context-separator",
        "dfa-size-limit",
        "encoding",
        "engine",
        "field-context-separator",
        "field-match-separator",
        "file",
        "generate",
        "glob",
        "hostname-bin",
        "hyperlink-format",
        "iglob",
        "ignore-file",
        "max-columns",
        "max-count",
        "max-depth",
        "maxdepth",
        "max-filesize",
        "path-separator",
        "pre",
        "pre-glob",
        "regex-size-limit",
        "regexp",
        "replace",
        "sort",
        "sortr",
        "threads",
        "type",
        "type-add",
        "type-clear",
        "type-not",
    ],
};

/// Утилиты без списка ключей, у которых первым идёт образец поиска, а пути — после него.
const PATTERN_FIRST: &[&str] = &["select-string", "sls", "findstr"];

/// Слово звена. `is_quoted` — начинается с кавычки.
struct Word {
    is_quoted: bool,
    text: String,
}

/// Есть ли в звене явный путь: диск, домашний каталог или слово, начатое с `/`, в том числе в
/// кавычках. `link` — в исходном регистре.
pub fn has_explicit_path(link: &str) -> bool {
    if link.contains(":/") || link.contains("~/") {
        return true;
    }
    let words = words_of(link);
    if let Some((util, args)) = words.split_first() {
        let valued = match util.text.to_lowercase().as_str() {
            "grep" => Some(&GREP_VALUED),
            "rg" => Some(&RG_VALUED),
            "find" => return find_starts_outside(args),
            _ => None,
        };
        if let Some(valued) = valued {
            return searches_outside(args, valued);
        }
    }
    let is_absolute = link
        .split_whitespace()
        .any(|word: &str| word.starts_with('/'));
    is_absolute || has_quoted_path(&words)
}

/// Называют ли `grep` и `rg` абсолютный путь. Ключи, их значения и образец — не места поиска.
fn searches_outside(args: &[Word], valued: &ValuedKeys) -> bool {
    let mut places: Vec<&str> = Vec::new();
    // Образец дан ключом либо не нужен (`rg --files`): все остальные слова — места.
    let mut has_pattern = false;
    let mut at = 0;
    while at < args.len() {
        let word = args[at].text.as_str();
        at += 1;
        if word == "--" {
            for place in &args[at..] {
                places.push(place.text.as_str());
            }
            break;
        }
        if let Some(key) = word.strip_prefix("--") {
            let name = match key.split_once('=') {
                Some((name, _)) => name,
                None => key,
            };
            has_pattern = has_pattern || name == "regexp" || name == "file" || name == "files";
            if name == key && valued.long.contains(&name) {
                at += 1;
            }
            continue;
        }
        match word.strip_prefix('-') {
            Some(keys) if !keys.is_empty() => {
                // Ключ со значением в связке последний: `-rne образец`, `-rneобразец`.
                if let Some(place) = keys.find(|c: char| valued.short.contains(c)) {
                    let rest = &keys[place..];
                    has_pattern = has_pattern || rest.starts_with('e') || rest.starts_with('f');
                    if rest.len() == 1 {
                        at += 1;
                    }
                }
            }
            _ => places.push(word),
        }
    }
    let first = if has_pattern { 0 } else { 1 };
    places
        .iter()
        .skip(first)
        .any(|place: &&str| place.starts_with('/'))
}

/// Начинает ли `find` с абсолютного пути. Папки стоят до условий, а в условиях бывает образец:
/// `find . -path "/src/*"`. Обратная черта в `\(` к этому месту уже заменена на прямую.
fn find_starts_outside(args: &[Word]) -> bool {
    let mut at = 0;
    while at < args.len() && is_find_option(args[at].text.as_str()) {
        // За `-D` идёт его значение.
        at += if args[at].text == "-D" { 2 } else { 1 };
    }
    while at < args.len() {
        let word = args[at].text.as_str();
        let is_condition = word.starts_with(|c: char| c == '-' || c == '(' || c == '!')
            || word == "/("
            || word == "/!";
        if is_condition {
            return false;
        }
        if word.starts_with('/') {
            return true;
        }
        at += 1;
    }
    false
}

/// Ключ `find`, который стоит до папок: `-H -L -P` и `--`, у BSD и macOS ещё `-E -X -d -s -x` и
/// `-f` (за ним сама папка), у GNU — `-O3` и `-D tree`.
fn is_find_option(word: &str) -> bool {
    let Some(keys) = word.strip_prefix('-') else {
        return false;
    };
    if let Some(level) = keys.strip_prefix('O') {
        return !level.is_empty() && level.bytes().all(|byte: u8| byte.is_ascii_digit());
    }
    keys == "-"
        || keys == "D"
        || (!keys.is_empty() && keys.chars().all(|c: char| "HLPEXdsxf".contains(c)))
}

/// Есть ли среди слов в кавычках абсолютный путь: `ls "/srv/other"`.
fn has_quoted_path(words: &[Word]) -> bool {
    let Some((util, rest)) = words.split_first() else {
        return false;
    };
    let is_search = PATTERN_FIRST.contains(&util.text.to_lowercase().as_str());
    let mut has_pattern = !is_search;
    let mut key = String::new();
    for word in rest {
        let text = word.text.as_str();
        if text.starts_with('-') {
            key = text.to_lowercase();
            continue;
        }
        if text.starts_with(',') || text.ends_with(',') {
            return false; // список PowerShell: `sls "a", "//b"`
        }
        let before = std::mem::take(&mut key);
        let is_path = word.is_quoted && text.starts_with('/');
        if before == "-path" || before == "-literalpath" {
            if is_path {
                return true;
            }
        } else if may_take_value(is_search, before.as_str()) {
            // Значение ключа либо первое слово после незнакомого ключа.
        } else if !has_pattern {
            has_pattern = true;
        } else if is_path {
            return true;
        }
    }
    false
}

/// Может ли слово после ключа `key` быть его значением: `-pattern "//TODO"`.
fn may_take_value(is_search: bool, key: &str) -> bool {
    if key.is_empty() || key.contains('=') {
        return false;
    }
    is_search || key == "-filter" || key == "-include" || key == "-exclude"
}

/// Слова звена. Незакрытая кавычка — пусто.
fn words_of(link: &str) -> Vec<Word> {
    let mut words: Vec<Word> = Vec::new();
    let mut is_inside = false;
    let mut quote: Option<char> = None;
    for c in link.chars() {
        if quote.is_none() && c.is_whitespace() {
            is_inside = false;
            continue;
        }
        let is_opening = quote.is_none() && (c == '"' || c == '\'');
        if !is_inside {
            words.push(Word {
                is_quoted: is_opening,
                text: String::new(),
            });
            is_inside = true;
        }
        if is_opening {
            quote = Some(c);
        } else if quote == Some(c) {
            quote = None;
        } else if let Some(word) = words.last_mut() {
            word.text.push(c);
        }
    }
    if quote.is_some() {
        return Vec::new();
    }
    words
}
