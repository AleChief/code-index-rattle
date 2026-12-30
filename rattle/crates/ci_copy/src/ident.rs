//! Подпись в журналах ссылок: имя, почта и время, как их выбирает git.

use ci_git::config::read_small;
use ci_git::repo::Repo;
use ci_git::revparse::now;
use ci_git::tz::Zone;
use std::os::unix::fs::MetadataExt;

/// `Имя <почта> секунды +ЧЧММ`.
pub fn committer(repo: &Repo) -> String {
    let user = user();
    let name = match chosen(repo, "GIT_COMMITTER_NAME", "committer.name", "user.name") {
        // Пустое имя git заменяет именем входа.
        Some(name) if name.is_empty() => user.login.clone(),
        Some(name) => name,
        None => user.full,
    };
    let email = match chosen(repo, "GIT_COMMITTER_EMAIL", "committer.email", "user.email") {
        Some(email) => email,
        None => match variable("EMAIL") {
            Some(email) if !email.is_empty() => email,
            _ => format!("{}@{}", user.login, host()),
        },
    };
    let time = now();
    let offset = Zone::system().offset_at(time) / 60;
    let sign = if offset < 0 { '-' } else { '+' };
    let offset = offset.abs();
    format!(
        "{} <{}> {time} {sign}{:02}{:02}",
        cleaned(name.as_str()),
        cleaned(email.as_str()),
        offset / 60,
        offset % 60
    )
}

/// Значение переменной или настройки. Пустая `first` не считается, остальные считаются.
fn chosen(repo: &Repo, name: &str, first: &str, second: &str) -> Option<String> {
    if let Some(value) = variable(name) {
        return Some(value);
    }
    match repo.config.get(first) {
        Some(value) if !value.is_empty() => Some(value.to_string()),
        _ => repo.config.get(second).map(|value: &str| value.to_string()),
    }
}

fn variable(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

struct User {
    login: String,
    full: String,
}

/// Кто запустил программу, по `/etc/passwd`.
fn user() -> User {
    let unknown = User {
        login: "unknown".to_string(),
        full: "unknown".to_string(),
    };
    let uid = match std::fs::metadata("/proc/self") {
        Ok(meta) => meta.uid().to_string(),
        Err(_) => return unknown,
    };
    let raw = match read_small("/etc/passwd") {
        Some(raw) => raw,
        None => return unknown,
    };
    for line in String::from_utf8_lossy(&raw).lines() {
        let fields: Vec<&str> = line.split(':').collect();
        if fields.len() < 5 || fields[2] != uid {
            continue;
        }
        let full = fields[4].split(',').next().unwrap_or("");
        return User {
            login: fields[0].to_string(),
            full: if full.is_empty() {
                fields[0].to_string()
            } else {
                full.to_string()
            },
        };
    }
    unknown
}

fn first_line(path: &str) -> Option<String> {
    let raw = read_small(path)?;
    let text = String::from_utf8_lossy(&raw).to_string();
    let line = text.lines().next()?.trim();
    if line.is_empty() {
        None
    } else {
        Some(line.to_string())
    }
}

/// Полное имя узла git спрашивает у DNS; здесь — только из настроек машины.
fn host() -> String {
    if let Some(name) = first_line("/etc/mailname") {
        return name;
    }
    match first_line("/proc/sys/kernel/hostname") {
        Some(name) if name.contains('.') => name,
        Some(name) => format!("{name}.(none)"),
        None => "localhost.(none)".to_string(),
    }
}

/// Без знаков, которые ломают запись: по краям — пунктуация и пробелы, внутри — `<`, `>`
/// и перевод строки.
fn cleaned(text: &str) -> String {
    let is_crud = |letter: char| {
        letter as u32 <= 32 || matches!(letter, ',' | ':' | ';' | '<' | '>' | '"' | '\\' | '\'')
    };
    let mut out = String::new();
    for letter in text.trim_matches(is_crud).chars() {
        if !matches!(letter, '\n' | '<' | '>') {
            out.push(letter);
        }
    }
    out
}
