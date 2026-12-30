//! Что язык знает о вызовах сверх индекса: привязки форм, подписок, заданий и вызовы
//! с квалификатором. Соответствует методам `LanguageProcessor` оригинала.
//!
//! `Ref` здесь — ссылка на вызов: `index.calls(file).get(item)`.

use ci_base::index::{Index, Ref};
use ci_json::Json;
use std::collections::HashMap;

/// Все методы по умолчанию отвечают «ничего не знаю», как у языков без расширения.
pub trait Bindings {
    /// Почему знание прочитано не полностью: ответ по нему неполон.
    fn problem(&self) -> Option<String> {
        None
    }

    /// Дописывает к привязкам событий форм их строки из XML.
    fn add_event_xml(&self, _index: &Index, _bindings: &mut Vec<Json>) {}

    /// Подсказка о ссылках, которые нельзя считать доказанными вызовами.
    fn indirect_call_hint(&self, _index: &Index, _name: &str) -> Option<String> {
        None
    }

    /// Кто вызывает процедуру по метаданным, без строки вызова в коде.
    fn declarative_callers(&self, _index: &Index, _name: &str) -> Vec<Json> {
        Vec::new()
    }

    /// То же для определения в файле `path`.
    fn bindings_of_definition(&self, _index: &Index, _name: &str, _path: &str) -> Vec<Json> {
        Vec::new()
    }

    /// Процедуры расширений, связанные с определением. Показывать первые пять.
    fn function_overrides(&self, _index: &Index, _name: &str, _path: &str) -> Vec<Json> {
        Vec::new()
    }

    /// Точки входа, подтверждённые по модулю и методу: задания и сервисы.
    fn indexed_entry_points(&self, _index: &Index, _path: &str, _name: &str) -> Vec<Json> {
        Vec::new()
    }

    /// Вызовы с квалификатором, которых поиск по голому имени не находит.
    fn qualified_callers(&self, _index: &Index, _name: &str) -> Vec<Ref> {
        Vec::new()
    }

    /// Прямые вызовы, привязанные графом к выбранным файлам определений.
    fn resolved_callers(
        &self,
        _index: &Index,
        _name: &str,
        _accept_path: &dyn Fn(&str) -> bool,
    ) -> Result<Vec<Ref>, String> {
        Err(NOT_BSL.to_string())
    }

    /// Вызовы процедуры из файла `path` и только её, без одноимённых.
    fn callers_of_definition(&self, _index: &Index, _name: &str, _path: &str) -> Vec<Ref> {
        Vec::new()
    }

    /// Процедуры (файл, имя), вызовы которых граф привязал к определениям `name`: те же
    /// рёбра, что отдаёт `bound_callees`, только с другого конца.
    fn addressed_callers(&self, _index: &Index, _name: &str) -> Vec<(String, String)> {
        Vec::new()
    }

    /// Вызов как записан в коде → (файл определения, имя).
    fn bound_callees(
        &self,
        _index: &Index,
        _caller_path: &str,
        _caller: &str,
    ) -> HashMap<String, (String, String)> {
        HashMap::new()
    }
}

/// Отбор по файлу определения у репозитория без языка 1С.
pub const NOT_BSL: &str = "callee_path_glob поддерживается только для BSL";

/// Язык без расширения.
pub struct NoBindings;

impl Bindings for NoBindings {}
