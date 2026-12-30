//! `git_changed_files` и `git_changes_by_object`: что изменилось между снимками.

use std::collections::BTreeMap;

use ci_json::Json;
use ci_match::Glob;
use ci_tools::page::{PageInfo, slice};

use crate::GitRepo;
use crate::answer::{Fields, finish, number, pinned_range, put};
use crate::args::Args;
use crate::failure::GitError;
use crate::object::MODE_SUBMODULE;
use crate::oid::Oid;
use crate::patch::{Differ, Renames};
use crate::pathspec::Pathspec;
use crate::place::{Place, Revision};
use crate::revparse::tree_of;
use crate::treediff::Change;

/// Изменённый файл. Пути — от корня индекса.
#[derive(Debug, Clone)]
pub struct ChangedFile {
    /// Новый путь; у удалённого файла — старый.
    pub path: String,
    /// Прежний путь переименованного файла.
    pub old_path: Option<String>,
    /// Буква git; смена типа (`T`) считается правкой.
    pub status: char,
    pub insertions: usize,
    pub deletions: usize,
    pub binary: bool,
    /// Почему содержимое файла не прочитать.
    pub obstacle: Option<&'static str>,
}

/// У подмодуля содержимого в этом репозитории нет, а имя не в UTF-8 в ответе искажается, и по нему файл уже не найти.
fn obstacle(change: &Change) -> Option<&'static str> {
    for file in [&change.old, &change.new] {
        if let Some(file) = file {
            if file.mode == MODE_SUBMODULE {
                return Some("подмодуль");
            }
        }
    }
    for path in [&change.old_path, &change.path] {
        if std::str::from_utf8(path.as_slice()).is_err() {
            return Some("имя файла не в UTF-8");
        }
    }
    None
}

impl ChangedFile {
    fn to_json(&self) -> Json {
        let mut out: Fields = Vec::new();
        put(&mut out, "path", Json::text(self.path.as_str()));
        if let Some(old_path) = &self.old_path {
            put(&mut out, "old_path", Json::text(old_path.as_str()));
        }
        put(&mut out, "status", Json::String(self.status.to_string()));
        put(&mut out, "insertions", number(self.insertions));
        put(&mut out, "deletions", number(self.deletions));
        put(&mut out, "binary", Json::Bool(self.binary));
        Json::Object(out)
    }
}

/// Корневое дерево коммита.
pub fn tree(place: &mut Place, commit: &Oid) -> Result<Oid, GitError> {
    match tree_of(&mut place.repo, commit) {
        Some(tree) => Ok(tree),
        None => Err(place.failed(format!("fatal: bad object {}", commit.to_hex()).as_str())),
    }
}

/// Все изменения между коммитами, по возрастанию пути.
pub fn changed_files(
    place: &mut Place,
    from: &Oid,
    to: &Oid,
) -> Result<Vec<ChangedFile>, GitError> {
    let old = tree(place, from)?;
    let new = tree(place, to)?;
    let mut out = match compare(place, &old, &new) {
        Ok(out) => out,
        Err(stderr) => return Err(place.failed(stderr.as_str())),
    };
    out.sort_by(|a, b| {
        a.path
            .cmp(&b.path)
            .then_with(|| a.old_path.cmp(&b.old_path))
    });
    Ok(out)
}

fn compare(place: &mut Place, old: &Oid, new: &Oid) -> Result<Vec<ChangedFile>, String> {
    let repo = &mut place.repo;
    let prefix = repo.prefix.clone();
    let mut differ = Differ::new(repo)?;
    let everything = Pathspec::default();
    let changes = differ.changes(
        repo,
        old,
        new,
        &everything,
        prefix.as_str(),
        Renames::Always,
    )?;
    let text = |path: &[u8]| String::from_utf8_lossy(&path[prefix.len()..]).into_owned();
    let mut out = Vec::new();
    for change in changes.iter() {
        let letter = change.status.letter();
        let is_moved = letter == 'R' || letter == 'C';
        let mut file = ChangedFile {
            path: text(change.path.as_slice()),
            old_path: if is_moved {
                Some(text(change.old_path.as_slice()))
            } else {
                None
            },
            status: if letter == 'T' { 'M' } else { letter },
            insertions: 0,
            deletions: 0,
            binary: false,
            obstacle: obstacle(change),
        };
        if let Some(stat) = differ.stat(repo, change)? {
            match stat.lines {
                Some((insertions, deletions)) => {
                    file.insertions = insertions;
                    file.deletions = deletions;
                }
                None => file.binary = true,
            }
        }
        out.push(file);
    }
    Ok(out)
}

fn sums(files: &[ChangedFile]) -> (usize, usize) {
    let mut insertions = 0;
    let mut deletions = 0;
    for file in files {
        insertions += file.insertions;
        deletions += file.deletions;
    }
    (insertions, deletions)
}

/// Начало ответа, общее для инструментов с диапазоном.
pub fn head(place: &Place, from: &Revision, to: &Revision) -> Fields {
    let mut out: Fields = Vec::new();
    put(&mut out, "repo", Json::text(place.alias.as_str()));
    put(&mut out, "from", from.to_json());
    put(&mut out, "to", to.to_json());
    out
}

/// Образец путей; без него подходит всё.
pub fn path_filter(place: &Place, pattern: Option<&str>) -> Result<Option<Glob>, GitError> {
    match pattern {
        Some(pattern) => match Glob::new(pattern) {
            Ok(glob) => Ok(Some(glob)),
            Err(error) => Err(place.error(format!("некорректный path_glob: {error}").as_str())),
        },
        None => Ok(None),
    }
}

pub fn git_changed_files(place: &mut Place, args: &Args) -> Result<String, GitError> {
    let limit = place.positive(args.count("limit"), 200, "limit")?;
    let (from, to) = place.range(args.text("from"), args.text("to"), args.text("tz"))?;
    let is_empty = from.hash == to.hash;
    let mut files = Vec::new();
    if !is_empty {
        files = changed_files(place, &from.hash, &to.hash)?;
        if let Some(glob) = path_filter(place, args.text("path_glob"))? {
            let passed: Vec<bool> = files
                .iter()
                .map(|file| glob.is_match(file.path.as_str()))
                .collect();
            files = ci_tools::keep_passed(files, &passed);
        }
    }
    let (insertions, deletions) = sums(&files);
    let changed = files.len();
    let page = slice(&mut files, args.count("offset").unwrap_or(0), limit);
    let mut shown = Vec::new();
    for file in files.iter() {
        shown.push(file.to_json());
    }
    let mut out = head(place, &from, &to);
    put(&mut out, "empty_range", Json::Bool(is_empty));
    put(&mut out, "shown", number(shown.len()));
    put(&mut out, "files", Json::Array(shown));
    put(&mut out, "files_changed", number(changed));
    put(&mut out, "insertions", number(insertions));
    put(&mut out, "deletions", number(deletions));
    put(&mut out, "limit", number(limit));
    put(&mut out, "truncated", Json::Bool(page.has_more));
    page.put_pinned(&mut out, pinned_range(&from, &to));
    if page.has_more {
        let hint = "список обрезан по limit: увеличьте limit или сузьте path_glob/диапазон";
        put(&mut out, "hint", Json::text(hint));
    }
    Ok(finish(out))
}

/// Категории выгрузки 1С: папка → тип метаданных. Остальные типа не имеют.
const CATEGORIES: [(&str, &str); 30] = [
    ("AccumulationRegisters", "AccumulationRegister"),
    ("AccountingRegisters", "AccountingRegister"),
    ("BusinessProcesses", "BusinessProcess"),
    ("CalculationRegisters", "CalculationRegister"),
    ("Catalogs", "Catalog"),
    ("ChartsOfAccounts", "ChartOfAccounts"),
    ("ChartsOfCalculationTypes", "ChartOfCalculationTypes"),
    ("ChartsOfCharacteristicTypes", "ChartOfCharacteristicTypes"),
    ("CommandGroups", "CommandGroup"),
    ("CommonAttributes", "CommonAttribute"),
    ("CommonCommands", "CommonCommand"),
    ("CommonForms", "CommonForm"),
    ("CommonModules", "CommonModule"),
    ("CommonPictures", "CommonPicture"),
    ("CommonTemplates", "CommonTemplate"),
    ("Constants", "Constant"),
    ("DataProcessors", "DataProcessor"),
    ("DefinedTypes", "DefinedType"),
    ("DocumentJournals", "DocumentJournal"),
    ("Documents", "Document"),
    ("Enums", "Enum"),
    ("EventSubscriptions", "EventSubscription"),
    ("ExchangePlans", "ExchangePlan"),
    ("FilterCriteria", "FilterCriterion"),
    ("FunctionalOptions", "FunctionalOption"),
    ("HTTPServices", "HTTPService"),
    ("InformationRegisters", "InformationRegister"),
    ("Reports", "Report"),
    ("Roles", "Role"),
    ("ScheduledJobs", "ScheduledJob"),
];

/// Больше путей на один объект в ответ не идёт.
const PATHS_PER_OBJECT: usize = 50;

fn meta_type(category: &str) -> Option<String> {
    for (folder, kind) in CATEGORIES.iter() {
        if *folder == category {
            return Some(kind.to_string());
        }
    }
    None
}

/// Объект по раскладке папок. `None` — путь к объекту не отнести.
fn object_of_layout(path: &str) -> Option<(String, Option<String>)> {
    let normalized = path.replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for part in normalized.split('/') {
        if !part.is_empty() {
            parts.push(part);
        }
    }
    if parts.len() < 3 {
        return None;
    }
    match parts[0] {
        "extensions" => Some((parts[1].to_string(), Some("Extension".to_string()))),
        "External" => Some((parts[1].to_string(), None)),
        "base" => Some((parts[2].to_string(), Some(meta_type(parts[1])?))),
        _ => None,
    }
}

/// Счётчики группы файлов.
fn counts(files: &[ChangedFile]) -> Fields {
    let (insertions, deletions) = sums(files);
    let mut out: Fields = Vec::new();
    put(&mut out, "files_changed", number(files.len()));
    put(&mut out, "insertions", number(insertions));
    put(&mut out, "deletions", number(deletions));
    out
}

type ObjectKey = (String, Option<String>);

/// Раскладывает файлы по объектам; второе — файлы без объекта.
fn group(
    target: &GitRepo,
    files: Vec<ChangedFile>,
) -> (BTreeMap<ObjectKey, Vec<ChangedFile>>, Vec<ChangedFile>) {
    let mut owners: BTreeMap<&str, &str> = BTreeMap::new();
    for module in target.modules {
        // Внешних отчётов и обработок здесь нет: у них в таблице только модули, и форма с
        // описанием оказались бы в другой группе. Их файлы собирает папка в `External/`.
        let is_external = module.object_name.starts_with("ExternalReports.")
            || module.object_name.starts_with("ExternalDataProcessors.");
        if let Some(path) = module.code_path.as_ref().filter(|_| !is_external) {
            owners.insert(path.as_str(), module.object_name.as_str());
        }
    }
    let mut objects: BTreeMap<ObjectKey, Vec<ChangedFile>> = BTreeMap::new();
    let mut rest = Vec::new();
    for file in files {
        let found = match owners.get(file.path.as_str()) {
            Some(name) => {
                let category = name.split('.').next().unwrap_or("");
                Some((name.to_string(), meta_type(category)))
            }
            None => object_of_layout(file.path.as_str()),
        };
        match found {
            Some(key) => objects.entry(key).or_default().push(file),
            None => rest.push(file),
        }
    }
    (objects, rest)
}

pub fn git_changes_by_object(
    target: &GitRepo,
    place: &mut Place,
    args: &Args,
) -> Result<String, GitError> {
    let limit = place.positive(args.count("limit"), 100, "limit")?;
    let include_files = args.flag("include_files");
    let (from, to) = place.range(args.text("from"), args.text("to"), args.text("tz"))?;
    let is_empty = from.hash == to.hash;
    let mut files = Vec::new();
    if !is_empty {
        files = changed_files(place, &from.hash, &to.hash)?;
    }
    let mut totals = counts(&files);
    let (groups, ungrouped) = group(target, files);
    let total = groups.len();
    put(&mut totals, "objects_total", number(total));
    let offset = args.count("offset").unwrap_or(0);
    let mut is_cut_inside = false;
    let mut objects = Vec::new();
    let mut at = 0;
    for ((name, kind), files) in groups {
        at += 1;
        if at <= offset {
            continue;
        }
        if objects.len() >= limit {
            break;
        }
        let mut object = counts(&files);
        put(&mut object, "object_name", Json::String(name));
        put(
            &mut object,
            "meta_type",
            match kind {
                Some(kind) => Json::String(kind),
                None => Json::Null,
            },
        );
        if include_files {
            let is_cut = files.len() > PATHS_PER_OBJECT;
            is_cut_inside |= is_cut;
            let mut paths = Vec::new();
            for file in files.iter() {
                if paths.len() < PATHS_PER_OBJECT {
                    paths.push(Json::text(file.path.as_str()));
                }
            }
            put(&mut object, "paths", Json::Array(paths));
            put(&mut object, "paths_total", number(files.len()));
            put(&mut object, "paths_truncated", Json::Bool(is_cut));
        }
        objects.push(Json::Object(object));
    }
    let page = PageInfo::of_total(offset, objects.len(), total);
    let truncated = page.has_more || is_cut_inside;
    let mut out = head(place, &from, &to);
    put(&mut out, "empty_range", Json::Bool(is_empty));
    put(&mut out, "shown", number(objects.len()));
    put(&mut out, "objects", Json::Array(objects));
    put(&mut out, "objects_total", number(total));
    put(&mut out, "ungrouped", Json::Object(counts(&ungrouped)));
    put(&mut out, "totals", Json::Object(totals));
    put(&mut out, "limit", number(limit));
    put(&mut out, "truncated", Json::Bool(truncated));
    page.put_pinned(&mut out, pinned_range(&from, &to));
    if truncated {
        let hint = "выдача обрезана: увеличьте limit, сузьте диапазон или запросите include_files=false; \
             все пути одного объекта — git_changed_files с path_glob";
        put(&mut out, "hint", Json::text(hint));
    }
    Ok(finish(out))
}
