//! Какие файлы, кроме изменённых, могли получить другие адреса вызовов.
//!
//! Адрес вызова зависит от того, чьи процедуры носят имя метода и есть ли модуль с именем
//! приёмника. Поэтому достаточно файлов, где вызван метод или назван приёмник, о котором
//! что-то изменилось; лишний файл в наборе безвреден.

use crate::factories::module_key;
use crate::forms::{form_owner_object_module_candidates, unpacked_module};
use crate::graph::has_override;
use crate::module_variables::is_nested;
use crate::modules::{ModuleMap, common_module_name};
use crate::names::{lower, name_key};
use crate::world::after_module;
use ci_bsl_base::{MetadataModule, Procedure, SourceFile};
use std::collections::{BTreeMap, HashSet};

/// Файл до или после правки.
#[derive(Clone, Copy)]
pub struct State<'a> {
    pub file: &'a SourceFile,
    pub procedures: &'a [Procedure],
}

/// Что изменилось в конфигурации для вызовов из других файлов.
#[derive(Default)]
pub struct Changes {
    /// Ключи методов.
    methods: HashSet<String>,
    /// Имена общих модулей в нижнем регистре.
    modules: HashSet<String>,
    /// Файлы с другим набором процедур.
    paths: HashSet<String>,
    /// Распакованные модули обычных форм, у которых появился или исчез `Form.bin`: от него
    /// зависит, что в модуле значит `ЭтотОбъект`.
    unpacked: HashSet<String>,
    /// Изменились перехватчики расширений.
    has_overrides: bool,
    /// Изменилось то, от чего зависят любые вызовы.
    pub is_everything: bool,
}

/// Имя после последней точки в двух видах: одни правила сравнивают имена без учёта
/// регистра, другие ещё и без учёта формы Unicode.
fn method_keys(name: &str) -> (String, String) {
    let method = match name.rsplit_once('.') {
        Some((_, method)) => method,
        None => name,
    };
    (lower(method), name_key(method))
}

/// Имена процедур, которых стало больше или меньше.
fn changed_names<'a>(old: &'a [Procedure], new: &'a [Procedure]) -> HashSet<&'a str> {
    let mut counts: BTreeMap<(&str, bool, bool), i64> = BTreeMap::new();
    for (procedures, step) in [(old, -1), (new, 1)] {
        for row in procedures {
            let key = (row.name.as_str(), row.is_exported, row.is_override);
            let count = counts.get(&key).copied().unwrap_or(0);
            counts.insert(key, count + step);
        }
    }
    let mut out = HashSet::new();
    for ((name, _, _), count) in counts {
        if count != 0 {
            out.insert(name);
        }
    }
    out
}

impl Changes {
    /// Учитывает правку, появление или удаление одного файла.
    pub fn add(&mut self, path: &str, old: Option<State>, new: Option<State>) {
        let (was, is) = (rows_of(&old), rows_of(&new));
        self.has_overrides = self.has_overrides || has_override(was) || has_override(is);
        if was != is {
            self.paths.insert(path.to_string());
            for name in changed_names(was, is) {
                let (low, key) = method_keys(name);
                self.methods.insert(low);
                self.methods.insert(key);
            }
        }
        if old.is_none() || new.is_none() {
            self.unpacked.extend(unpacked_module(path));
            if let Some(name) = common_module_name(path) {
                self.modules.insert(lower(name.as_str()));
            }
            // Вложенный модуль отменяет все методы одноимённых.
            if is_nested(path) && module_key(path).is_some() {
                self.is_everything = true;
            }
        }
        if shared_of(&old) != shared_of(&new) {
            self.is_everything = true;
        }
    }

    /// Нужно ли заново строить рёбра подписок, форм и расширений при той же выгрузке.
    pub fn touches_layers(&self) -> bool {
        self.has_overrides || !self.paths.is_empty()
    }

    /// Могли ли измениться адреса вызовов хоть где-то, судя по самим вызовам.
    pub fn has_names(&self) -> bool {
        !self.methods.is_empty() || !self.modules.is_empty()
    }

    /// Мог ли измениться адрес вызова `callee`.
    pub fn touches_call(&self, callee: &str) -> bool {
        let (low, key) = method_keys(callee);
        if self.methods.contains(low.as_str()) || self.methods.contains(key.as_str()) {
            return true;
        }
        if self.modules.is_empty() {
            return false;
        }
        let receiver = match callee.split_once('.') {
            Some((receiver, _)) => lower(receiver),
            None => return false,
        };
        match after_module(receiver.as_str()) {
            Some(rest) if self.modules.contains(rest) => true,
            _ => self.modules.contains(receiver.as_str()),
        }
    }

    /// Модули, чей парный модуль изменился: у формы это модуль объекта, у расширения —
    /// модуль основы. `old` и `new` — модули метаданных до и после правки.
    pub fn paired(
        &self,
        files: &[SourceFile],
        old: &[MetadataModule],
        new: &[MetadataModule],
    ) -> HashSet<String> {
        let mut out = self.unpacked.clone();
        if self.has_form_owner() {
            for file in files {
                for path in form_owner_object_module_candidates(file.path.as_str()) {
                    if self.paths.contains(path.as_str()) {
                        out.insert(file.path.to_string());
                    }
                }
            }
        }
        if self.paths.is_empty() && old == new {
            return out;
        }
        let was = ModuleMap::new(old);
        let is = ModuleMap::new(new);
        for module in new {
            let path = match &module.code_path {
                Some(path) => path.as_str(),
                None => continue,
            };
            let base = is.base_module_path(new, path);
            let is_changed = match &base {
                Some(base) => self.paths.contains(base.as_str()),
                None => false,
            };
            if is_changed || base != was.base_module_path(old, path) {
                out.insert(path.to_string());
            }
        }
        for module in old {
            // Модуль мог пропасть из метаданных вместе с основой, а файл остаться.
            if let Some(path) = &module.code_path {
                if was.base_module_path(old, path.as_str())
                    != is.base_module_path(new, path.as_str())
                {
                    out.insert(path.clone());
                }
            }
        }
        out
    }

    fn has_form_owner(&self) -> bool {
        for path in &self.paths {
            if path.ends_with("ObjectModule.bsl") || path.ends_with(".obj.bsl") {
                return true;
            }
        }
        false
    }
}

fn rows_of<'a>(state: &Option<State<'a>>) -> &'a [Procedure] {
    match state {
        Some(state) => state.procedures,
        None => &[],
    }
}

fn shared_of<'a>(state: &Option<State<'a>>) -> Option<&'a str> {
    match state {
        Some(state) => match &state.file.shared {
            Some(shared) => Some(shared.as_str()),
            None => None,
        },
        None => None,
    }
}
