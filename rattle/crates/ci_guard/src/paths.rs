//! Пути: регистр, диски MSYS, свёртка `.` и `..`, принадлежность индексированному каталогу.

/// Различает ли файловая система регистр в путях: Windows и macOS (по умолчанию) — нет,
/// Linux — да. На Linux `README.md` и `readme.md`, `repo` и `Repo` — разные файлы и каталоги.
pub const PATHS_CASE_INSENSITIVE: bool = cfg!(any(windows, target_os = "macos"));

pub fn fold_path_with(path: &str, case_insensitive: bool) -> String {
    if case_insensitive {
        path.to_lowercase()
    } else {
        path.to_string()
    }
}

/// Путь в виде для сравнения по правилу системы. Имена команд и расширения сюда
/// не относятся: они сравниваются без учёта регистра всегда.
pub fn fold_path(path: &str) -> String {
    fold_path_with(path, PATHS_CASE_INSENSITIVE)
}

pub fn norm_prefix(path: &str) -> String {
    fold_path(path.replace('\\', "/").trim_end_matches('/'))
}

/// Путь команды или параметра, приведённый к `/` и дискам `c:/`.
pub fn unify(path: &str) -> String {
    normalize_msys_drives(path.replace('\\', "/").as_str())
}

/// Преобразует диски MSYS/Git-Bash `/c/...` в `c:/...`, иначе такие пути не совпадали бы
/// с индексированными. Только на границе пути: в начале или после не-алфанумерика.
pub fn normalize_msys_drives(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut start = 0;
    let mut at = 0;
    while at < bytes.len() {
        let is_drive = bytes[at] == b'/'
            && (at == 0 || !bytes[at - 1].is_ascii_alphanumeric())
            && at + 2 < bytes.len()
            && bytes[at + 1].is_ascii_alphabetic()
            && bytes[at + 2] == b'/';
        if is_drive {
            out.push_str(&text[start..at]);
            out.push(bytes[at + 1] as char);
            out.push_str(":/");
            at += 3;
            start = at;
        } else {
            at += 1;
        }
    }
    out.push_str(&text[start..]);
    out
}

/// Выбрасывает `.` и пустые части, `..` снимает предыдущую, но не поднимается выше корня
/// (`c:` или ведущего `/`). Хвостового `/` в ответе нет.
pub fn normalize_dir(path: &str) -> String {
    let bytes = path.as_bytes();
    let has_drive = bytes.len() >= 2 && bytes[1] == b':';
    let (root, rest) = if let Some(rest) = path.strip_prefix('/') {
        ("/", rest)
    } else if has_drive {
        (&path[..2], path[2..].trim_start_matches('/'))
    } else {
        ("", path)
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in rest.split('/') {
        if part == ".." {
            parts.pop();
        } else if !part.is_empty() && part != "." {
            parts.push(part);
        }
    }
    let joined = parts.join("/");
    if root.is_empty() {
        joined
    } else if joined.is_empty() {
        root.to_string()
    } else if root == "/" {
        format!("/{joined}")
    } else {
        format!("{root}/{joined}")
    }
}

/// Путь от корня диска, а не от текущего каталога.
pub fn is_absolute(path: &str) -> bool {
    path.contains(":/") || path.starts_with('/')
}

/// `path` от каталога `base`; `base` пишется с `/` на конце или без.
pub fn join(base: &str, path: &str) -> String {
    let base = base.replace('\\', "/");
    format!("{}/{path}", base.trim_end_matches('/'))
}

/// Индексированный каталог: путь по правилу `norm_prefix` и имя в code-index.
#[derive(Debug, Clone, PartialEq)]
pub struct Root {
    pub path: String,
    pub alias: String,
}

/// Место внутри индексированного каталога.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    /// Номер в `Roots::list`.
    pub root: usize,
    /// Путь от корня в исходном написании, разделитель `/`.
    pub rel: String,
}

#[derive(Debug, Clone, Default)]
pub struct Roots {
    /// В порядке конфига.
    pub list: Vec<Root>,
    /// Номера от длинных путей к коротким: вложенный каталог важнее внешнего.
    pub longest_first: Vec<usize>,
}

impl Roots {
    pub fn new(list: Vec<Root>) -> Roots {
        let mut longest_first: Vec<usize> = Vec::new();
        while longest_first.len() < list.len() {
            longest_first.push(longest_first.len());
        }
        longest_first.sort_by(|a, b| list[*b].path.len().cmp(&list[*a].path.len()));
        Roots {
            list,
            longest_first,
        }
    }

    pub fn find(&self, raw: &str) -> Option<Hit> {
        if raw.is_empty() {
            return None;
        }
        let path = unify(raw);
        let folded = fold_path(path.as_str());
        for &root in &self.longest_first {
            let prefix = self.list[root].path.as_str();
            let is_inside = match folded.strip_prefix(prefix) {
                Some(rest) => rest.is_empty() || rest.starts_with('/'),
                None => false,
            };
            if is_inside {
                // Свёртка регистра могла сместить границу, поэтому `get`.
                let rel = path.get(prefix.len()..).unwrap_or("");
                return Some(Hit {
                    root,
                    rel: rel.trim_start_matches('/').to_string(),
                });
            }
        }
        None
    }
}
