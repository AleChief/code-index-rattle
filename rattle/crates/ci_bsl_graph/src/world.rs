//! Вся конфигурация глазами одного вызова: чьё это имя и единственное ли оно. Строится
//! только из таблиц, поэтому после правки получается той же, что и при построении с нуля.

use crate::ballast::{METADATA_COLLECTIONS, PLATFORM_BALLAST};
use crate::factories::Repository;
use crate::facts::Facts;
use crate::meta_forms::collection_folder_pairs;
use crate::modules::{ModuleMap, common_module_name};
use crate::names::{lower, name_key};
use crate::platform_globals::platform_globals_lower;
use crate::receivers::RESULT_CALL_PREFIX;
use ci_base::form_bin::is_bsl_module;
use ci_bsl_base::{ExportedProc, MetadataModule, Name};
use std::collections::{HashMap, HashSet};

/// Файл и имя процедуры.
type Target = (usize, Name);
/// Процедура по ключу; `None` — ключ не единственный.
type Unique = HashMap<String, Option<Target>>;

pub struct World<'a> {
    pub facts: &'a Facts,
    pub modules: &'a [MetadataModule],
    pub map: ModuleMap,
    pub repository: Repository,
    /// Экспортные процедуры по имени.
    exported: Unique,
    /// Экспортные процедуры общих модулей по `модуль.имя`.
    common: Unique,
    /// Адреса процедур менеджеров по `<папка>.<объект>.<имя>` в нижнем регистре. Копии модуля
    /// дают меньший адрес.
    managers: HashMap<String, String>,
    /// Папки по имени коллекции в нижнем регистре.
    folders: HashMap<String, &'static str>,
    /// Ключи методов, которые экспортирует хоть один общий модуль или менеджер.
    common_methods: HashSet<String>,
    manager_methods: HashSet<String>,
    /// Все процедуры по имени.
    procedures: Unique,
    platform: HashSet<String>,
    /// Имена функций платформы, которые определены и в конфигурации.
    redefined: NameSet,
    /// Экспортные методы конфигурации, названные как методы платформы.
    kept: NameSet,
    ballast: NameSet,
    collections: NameSet,
    /// Имена общих модулей по путям `…CommonModules/<Имя>/…/Module.bsl`.
    names: NameSet,
}

/// Имена платформы или общих модулей. В модулях 1С регистр имени не значим; в коде на других
/// языках того же репозитория `add` и `Add` — разные имена.
#[derive(Default)]
struct NameSet {
    exact: HashSet<String>,
    folded: HashSet<String>,
}

impl NameSet {
    fn of(names: &[&str]) -> NameSet {
        let mut set = NameSet::default();
        for name in names {
            set.insert(name);
        }
        set
    }

    fn insert(&mut self, name: &str) {
        self.folded.insert(lower(name));
        self.exact.insert(name.to_string());
    }

    /// Есть ли здесь имя из вызова; `is_bsl` — вызов записан в модуле 1С.
    fn has(&self, name: &str, is_bsl: bool) -> bool {
        if is_bsl {
            self.folded.contains(lower(name).as_str())
        } else {
            self.exact.contains(name)
        }
    }
}

fn add_unique(map: &mut Unique, key: String, target: Target) {
    let value = if map.contains_key(key.as_str()) {
        None
    } else {
        Some(target)
    };
    map.insert(key, value);
}

/// Имя общего модуля в имени переменной `Модуль<Имя>`. `low` — в нижнем регистре.
pub fn after_module(low: &str) -> Option<&str> {
    match low.strip_prefix("модуль") {
        Some(rest) => Some(rest),
        None => low.strip_prefix("module"),
    }
}

impl<'a> World<'a> {
    pub fn new(facts: &'a Facts, modules: &'a [MetadataModule]) -> World<'a> {
        let mut world = World {
            facts,
            modules,
            map: ModuleMap::new(modules),
            repository: Repository::new(&facts.files),
            exported: HashMap::new(),
            common: HashMap::new(),
            managers: HashMap::new(),
            folders: HashMap::new(),
            common_methods: HashSet::new(),
            manager_methods: HashSet::new(),
            procedures: HashMap::new(),
            platform: platform_globals_lower(),
            redefined: NameSet::default(),
            kept: NameSet::default(),
            ballast: NameSet::of(PLATFORM_BALLAST),
            collections: NameSet::of(METADATA_COLLECTIONS),
            names: NameSet::default(),
        };
        for (collection, folder) in collection_folder_pairs() {
            world.folders.insert(lower(collection), folder);
        }
        let mut file = 0;
        while file < facts.files.len() {
            if let Some(name) = common_module_name(facts.files[file].path.as_str()) {
                world.names.insert(name.as_str());
            }
            for export in facts.exports_of(file) {
                world.add_export(file, export);
            }
            world.add_procedures(file);
            file += 1;
        }
        world
    }

    fn add_export(&mut self, file: usize, export: &ExportedProc) {
        let name = export.name.as_str();
        let low = lower(name);
        if self.ballast.folded.contains(low.as_str()) {
            self.kept.insert(name);
        }
        if let Some(owner) = &export.owner {
            if export.kind == "common" {
                let owner = lower(owner);
                let key = format!("{owner}.{low}");
                add_unique(&mut self.common, key, (file, export.name.clone()));
                self.common_methods.insert(name_key(name));
            } else if let Some(folder) = &export.folder {
                let key = format!("{}.{}.{low}", lower(folder), lower(owner));
                let address = format!("{}::{name}", export.path);
                let is_better = match self.managers.get(key.as_str()) {
                    Some(known) => address < *known,
                    None => true,
                };
                if is_better {
                    self.managers.insert(key, address);
                }
                self.manager_methods.insert(name_key(name));
            }
        }
        add_unique(&mut self.exported, low, (file, export.name.clone()));
    }

    fn add_procedures(&mut self, file: usize) {
        let facts = self.facts;
        let is_bsl = is_bsl_module(facts.files[file].path.as_str());
        for procedure in facts.procedures_of(file) {
            let name = &procedure.name;
            if name.is_empty() {
                continue;
            }
            let key = lower(name.as_str());
            if self.platform.contains(key.as_str()) {
                self.redefined.exact.insert(name.to_string());
                if is_bsl {
                    self.redefined.folded.insert(key.clone());
                }
            }
            let is_same = match self.procedures.get(key.as_str()) {
                // Ветки `#Если` дают одну процедуру дважды.
                Some(Some((other, known))) => *other == file && known == name,
                Some(None) => false,
                None => true,
            };
            let target = (file, name.clone());
            self.procedures
                .insert(key, if is_same { Some(target) } else { None });
        }
    }

    pub fn path(&self, file: usize) -> &str {
        self.facts.files[file].path.as_str()
    }

    fn address(&self, target: &Option<&Option<Target>>) -> Option<String> {
        match target {
            Some(Some((file, name))) => Some(format!("{}::{name}", self.path(*file))),
            _ => None,
        }
    }

    /// Единственная экспортная процедура с именем `low` в нижнем регистре.
    pub fn exported(&self, low: &str) -> Option<String> {
        self.address(&self.exported.get(low))
    }

    /// Единственная процедура с именем `low`. Точные правила берут только экспортные и свои.
    pub fn procedure(&self, low: &str) -> Option<String> {
        self.address(&self.procedures.get(low))
    }

    /// `Модуль.Метод` общего модуля и `Справочники.Объект.Метод` модуля менеджера.
    pub fn qualified(&self, callee: &str) -> Option<String> {
        let (first, rest) = callee.split_once('.')?;
        match rest.matches('.').count() {
            0 => {
                let key = format!("{}.{}", lower(first), lower(rest));
                self.address(&self.common.get(key.as_str()))
            }
            1 => {
                let folder = lower(self.folders.get(lower(first).as_str())?);
                self.managers
                    .get(format!("{folder}.{}", lower(rest)).as_str())
                    .cloned()
            }
            _ => None,
        }
    }

    /// Исходный метод для перехватчика модуля `path`: адрес в модуле основы.
    pub fn origin(&self, path: &str, target: &str) -> Option<String> {
        let base = self.map.base_module_path(self.modules, path)?;
        let mut found = None;
        for procedure in self.facts.procedures_in(base.as_str()) {
            if !procedure.is_override && name_key(procedure.name.as_str()) == target {
                if found.is_some() {
                    return None;
                }
                found = Some(format!("{base}::{}", procedure.name));
            }
        }
        found
    }

    pub fn is_common_method(&self, key: &str) -> bool {
        self.common_methods.contains(key)
    }

    pub fn is_manager_method(&self, key: &str) -> bool {
        self.manager_methods.contains(key)
    }

    /// Приёмник — общий модуль, коллекция метаданных или переменная `Модуль<Имя>` для
    /// существующего общего модуля.
    pub fn is_module(&self, receiver: &str) -> bool {
        let low = lower(receiver);
        if self.names.folded.contains(low.as_str())
            || self.collections.folded.contains(low.as_str())
        {
            return true;
        }
        match after_module(low.as_str()) {
            Some(rest) => self.names.folded.contains(rest),
            None => false,
        }
    }

    /// Функция платформы, которой нет в конфигурации. Определение в модуле 1С считается в
    /// любом регистре, на другом языке — только точное.
    pub fn is_platform(&self, callee: &str) -> bool {
        let low = lower(callee);
        self.platform.contains(low.as_str())
            && !self.redefined.exact.contains(callee)
            && !self.redefined.folded.contains(low.as_str())
    }

    /// Вызов без адреса, у которого цели в коде конфигурации нет: метод коллекции или
    /// объекта. `is_bsl` — вызов записан в модуле 1С.
    pub fn is_ballast(&self, callee: &str, is_bsl: bool) -> bool {
        if callee.starts_with(RESULT_CALL_PREFIX) {
            return false;
        }
        let (first, rest) = match callee.split_once('.') {
            Some(parts) => parts,
            None => return self.is_platform_method(callee, is_bsl),
        };
        if self.is_platform_method(rest, is_bsl) {
            return true;
        }
        if self.names.has(first, is_bsl) {
            return false;
        }
        rest.contains('.') || !self.collections.has(first, is_bsl)
    }

    /// Метод платформы, у которого в конфигурации нет экспортного тёзки.
    fn is_platform_method(&self, name: &str, is_bsl: bool) -> bool {
        self.ballast.has(name, is_bsl) && !self.kept.has(name, is_bsl)
    }
}
