//! Репозиторий вместе с тем, что его язык знает о вызовах сверх индекса.

use crate::bindings::Bindings;
use crate::json::set;
use crate::unicode::nfc;
use ci_base::index::Index;
use ci_json::Json;
use std::collections::HashMap;

/// При большем числе находок подсказка о привязке вне кода не нужна.
pub const BINDING_HINT_HITS: usize = 3;

/// Репозиторий для вызова инструмента.
#[derive(Clone, Copy)]
pub struct Source<'a> {
    pub alias: &'a str,
    pub index: &'a Index,
    pub bindings: &'a dyn Bindings,
    /// Язык репозитория из настроек. `None` — определяется по файлам.
    pub language: Option<&'a str>,
}

impl<'a> Source<'a> {
    /// Язык репозитория: заданный главнее определённого.
    pub fn language(&self) -> Option<&'a str> {
        match self.language {
            Some(language) => Some(language),
            None => crate::view::language(self.index),
        }
    }

    pub fn is_bsl(&self) -> bool {
        self.language() == Some("bsl")
    }

    /// Действует ли сравнение имён без учёта регистра: язык запроса, иначе репозитория.
    pub fn wants_bsl(&self, asked: Option<&str>) -> bool {
        match asked {
            Some(asked) => asked == "bsl",
            None => self.is_bsl(),
        }
    }
}

/// Голое имя: буква или подчёркивание, дальше буквы, цифры и подчёркивания.
fn is_plain_identifier(text: &str) -> bool {
    let mut first = true;
    for c in text.chars() {
        let fits = if first {
            c.is_alphabetic()
        } else {
            c.is_alphanumeric()
        };
        if !fits && c != '_' {
            return false;
        }
        first = false;
    }
    !first
}

/// Привязка обработчика, имя которого код отдаёт платформе строкой.
const CALLBACK_KIND: &str = "callback_binding";

pub fn is_callback(binding: &Json) -> bool {
    match binding.get("kind") {
        Some(Json::String(kind)) => kind == CALLBACK_KIND,
        _ => false,
    }
}

/// Подсказка поисков: имя найдено раз-два, но процедуру вызывает платформа.
fn binding_hint(source: &Source, name: &str) -> Option<String> {
    if !is_plain_identifier(name) {
        return None;
    }
    let found = source.bindings.declarative_callers(source.index, name);
    // Подсказка — о записи в описании объекта, а здесь имя отдано строкой в коде: такие
    // записи есть только в ответах get_callers и get_call_tree.
    let first = found.iter().find(|binding| !is_callback(binding))?;
    // Расширение само называет следующий шаг, когда имя неоднозначно.
    if let Some(Json::String(next)) = first.get("hint") {
        return Some(format!(
            "У «{name}» есть привязка вне кода, вызова в коде нет. {next}"
        ));
    }
    Some(format!(
        "У «{name}» есть привязка вне кода: процедуру выполняет платформа по записи в описании \
         объекта, вызова в коде нет. Кто и по какому событию — \
         get_callers(function_name='{name}')."
    ))
}

/// Дописывает подсказку о привязке, если находок мало и другой подсказки нет.
pub fn add_binding_hint(
    extra: &mut Vec<(String, Json)>,
    source: &Source,
    name: &str,
    shown: usize,
) {
    if !extra.is_empty() || shown > BINDING_HINT_HITS {
        return;
    }
    if let Some(hint) = binding_hint(source, name) {
        set(extra, "hint", Json::String(hint));
    }
}

/// Вызов исходного метода из перехватчика `&Вместо`, в любом регистре.
pub fn is_proceed_call(callee: &str) -> bool {
    let key = nfc(callee).to_lowercase();
    key == "продолжитьвызов" || key == "proceedwithcall"
}

/// Адрес вызова: файл определения и имя процедуры.
pub type Target = (String, String);

/// Адреса вызовов по процедурам. Расширение спрашивают один раз на процедуру.
#[derive(Default)]
pub struct Targets {
    known: HashMap<(usize, String), HashMap<String, Target>>,
}

impl Targets {
    /// Куда ведёт вызов `written` из процедуры `caller` файла `file`.
    pub fn find(
        &mut self,
        source: &Source,
        file: usize,
        caller: &str,
        written: &str,
    ) -> Option<Target> {
        let key = (file, caller.to_string());
        if !self.known.contains_key(&key) {
            let path = crate::store::path_of(source.index, file);
            let found = source.bindings.bound_callees(source.index, path, caller);
            self.known.insert(key.clone(), found);
        }
        self.known.get(&key)?.get(written).cloned()
    }
}
