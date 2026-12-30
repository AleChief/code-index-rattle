//! Атрибуты путей: файлы `.gitattributes`, `info/attributes` и общие.
//!
//! От них зависит, считать ли файл двоичным и как искать имя функции для hunk.

use std::collections::BTreeMap;
use std::rc::Rc;

use crate::clock::Meter;
use crate::config::{expand_home, parse_bool};
use crate::object::MODE_TREE;
use crate::odb::{Kind, unquote_c};
use crate::oid::Oid;
use crate::pathspec::{AttrWant, Item, valid_attr_name};
use crate::repo::Repo;
use crate::revparse::{Want, entry_at, resolve};
use crate::wildmatch::{CASEFOLD, PATHNAME, wildmatch_until};

const MAX_LINE: usize = 2048;
const MAX_FILE: u64 = 100 * 1024 * 1024;
/// Сколько правил и значений держать в памяти: строка в два байта занимает больше ста.
const MAX_RULES: usize = 2_000_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    True,
    False,
    Unset,
    Text(String),
}

/// Одна строка файла атрибутов.
#[derive(Clone, Debug)]
struct Rule {
    /// Имя, если строка определяет макрос; иначе действует образец.
    makro: Option<String>,
    pattern: Vec<u8>,
    /// Длина начала образца без подстановочных знаков.
    plain: usize,
    /// Образец без косой черты сравнивается только с именем файла.
    name_only: bool,
    /// Образец — `*` и дальше обычный текст.
    tail_only: bool,
    /// Образец с косой чертой на конце подходит только папкам.
    folder_only: bool,
    sets: Vec<(String, Value)>,
}

type Rules = Rc<Vec<Rule>>;

/// Откуда читаются файлы `.gitattributes`.
#[derive(Clone, Debug)]
enum Source {
    Folder(String),
    Tree(Oid),
    Nowhere,
}

/// Атрибуты репозитория. Прочитанные файлы запоминаются.
pub struct Attrs {
    /// Встроенные, системные и личные правила — по возрастанию силы.
    common: Vec<Rules>,
    /// `info/attributes` сильнее всех.
    info: Rules,
    source: Source,
    folders: BTreeMap<Vec<u8>, Rules>,
    icase: bool,
    /// Сколько ещё правил и значений поместится.
    room: usize,
    meter: Meter,
}

impl Attrs {
    pub fn new(repo: &mut Repo) -> Result<Attrs, String> {
        let mut room = MAX_RULES;
        let builtin = parse(b"[attr]binary -diff -merge -text", true, &mut room);
        let mut common = vec![Rc::new(builtin)];
        let no_system = match std::env::var("GIT_ATTR_NOSYSTEM") {
            Ok(value) => parse_bool(&value).unwrap_or(false),
            Err(_) => false,
        };
        if !no_system {
            common.push(from_file(repo, "/etc/gitattributes", &mut room));
        }
        if let Some(path) = personal(repo) {
            common.push(from_file(repo, &path, &mut room));
        }
        let path = format!("{}/info/attributes", repo.common_dir);
        let info = from_file(repo, &path, &mut room);
        let source = source(repo)?;
        let icase = repo.config.flag("core.ignorecase") == Some(true);
        Ok(Attrs {
            common,
            info,
            source,
            folders: BTreeMap::new(),
            icase,
            room,
            meter: Meter::new(repo.clock),
        })
    }

    /// Атрибуты для выкладки дерева `tree`: файлы `.gitattributes` берутся из него самого.
    pub fn of_tree(repo: &mut Repo, tree: &Oid) -> Result<Attrs, String> {
        let mut attrs = Attrs::new(repo)?;
        if !matches!(attrs.source, Source::Tree(_)) {
            attrs.source = Source::Tree(*tree);
        }
        Ok(attrs)
    }

    /// Значения атрибутов пути. Нет записи — атрибут не задан.
    pub fn values(&mut self, repo: &mut Repo, path: &[u8]) -> BTreeMap<String, Value> {
        let folder = match path.iter().rposition(|byte| *byte == b'/') {
            Some(at) => at,
            None => 0,
        };
        let mut layers: Vec<(Rules, usize)> = Vec::new();
        for rules in self.common.iter() {
            layers.push((rules.clone(), 0));
        }
        layers.push((self.folder(repo, b"", true), 0));
        for at in 1..=folder {
            if at == folder || path[at] == b'/' {
                if self.meter.spend(at) {
                    return BTreeMap::new();
                }
                layers.push((self.folder(repo, &path[..at], false), at));
            }
        }
        layers.push((self.info.clone(), 0));
        let mut macros: BTreeMap<&str, &Rule> = BTreeMap::new();
        for (rules, _) in layers.iter() {
            if self.meter.spend(rules.len()) {
                return BTreeMap::new();
            }
            for rule in rules.iter() {
                if let Some(name) = &rule.makro {
                    macros.insert(name.as_str(), rule);
                }
            }
        }
        let mut out = BTreeMap::new();
        for (rules, base) in layers.iter().rev() {
            for rule in rules.iter().rev() {
                if self.meter.spend(1) {
                    return out;
                }
                if rule.makro.is_none() && self.matches(rule, path, *base) {
                    apply(rule, &macros, &mut out);
                    self.meter.spend(rule.sets.len());
                }
            }
        }
        out
    }

    /// Выполнены ли условия `:(attr:…)`.
    pub fn satisfies(&mut self, repo: &mut Repo, item: &Item, path: &[u8]) -> bool {
        let values = self.values(repo, path);
        for (name, want) in item.attrs.iter() {
            let good = match (values.get(name), want) {
                (Some(Value::True), AttrWant::Set) => true,
                (Some(Value::False), AttrWant::Unset) => true,
                (None | Some(Value::Unset), AttrWant::Unspecified) => true,
                (Some(Value::Text(text)), AttrWant::Value(expected)) => text == expected,
                _ => false,
            };
            if !good {
                return false;
            }
        }
        true
    }

    fn folder(&mut self, repo: &mut Repo, folder: &[u8], macros: bool) -> Rules {
        if let Some(known) = self.folders.get(folder) {
            return known.clone();
        }
        let mut path = folder.to_vec();
        if !path.is_empty() {
            path.push(b'/');
        }
        path.extend_from_slice(b".gitattributes");
        let raw = match &self.source {
            Source::Folder(top) => match std::str::from_utf8(&path) {
                Ok(path) => read_file(&format!("{top}/{path}"), false),
                Err(_) => None,
            },
            Source::Tree(tree) => {
                let tree = *tree;
                read_blob(repo, &tree, &path)
            }
            Source::Nowhere => None,
        };
        let rules = Rc::new(match raw {
            Some(raw) => parse_in(repo, &raw, macros, &mut self.room),
            None => Vec::new(),
        });
        self.folders.insert(folder.to_vec(), rules.clone());
        rules
    }

    fn same(&self, left: &[u8], right: &[u8]) -> bool {
        if self.icase {
            left.eq_ignore_ascii_case(right)
        } else {
            left == right
        }
    }

    /// `base` — длина папки, в которой лежит файл с правилом.
    fn matches(&mut self, rule: &Rule, path: &[u8], base: usize) -> bool {
        if rule.folder_only {
            return false;
        }
        let flags = if self.icase { CASEFOLD } else { 0 };
        if rule.name_only {
            let start = match path.iter().rposition(|byte| *byte == b'/') {
                Some(at) => at + 1,
                None => 0,
            };
            let name = &path[start..];
            if rule.plain == rule.pattern.len() {
                return self.same(&rule.pattern, name);
            }
            if rule.tail_only {
                let tail = &rule.pattern[1..];
                return name.len() >= tail.len()
                    && self.same(tail, &name[name.len() - tail.len()..]);
            }
            return wildmatch_until(&rule.pattern, name, flags, &mut self.meter);
        }
        let name = if base == 0 {
            path
        } else {
            path.get(base + 1..).unwrap_or(&[])
        };
        let mut pattern = rule.pattern.as_slice();
        let mut plain = rule.plain;
        if pattern.first() == Some(&b'/') {
            pattern = &pattern[1..];
            plain = plain.saturating_sub(1);
        }
        if plain > name.len() || !self.same(&pattern[..plain], &name[..plain]) {
            return false;
        }
        wildmatch_until(
            &pattern[plain..],
            &name[plain..],
            flags | PATHNAME,
            &mut self.meter,
        )
    }
}

/// Записать значения правила; уже заданные сильнее. Макросы раскрываются сразу.
fn apply(rule: &Rule, macros: &BTreeMap<&str, &Rule>, out: &mut BTreeMap<String, Value>) {
    let mut stack: Vec<(&Rule, usize)> = vec![(rule, rule.sets.len())];
    while let Some((rule, left)) = stack.pop() {
        if left == 0 {
            continue;
        }
        stack.push((rule, left - 1));
        let (name, value) = &rule.sets[left - 1];
        if out.contains_key(name) {
            continue;
        }
        out.insert(name.clone(), value.clone());
        if *value == Value::True {
            if let Some(expanded) = macros.get(name.as_str()) {
                stack.push((*expanded, expanded.sets.len()));
            }
        }
    }
}

/// Файл с личными атрибутами.
fn personal(repo: &Repo) -> Option<String> {
    if let Some(path) = repo.config.get("core.attributesfile") {
        return Some(expand_home(path, &repo.home));
    }
    if let Ok(folder) = std::env::var("XDG_CONFIG_HOME") {
        if !folder.is_empty() {
            return Some(format!("{folder}/git/attributes"));
        }
    }
    if repo.home.is_empty() {
        None
    } else {
        Some(format!("{}/.config/git/attributes", repo.home))
    }
}

fn source(repo: &mut Repo) -> Result<Source, String> {
    let mut strict = false;
    let mut name = None;
    if let Ok(tree) = std::env::var("GIT_ATTR_SOURCE") {
        name = Some(tree);
        strict = true;
    } else if let Some(tree) = repo.config.get("attr.tree") {
        name = Some(tree.to_string());
    } else if repo.bare {
        name = Some("HEAD".to_string());
    }
    if let Some(name) = name {
        if let Ok(tree) = resolve(repo, &name, Want::Treeish) {
            return Ok(Source::Tree(tree));
        }
        if strict {
            return Err("fatal: bad --attr-source or GIT_ATTR_SOURCE".to_string());
        }
    }
    Ok(match &repo.work_tree {
        Some(top) => Source::Folder(top.clone()),
        None => Source::Nowhere,
    })
}

fn from_file(repo: &mut Repo, path: &str, room: &mut usize) -> Rules {
    Rc::new(match read_file(path, true) {
        Some(raw) => parse_in(repo, &raw, true, room),
        None => Vec::new(),
    })
}

/// Прочитать файл с диска. В рабочем дереве git не ходит по символической ссылке.
fn read_file(path: &str, follow: bool) -> Option<Vec<u8>> {
    let meta = if follow {
        std::fs::metadata(path)
    } else {
        std::fs::symlink_metadata(path)
    };
    match meta {
        Ok(meta) if meta.is_file() && meta.len() < MAX_FILE => {}
        _ => return None,
    }
    let raw = std::fs::read(path).ok()?;
    match raw.strip_prefix(b"\xef\xbb\xbf") {
        Some(rest) => Some(rest.to_vec()),
        None => Some(raw),
    }
}

fn read_blob(repo: &mut Repo, tree: &Oid, path: &[u8]) -> Option<Vec<u8>> {
    let (mode, oid) = entry_at(repo, tree, path)?;
    if mode == MODE_TREE {
        return None;
    }
    let object = repo.odb.read(&oid).ok()?;
    if object.kind != Kind::Blob {
        return None;
    }
    // Для git текст из репозитория — строка C.
    let end = match object.data.iter().position(|byte| *byte == 0) {
        Some(end) => end,
        None => object.data.len(),
    };
    Some(object.data[..end].to_vec())
}

/// Разобрать файл; если правил слишком много, ответа у вызова не будет.
fn parse_in(repo: &mut Repo, raw: &[u8], macros: bool, room: &mut usize) -> Vec<Rule> {
    let rules = parse(raw, macros, room);
    if *room == 0 {
        repo.trouble = Some(format!(
            "fatal: в файлах атрибутов больше {MAX_RULES} правил"
        ));
    }
    rules
}

fn parse(raw: &[u8], macros: bool, room: &mut usize) -> Vec<Rule> {
    let mut out = Vec::new();
    for line in raw.split(|byte: &u8| *byte == b'\n') {
        // Для git строка кончается на нулевом байте.
        let end = match line.iter().position(|byte| *byte == 0) {
            Some(end) => end,
            None => line.len(),
        };
        if let Some(rule) = parse_line(&line[..end], macros) {
            *room = room.saturating_sub(1 + rule.sets.len());
            if *room == 0 {
                break;
            }
            out.push(rule);
        }
    }
    out
}

fn is_blank(byte: u8) -> bool {
    byte == b' ' || byte == b'\t' || byte == b'\r' || byte == b'\n'
}

fn skip_blank(line: &[u8], from: usize) -> usize {
    let mut at = from;
    while at < line.len() && is_blank(line[at]) {
        at += 1;
    }
    at
}

fn word_end(line: &[u8], from: usize) -> usize {
    let mut at = from;
    while at < line.len() && !is_blank(line[at]) {
        at += 1;
    }
    at
}

fn parse_line(line: &[u8], macros: bool) -> Option<Rule> {
    let start = skip_blank(line, 0);
    if start >= line.len() || line[start] == b'#' || line.len() >= MAX_LINE {
        return None;
    }
    let mut end = word_end(line, start);
    let mut pattern = line[start..end].to_vec();
    if line[start] == b'"' {
        if let Some((text, after)) = quoted(line, start) {
            pattern = text;
            end = after;
        }
    }
    let mut makro = None;
    if pattern.len() > 6 && pattern.starts_with(b"[attr]") {
        if !macros {
            return None;
        }
        let from = skip_blank(&pattern, 6);
        let name = &pattern[from..word_end(&pattern, from)];
        makro = Some(attr_name(name)?);
    }
    let mut sets = Vec::new();
    let mut at = skip_blank(line, end);
    while at < line.len() {
        let end = word_end(line, at);
        sets.push(parse_set(&line[at..end])?);
        at = skip_blank(line, end);
    }
    if makro.is_some() {
        return Some(Rule {
            makro,
            pattern: Vec::new(),
            plain: 0,
            name_only: false,
            tail_only: false,
            folder_only: false,
            sets,
        });
    }
    if pattern.first() == Some(&b'!') {
        return None;
    }
    let folder_only = pattern.last() == Some(&b'/');
    if folder_only {
        pattern.pop();
    }
    let wild = |byte: u8| byte == b'*' || byte == b'?' || byte == b'[' || byte == b'\\';
    let plain = match pattern.iter().position(|byte| wild(*byte)) {
        Some(at) => at,
        None => pattern.len(),
    };
    Some(Rule {
        makro: None,
        plain,
        name_only: !pattern.contains(&b'/'),
        tail_only: pattern.first() == Some(&b'*')
            && !pattern[1..].iter().any(|byte: &u8| wild(*byte)),
        folder_only,
        pattern,
        sets,
    })
}

/// Образец в кавычках и место сразу за ним.
fn quoted(line: &[u8], start: usize) -> Option<(Vec<u8>, usize)> {
    let text = unquote_c(&line[start..])?;
    let mut at = start + 1;
    while at < line.len() && line[at] != b'"' {
        at += if line[at] == b'\\' { 2 } else { 1 };
    }
    Some((text, at + 1))
}

fn attr_name(raw: &[u8]) -> Option<String> {
    match std::str::from_utf8(raw) {
        Ok(name) if valid_attr_name(name) => Some(name.to_string()),
        _ => None,
    }
}

/// `имя`, `-имя`, `!имя` или `имя=значение`.
fn parse_set(word: &[u8]) -> Option<(String, Value)> {
    let end = match word.iter().position(|byte| *byte == b'=') {
        Some(end) => end,
        None => word.len(),
    };
    let sign = word[0];
    if sign == b'-' || sign == b'!' {
        let value = if sign == b'-' {
            Value::False
        } else {
            Value::Unset
        };
        return Some((attr_name(word.get(1..end)?)?, value));
    }
    let value = if end == word.len() {
        Value::True
    } else {
        Value::Text(String::from_utf8_lossy(&word[end + 1..]).to_string())
    };
    Some((attr_name(&word[..end])?, value))
}
