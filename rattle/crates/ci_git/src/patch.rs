//! Вывод `git diff`: список изменённых файлов, счёт строк и сам текст.

use std::collections::{BTreeMap, BTreeSet};

use crate::clock::Meter;
use crate::config::expand_home;
use crate::failure::LATE;
use crate::files::Files;
use crate::object::MODE_SUBMODULE;
use crate::oid::Oid;
use crate::pathspec::Pathspec;
use crate::rename::{MAX_SCORE, detect};
use crate::repo::Repo;
use crate::revparse::{Want, resolve};
use crate::treediff::{Change, File, Search, Status};
use crate::userdiff::Class;
use crate::wildmatch::wildmatch_until;
use crate::xdiff::{Algorithm, FunctionRule, MAX_LINES, Options, PlainRule, count, unified};

/// Больше образцов в `diff.orderFile` не бывает: каждый сравнивается с каждым путём.
const MAX_ORDER: usize = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Renames {
    /// Как решает настройка `diff.renames`.
    Configured,
    /// `--find-renames`.
    Always,
}

/// Счёт строк в выводе `--numstat`; у двоичных файлов его нет.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stat {
    pub lines: Option<(usize, usize)>,
}

/// Настройки сравнения одного репозитория.
pub struct Differ {
    files: Files,
    options: Options,
    noprefix: bool,
    abbrev: Option<usize>,
    /// `None` — не искать; истина — искать и копии.
    renames: Option<bool>,
    limit: u64,
    /// Образцы из `diff.orderFile`.
    order: Vec<Vec<u8>>,
    /// Подмодули, изменения которых не показываются.
    ignored: BTreeSet<Vec<u8>>,
    ignore_all: bool,
}

/// Длина сокращённых имён из `core.abbrev`; `None` — выбирать по числу объектов.
pub fn abbrev_length(repo: &Repo) -> Option<usize> {
    let value = repo.config.get("core.abbrev")?;
    if value.eq_ignore_ascii_case("auto") {
        return None;
    }
    match repo.config.number("core.abbrev") {
        Some(length) if length >= 4 => Some((length as u64).min(40) as usize),
        Some(_) => None,
        None => match repo.config.flag("core.abbrev") {
            Some(false) => Some(40),
            _ => None,
        },
    }
}

impl Differ {
    pub fn new(repo: &mut Repo) -> Result<Differ, String> {
        let config = &repo.config;
        let natural = |key: &str, default: usize| match config.number(key) {
            Some(value) if value >= 0 => (value as u64).min(i32::MAX as u64) as usize,
            _ => default,
        };
        let options = Options {
            algorithm: config
                .get("diff.algorithm")
                .and_then(Algorithm::from_name)
                .unwrap_or(Algorithm::Myers),
            indent: config.flag("diff.indentheuristic") != Some(false),
            context: natural("diff.context", 3),
            between: natural("diff.interhunkcontext", 0),
            bare_blank: config.flag("diff.suppressblankempty") == Some(true),
            clock: repo.clock,
        };
        let renames = match config.get("diff.renames") {
            Some(value) if matches!(value.to_ascii_lowercase().as_str(), "copies" | "copy") => {
                Some(true)
            }
            _ if config.flag("diff.renames") == Some(false) => None,
            _ => Some(false),
        };
        let limit = match config.number("diff.renamelimit") {
            Some(limit) if limit >= 0 => limit as u64,
            _ => 1000,
        };
        let noprefix = config.flag("diff.noprefix") == Some(true);
        let ignore_all = config.get("diff.ignoresubmodules") == Some("all");
        let order = order_file(repo)?;
        let mut differ = Differ {
            files: Files::new(repo)?,
            options,
            noprefix,
            abbrev: abbrev_length(repo),
            renames,
            limit,
            order,
            ignored: BTreeSet::new(),
            ignore_all,
        };
        differ.read_submodules(repo);
        Ok(differ)
    }

    /// Подмодули с `ignore = all`: в настройках или в `.gitmodules`.
    fn read_submodules(&mut self, repo: &mut Repo) {
        let top = match &repo.work_tree {
            Some(top) => format!("{top}/.gitmodules"),
            None => return,
        };
        let mut raw = crate::config::read_small(&top);
        for name in [":.gitmodules", "HEAD:.gitmodules"] {
            if raw.is_none() {
                if let Ok(oid) = resolve(repo, name, Want::Blob) {
                    raw = repo.odb.read(&oid).ok().map(|object| object.data.to_vec());
                }
            }
        }
        let entries = match raw.map(|raw: Vec<u8>| crate::config::parse(&raw)) {
            Some(Ok(entries)) => entries,
            _ => return,
        };
        // Настройки репозитория сильнее `.gitmodules`, последнее значение — прежних.
        let mut ignore: BTreeMap<&str, bool> = BTreeMap::new();
        for list in [&entries, &repo.config.entries] {
            for (key, value) in list.iter() {
                if let Some(name) = submodule(key, ".ignore") {
                    ignore.insert(name, value.as_deref() == Some("all"));
                }
            }
        }
        for (key, value) in entries.iter() {
            if let (Some(name), Some(path)) = (submodule(key, ".path"), value) {
                if ignore.get(name) == Some(&true) {
                    self.ignored.insert(path.clone().into_bytes());
                }
            }
        }
    }

    fn is_ignored(&self, change: &Change) -> bool {
        let link = |file: &Option<File>| match file {
            Some(file) => file.mode == MODE_SUBMODULE,
            None => true,
        };
        link(&change.old)
            && link(&change.new)
            && (self.ignore_all || self.ignored.contains(change.path.as_slice()))
    }

    /// Изменённые файлы между деревьями. `prefix` — показывать только эту папку
    /// (с косой чертой на конце), как с `--relative`.
    pub fn changes(
        &mut self,
        repo: &mut Repo,
        old: &Oid,
        new: &Oid,
        spec: &Pathspec,
        prefix: &str,
        renames: Renames,
    ) -> Result<Vec<Change>, String> {
        let attrs = if spec.needs_attrs() {
            Some(&mut self.files.attrs)
        } else {
            None
        };
        let mut found = Search {
            spec,
            attrs,
            quick: false,
            meter: Meter::new(repo.clock),
        }
        .run(repo, Some(old), Some(new))?;
        found.retain(|change: &Change| change.path.starts_with(prefix.as_bytes()));
        if self.ignore_all || !self.ignored.is_empty() {
            found.retain(|change: &Change| !self.is_ignored(change));
        }
        let copies = match renames {
            Renames::Always => Some(false),
            Renames::Configured => self.renames,
        };
        self.files.forget_opened();
        if let Some(copies) = copies {
            found = detect(repo, found, copies, self.limit, &mut self.files)?;
        }
        if !self.order.is_empty() {
            let mut meter = Meter::new(repo.clock);
            let mut keyed: Vec<(usize, Change)> = Vec::with_capacity(found.len());
            for change in found.into_iter() {
                keyed.push((place(&self.order, &change.path, &mut meter), change));
            }
            keyed.sort_by_key(|entry: &(usize, Change)| entry.0);
            found = keyed
                .into_iter()
                .map(|entry: (usize, Change)| entry.1)
                .collect();
        }
        Ok(found)
    }

    /// Менялись ли отобранные файлы. Если отобранный файл добавлен, а похож на другой,
    /// дальше отбирается тот: так `git log --follow` переходит через переименования.
    pub fn follow(
        &mut self,
        repo: &mut Repo,
        old: Option<&Oid>,
        new: &Oid,
        spec: &mut Pathspec,
    ) -> Result<bool, String> {
        let mut search = Search {
            spec,
            attrs: None,
            quick: false,
            meter: Meter::new(repo.clock),
        };
        let mut found = search.run(repo, old, Some(new))?;
        found.retain(|change: &Change| !self.is_ignored(change));
        let is_added = found.iter().any(|change: &Change| change.old.is_none());
        if let (Some(old), true) = (old, is_added) {
            if let Some(source) = self.origin(repo, old, new, &spec.items[0].text)? {
                *spec = Pathspec::literal(vec![source]);
            }
        }
        Ok(!found.is_empty())
    }

    /// Откуда взялся добавленный файл. Источником может быть и неизменённый.
    fn origin(
        &mut self,
        repo: &mut Repo,
        old: &Oid,
        new: &Oid,
        path: &[u8],
    ) -> Result<Option<Vec<u8>>, String> {
        let spec = Pathspec::default();
        let mut search = Search {
            spec: &spec,
            attrs: None,
            quick: false,
            meter: Meter::new(repo.clock),
        };
        let changed = search.run(repo, Some(old), Some(new))?;
        let is_target = |change: &Change| change.old.is_none() && change.path.as_slice() == path;
        let target = match changed.iter().position(is_target) {
            Some(index) => changed[index].clone(),
            None => return Ok(None),
        };
        let mut after = BTreeMap::new();
        for change in changed.into_iter() {
            after.insert(change.path, change.new);
        }
        // Обход старого дерева как добавленного перечисляет все его файлы.
        let mut pairs = search.run(repo, None, Some(old))?;
        for pair in pairs.iter_mut() {
            pair.old = pair.new;
            pair.status = Status::Modified;
            if let Some(new) = after.get(&pair.path) {
                pair.new = *new;
            }
        }
        pairs.push(target);
        self.files.forget_opened();
        let found = detect(repo, pairs, true, self.limit, &mut self.files)?;
        match found.last() {
            Some(change) if change.old.is_some() => Ok(Some(change.old_path.to_vec())),
            _ => Ok(None),
        }
    }

    /// Правила сравнения меняет драйвер старого файла и для всех следующих.
    fn follow_driver(&mut self, repo: &mut Repo, change: &Change) {
        if let Some(class) = self.files.assigned(repo, &change.old_path) {
            if let Some(algorithm) = self.files.drivers.algorithm(&class) {
                self.options.algorithm = algorithm;
            }
        }
    }

    /// Счёт строк. `None` — git пропускает такой файл.
    pub fn stat(&mut self, repo: &mut Repo, change: &Change) -> Result<Option<Stat>, String> {
        if repo.clock.is_over() {
            return Err(LATE.to_string());
        }
        self.follow_driver(repo, change);
        let same = match (&change.old, &change.new) {
            (Some(old), Some(new)) => old.oid == new.oid,
            _ => false,
        };
        if self
            .files
            .is_binary(repo, &change.old_path, change.old.as_ref())?
            || self
                .files
                .is_binary(repo, &change.path, change.new.as_ref())?
        {
            return Ok(Some(Stat { lines: None }));
        }
        if same {
            return Ok(Some(Stat {
                lines: Some((0, 0)),
            }));
        }
        let old = self.text(repo, change.old.as_ref())?;
        let new = self.text(repo, change.new.as_ref())?;
        check_lines(&old, &new, &change.path)?;
        let lines = count(&old, &new, &self.options);
        if lines == (0, 0) && change.status == Status::Modified {
            if let (Some(old), Some(new)) = (&change.old, &change.new) {
                if old.mode == new.mode {
                    return Ok(None);
                }
            }
        }
        Ok(Some(Stat { lines: Some(lines) }))
    }

    fn text(
        &mut self,
        repo: &mut Repo,
        file: Option<&File>,
    ) -> Result<std::rc::Rc<Vec<u8>>, String> {
        match file {
            Some(file) => self.files.text(repo, file),
            None => Ok(std::rc::Rc::new(Vec::new())),
        }
    }

    /// Текст изменений файла с заданным числом строк контекста.
    pub fn patch(
        &mut self,
        repo: &mut Repo,
        change: &Change,
        context: usize,
        prefix: &str,
    ) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        if change.status == Status::Retyped {
            let gone = Change {
                new: None,
                ..change.clone()
            };
            self.one_patch(repo, &gone, context, prefix, &mut out)?;
            let fresh = Change {
                old: None,
                ..change.clone()
            };
            self.one_patch(repo, &fresh, context, prefix, &mut out)?;
        } else {
            self.one_patch(repo, change, context, prefix, &mut out)?;
        }
        Ok(out)
    }

    fn one_patch(
        &mut self,
        repo: &mut Repo,
        change: &Change,
        context: usize,
        prefix: &str,
        out: &mut Vec<u8>,
    ) -> Result<(), String> {
        self.follow_driver(repo, change);
        let old_path = &change.old_path[prefix.len().min(change.old_path.len())..];
        let path = &change.path[prefix.len().min(change.path.len())..];
        let sides = if self.noprefix {
            ["", ""]
        } else {
            ["a/", "b/"]
        };
        let old_name = if change.old.is_some() { old_path } else { path };
        let new_name = if change.new.is_some() { path } else { old_path };
        let old_label = quoted(sides[0], old_name);
        let new_label = quoted(sides[1], new_name);
        let mut header = Vec::new();
        header.extend_from_slice(b"diff --git ");
        header.extend_from_slice(&old_label);
        header.push(b' ');
        header.extend_from_slice(&new_label);
        header.push(b'\n');
        let mut always = self.push_modes(change, &mut header);
        if matches!(change.status, Status::Renamed | Status::Copied) {
            always = true;
            let word = if change.status == Status::Renamed {
                "rename"
            } else {
                "copy"
            };
            let percent = change.score as u64 * 100 / MAX_SCORE;
            header
                .extend_from_slice(format!("similarity index {percent}%\n{word} from ").as_bytes());
            header.extend_from_slice(&quoted("", old_path));
            header.extend_from_slice(format!("\n{word} to ").as_bytes());
            header.extend_from_slice(&quoted("", path));
            header.push(b'\n');
        }
        self.push_index(repo, change, &mut header);
        let old_text = self.text(repo, change.old.as_ref());
        let new_text = self.text(repo, change.new.as_ref());
        let binary = self
            .files
            .is_binary(repo, &change.old_path, change.old.as_ref())?
            || self
                .files
                .is_binary(repo, &change.path, change.new.as_ref())?;
        let missing = b"/dev/null".to_vec();
        let old_label = if change.old.is_some() {
            old_label
        } else {
            missing.clone()
        };
        let new_label = if change.new.is_some() {
            new_label
        } else {
            missing
        };
        if binary {
            let same = match (&change.old, &change.new) {
                (Some(old), Some(new)) => old.oid == new.oid,
                (Some(file), None) | (None, Some(file)) => self.files.size(repo, file)? == 0,
                (None, None) => true,
            };
            if always || !same {
                out.extend_from_slice(&header);
            }
            if !same {
                out.extend_from_slice(b"Binary files ");
                out.extend_from_slice(&old_label);
                out.extend_from_slice(b" and ");
                out.extend_from_slice(&new_label);
                out.extend_from_slice(b" differ\n");
            }
            return Ok(());
        }
        let options = Options {
            context,
            ..self.options
        };
        let titles = self.titles(repo, change)?;
        let plain = PlainRule;
        let rule: &dyn FunctionRule = match &titles {
            Some(titles) => titles.as_ref(),
            None => &plain,
        };
        let (old_text, new_text) = (old_text?, new_text?);
        check_lines(&old_text, &new_text, &change.path)?;
        let body = unified(&old_text, &new_text, &options, rule);
        if always || !body.is_empty() {
            out.extend_from_slice(&header);
        }
        if !body.is_empty() {
            for (mark, label) in [("--- ", &old_label), ("+++ ", &new_label)] {
                out.extend_from_slice(mark.as_bytes());
                out.extend_from_slice(label);
                if label.contains(&b' ') {
                    out.push(b'\t');
                }
                out.push(b'\n');
            }
            out.extend_from_slice(&body);
        }
        Ok(())
    }

    /// Строки о режиме файла. Истина — заголовок нужен и без правок в тексте.
    fn push_modes(&self, change: &Change, header: &mut Vec<u8>) -> bool {
        let text = match (&change.old, &change.new) {
            (None, Some(new)) => format!("new file mode {:06o}\n", new.mode),
            (Some(old), None) => format!("deleted file mode {:06o}\n", old.mode),
            (Some(old), Some(new)) if old.mode != new.mode => {
                format!("old mode {:06o}\nnew mode {:06o}\n", old.mode, new.mode)
            }
            _ => return false,
        };
        header.extend_from_slice(text.as_bytes());
        true
    }

    fn push_index(&self, repo: &mut Repo, change: &Change, header: &mut Vec<u8>) {
        let zero = Oid::zero();
        let old = change.old.map_or(zero, |file: File| file.oid);
        let new = change.new.map_or(zero, |file: File| file.oid);
        if old == new {
            return;
        }
        let mut line = format!(
            "index {}..{}",
            repo.odb.abbreviate(&old, self.abbrev),
            repo.odb.abbreviate(&new, self.abbrev)
        );
        if let (Some(old), Some(new)) = (&change.old, &change.new) {
            if old.mode == new.mode {
                line.push_str(&format!(" {:06o}", old.mode));
            }
        }
        line.push('\n');
        header.extend_from_slice(line.as_bytes());
    }

    /// Правила заголовков: сначала вид старого файла, затем нового.
    fn titles(
        &mut self,
        repo: &mut Repo,
        change: &Change,
    ) -> Result<Option<std::rc::Rc<crate::userdiff::Titles>>, String> {
        let old: Class = self
            .files
            .class(repo, &change.old_path, change.old.as_ref());
        if let Some(titles) = self.files.drivers.titles(&old)? {
            return Ok(Some(titles));
        }
        let new: Class = self.files.class(repo, &change.path, change.new.as_ref());
        self.files.drivers.titles(&new)
    }
}

/// Имя подмодуля из ключа `submodule.ИМЯ.ignore` или `submodule.ИМЯ.path`.
fn submodule<'a>(key: &'a str, end: &str) -> Option<&'a str> {
    key.strip_prefix("submodule.")?.strip_suffix(end)
}

/// Не слишком ли много строк: память сравнения зависит от них, а не от размера файла.
fn check_lines(old: &[u8], new: &[u8], path: &[u8]) -> Result<(), String> {
    if old.len() + new.len() <= MAX_LINES {
        return Ok(());
    }
    let mut lines = 0;
    for text in [old, new] {
        lines += text.iter().filter(|byte| **byte == b'\n').count();
    }
    if lines > MAX_LINES {
        return Err(format!(
            "fatal: в файле {} больше {MAX_LINES} строк: он слишком велик для сравнения",
            String::from_utf8_lossy(path)
        ));
    }
    Ok(())
}

fn order_file(repo: &Repo) -> Result<Vec<Vec<u8>>, String> {
    let path = match repo.config.get("diff.orderfile") {
        Some(path) if !path.is_empty() => expand_home(path, &repo.home),
        _ => return Ok(Vec::new()),
    };
    let path = match &repo.work_tree {
        Some(top) if !path.starts_with('/') => format!("{top}/{path}"),
        _ => path,
    };
    let mut out = Vec::new();
    for line in crate::config::read_small(&path)
        .unwrap_or_default()
        .split(|byte| *byte == b'\n')
    {
        if !line.is_empty() && line[0] != b'#' {
            if out.len() == MAX_ORDER {
                return Err(format!(
                    "fatal: в файле {path} из diff.orderFile больше {MAX_ORDER} образцов"
                ));
            }
            out.push(line.to_vec());
        }
    }
    Ok(out)
}

/// Номер первого образца, под который подходит путь или одна из его папок.
fn place(order: &[Vec<u8>], path: &[u8], meter: &mut Meter) -> usize {
    for (index, pattern) in order.iter().enumerate() {
        let mut part = path;
        if meter.spend(1) {
            break;
        }
        loop {
            if wildmatch_until(pattern, part, 0, meter) {
                return index;
            }
            match part.iter().rposition(|byte| *byte == b'/') {
                Some(at) => part = &part[..at],
                None => break,
            }
        }
    }
    order.len()
}

/// Имя файла, как его печатает git с `core.quotePath=false`.
pub fn quoted(prefix: &str, path: &[u8]) -> Vec<u8> {
    let special = |byte: u8| byte < 0x20 || byte == 0x7f || byte == b'"' || byte == b'\\';
    let mut out = prefix.as_bytes().to_vec();
    if !path.iter().any(|byte| special(*byte)) {
        out.extend_from_slice(path);
        return out;
    }
    out.insert(0, b'"');
    for byte in path.iter() {
        let named = match *byte {
            7 => b'a',
            8 => b'b',
            b'\t' => b't',
            b'\n' => b'n',
            11 => b'v',
            12 => b'f',
            b'\r' => b'r',
            b'"' => b'"',
            b'\\' => b'\\',
            _ => 0,
        };
        if named != 0 {
            out.push(b'\\');
            out.push(named);
        } else if special(*byte) {
            out.extend_from_slice(format!("\\{:03o}", byte).as_bytes());
        } else {
            out.push(*byte);
        }
    }
    out.push(b'"');
    out
}
