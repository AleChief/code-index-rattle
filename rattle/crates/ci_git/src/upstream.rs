//! Ветка, за которой следит местная: `@{upstream}` и `@{push}`.

use crate::repo::Repo;

struct Mapping {
    source: String,
    target: Option<String>,
    negative: bool,
}

/// Раздел `remote.NAME.fetch` или `push`.
fn mappings(repo: &Repo, key: &str) -> Vec<Mapping> {
    let mut out = Vec::new();
    for text in repo.config.all(key).iter() {
        let mut body = text.as_str();
        let negative = body.starts_with('^');
        if negative || body.starts_with('+') {
            body = &body[1..];
        }
        let (source, target) = match body.rfind(':') {
            Some(at) => (&body[..at], Some(body[at + 1..].to_string())),
            None => (body, None),
        };
        let source = if source == "@" { "HEAD" } else { source };
        out.push(Mapping {
            source: source.to_string(),
            target,
            negative,
        });
    }
    out
}

/// Подставить имя в шаблон со звёздочкой.
fn map_name(pattern: &str, name: &str, target: &str) -> Option<String> {
    let (head, tail) = pattern.split_once('*')?;
    if name.len() < head.len() + tail.len() || !name.starts_with(head) || !name.ends_with(tail) {
        return None;
    }
    let middle = &name[head.len()..name.len() - tail.len()];
    let (left, right) = target.split_once('*')?;
    Some(format!("{left}{middle}{right}"))
}

fn apply(mappings: &[Mapping], name: &str) -> Option<String> {
    for mapping in mappings.iter() {
        if mapping.negative
            && (mapping.source == name || map_name(&mapping.source, name, "*").is_some())
        {
            return None;
        }
    }
    for mapping in mappings.iter() {
        let target = match &mapping.target {
            Some(target) if !mapping.negative => target,
            _ => continue,
        };
        if mapping.source.contains('*') {
            if let Some(found) = map_name(&mapping.source, name, target) {
                return Some(found);
            }
        } else if mapping.source == name {
            return Some(target.clone());
        }
    }
    None
}

/// Имя ветки: пустое и `HEAD` означают текущую.
fn branch_name(repo: &mut Repo, name: &str) -> Option<String> {
    if name.is_empty() || name == "HEAD" {
        let full = repo.refs.head_branch()?;
        return full
            .strip_prefix("refs/heads/")
            .map(|short: &str| short.to_string());
    }
    Some(name.to_string())
}

/// Полное имя ссылки, за которой следит ветка.
pub fn upstream(repo: &mut Repo, name: &str) -> Option<String> {
    let branch = branch_name(repo, name)?;
    let remote = repo
        .config
        .get(&format!("branch.{branch}.remote"))?
        .to_string();
    let merge = repo
        .config
        .all(&format!("branch.{branch}.merge"))
        .first()?
        .clone();
    let fetch = mappings(repo, &format!("remote.{remote}.fetch"));
    if let Some(found) = apply(&fetch, &merge) {
        return Some(found);
    }
    if remote != "." {
        return None;
    }
    Some(merge)
}

/// Полное имя ссылки, в которую ветка отправилась бы командой push.
pub fn push(repo: &mut Repo, name: &str) -> Option<String> {
    let branch = branch_name(repo, name)?;
    let full = format!("refs/heads/{branch}");
    let remote = push_remote(repo, &branch);
    let fetch = mappings(repo, &format!("remote.{remote}.fetch"));
    let rules = mappings(repo, &format!("remote.{remote}.push"));
    if !rules.is_empty() {
        let target = apply(&rules, &full)?;
        return apply(&fetch, &target);
    }
    if repo.config.flag(&format!("remote.{remote}.mirror")) == Some(true) {
        return apply(&fetch, &full);
    }
    let mode = match repo.config.get("push.default") {
        Some(mode) => mode.to_string(),
        None => "simple".to_string(),
    };
    match mode.as_str() {
        "nothing" => None,
        "matching" | "current" => apply(&fetch, &full),
        "upstream" | "tracking" => upstream(repo, &branch),
        _ => {
            let up = upstream(repo, &branch)?;
            let current = apply(&fetch, &full)?;
            if up == current { Some(up) } else { None }
        }
    }
}

fn push_remote(repo: &Repo, branch: &str) -> String {
    for key in [
        format!("branch.{branch}.pushremote"),
        "remote.pushdefault".to_string(),
        format!("branch.{branch}.remote"),
    ] {
        if let Some(name) = repo.config.get(&key) {
            return name.to_string();
        }
    }
    let mut only: Option<&str> = None;
    for (key, _) in repo.config.entries.iter() {
        if let Some(rest) = key.strip_prefix("remote.") {
            if let Some(at) = rest.rfind('.') {
                let name = &rest[..at];
                if matches!(only, Some(known) if known != name) {
                    return "origin".to_string();
                }
                only = Some(name);
            }
        }
    }
    only.unwrap_or("origin").to_string()
}
