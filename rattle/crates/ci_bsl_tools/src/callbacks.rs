//! Обработчики, имя которых код отдаёт платформе строкой: `Новый ОписаниеОповещения("Имя",
//! ЭтотОбъект)` и `ПодключитьОбработчикОжидания("Имя", …)` (#251 оригинала).
//!
//! Имя в кавычках вызовом не является, поэтому рёбер графа здесь нет: это привязки, как у
//! обработчиков форм. Берутся только однозначные случаи: имя задано литералом целиком, а
//! модуль — `ЭтотОбъект`, `ЭтаФорма` или имя общего модуля. У обработчика ожидания модуля в
//! вызове нет, он известен только в модуле формы: из общего модуля платформа ищет имя среди
//! глобальных.

use crate::BslRepo;
use crate::json::{count, object, text};
use crate::literals::bodies_with;
use crate::names::name_key;
use crate::qualified_callers::places_in_any_case;
use ci_base::index::Ref;
use ci_base::segment::Names;
use ci_bsl_graph::forms::{is_form_module_path, is_ordinary_form_module};
use ci_bsl_graph::modules::common_module_name;
use ci_bsl_graph::tokens::{Token, back, is_new, lex, sym, word};
use ci_json::Json;
use std::collections::BTreeSet;

/// Привязок одного имени в ответе.
const MAX_SHOWN: usize = 20;
/// Сколько тел процедур и какого размера просматривать. Отбирает их указатель слов, поэтому до
/// предела доходит только имя, которое назначают сотнями.
const MAX_BODIES: usize = 500;
const MAX_BYTES: usize = 4 * 1024 * 1024;

/// Чей обработчик назван.
#[derive(Debug, Clone, PartialEq)]
enum Place {
    /// Модуль, где стоит сам код.
    Own,
    /// Общий модуль; имя — ключ `name_key`.
    Common(String),
}

/// Обработчик, названный в теле процедуры.
struct Named {
    place: Place,
    /// Что его назначило, как это пишут в коде.
    by: &'static str,
}

/// Лексемы аргумента `number` вызова, скобка которого стоит на месте `open`.
fn argument(tokens: &[Token], open: usize, number: usize) -> &[Token] {
    let mut depth = 0usize;
    let mut passed = 0;
    let mut start = open + 1;
    let mut at = open + 1;
    while at < tokens.len() {
        let symbol = match &tokens[at] {
            Token::Sym(symbol) => *symbol,
            _ => ' ',
        };
        match symbol {
            '(' | '[' => depth += 1,
            ')' | ']' if depth > 0 => depth -= 1,
            // Без закрывающей скобки код испорчен: аргумент не кончается и не берётся.
            ')' => {
                return if passed == number {
                    &tokens[start..at]
                } else {
                    &[]
                };
            }
            ';' => return &[],
            ',' if depth == 0 => {
                if passed == number {
                    return &tokens[start..at];
                }
                passed += 1;
                start = at + 1;
            }
            _ => {}
        }
        at += 1;
    }
    &[]
}

/// Аргумент — литерал с именем `key`.
fn is_literal(argument: &[Token], key: &str) -> bool {
    match argument {
        [Token::Str(value)] => name_key(value.trim()) == key,
        _ => false,
    }
}

/// Модуль, где стоит код.
struct Site {
    is_form: bool,
    is_ordinary_form: bool,
}

impl Site {
    /// Называет ли слово сам этот модуль. В обычной форме `ЭтотОбъект` — объект, а не форма,
    /// вне формы `ЭтаФорма` — обычное имя параметра.
    fn is_own(&self, name: &str) -> bool {
        match name {
            "этотобъект" | "thisobject" => !self.is_ordinary_form,
            "этаформа" | "thisform" => self.is_form,
            _ => false,
        }
    }
}

/// Модуль из аргумента: одно имя.
fn place_of(argument: &[Token], site: &Site) -> Option<Place> {
    match argument {
        [Token::Word(name)] if site.is_own(name.as_str()) => Some(Place::Own),
        [Token::Word(name)] => Some(Place::Common(name.clone())),
        _ => None,
    }
}

/// Обработчики `key`, названные в тексте процедуры.
fn named_in(body: &str, key: &str, site: &Site) -> Vec<Named> {
    let tokens = lex(body);
    let mut out = Vec::new();
    let mut at = 0;
    while at < tokens.len() {
        let open = at + 1;
        let is_call = sym(&tokens, open, '(');
        match word(&tokens, at) {
            "описаниеоповещения" | "notifydescription" | "callbackdescription"
                if is_call && is_new(word(&tokens, back(at, 1))) =>
            {
                // Вторая пара — обработчик ошибки.
                for first in [0, 3] {
                    if !is_literal(argument(&tokens, open, first), key) {
                        continue;
                    }
                    if let Some(place) = place_of(argument(&tokens, open, first + 1), site) {
                        let by = "Новый ОписаниеОповещения";
                        out.push(Named { place, by });
                    }
                }
            }
            "подключитьобработчикожидания" | "attachidlehandler" if is_call && site.is_form =>
            {
                let is_method = sym(&tokens, back(at, 1), '.');
                let is_own_method = is_method && site.is_own(word(&tokens, back(at, 2)));
                if (!is_method || is_own_method) && is_literal(argument(&tokens, open, 0), key) {
                    let by = "ПодключитьОбработчикОжидания";
                    let place = Place::Own;
                    out.push(Named { place, by });
                }
            }
            _ => {}
        }
        at += 1;
    }
    out
}

/// Файлы, где объявлена процедура.
struct Definitions {
    /// Все, где есть процедура с этим именем.
    all: BTreeSet<usize>,
    /// Общие модули: ключ имени модуля и файл.
    common: Vec<(String, usize)>,
}

impl Definitions {
    fn of(repo: &BslRepo, name: &str) -> Definitions {
        let mut all = BTreeSet::new();
        for at in places_in_any_case(repo.index, Names::Functions, name) {
            if repo.index.files[at.file].language == "bsl" {
                all.insert(at.file);
            }
        }
        let mut common = Vec::new();
        for file in &all {
            if let Some(module) = common_module_name(repo.index.files[*file].path.as_str()) {
                common.push((name_key(module.as_str()), *file));
            }
        }
        Definitions { all, common }
    }

    /// Файл обработчика, названного в файле `from`. `None` — процедуры там нет или общих
    /// модулей с этим именем несколько.
    fn find(&self, place: &Place, from: usize) -> Option<usize> {
        let wanted = match place {
            Place::Own if self.all.contains(&from) => return Some(from),
            Place::Own => return None,
            Place::Common(name) => name,
        };
        let mut found = None;
        for (module, file) in &self.common {
            if module == wanted {
                if found.is_some() {
                    return None;
                }
                found = Some(*file);
            }
        }
        found
    }
}

fn add_bodies(repo: &BslRepo, text: &str, out: &mut BTreeSet<(usize, usize)>) {
    for at in bodies_with(repo.index, text) {
        out.insert((at.file, at.item));
    }
}

/// Процедуры, где имя стоит сразу за словом назначения. Второй обработчик описания
/// оповещения находится по модулю за именем, но так же пишут и обычный вызов
/// `ПриСозданииНаСервере(ЭтотОбъект)`, поэтому слово назначения в теле нужно и тут.
fn candidates(repo: &BslRepo, name: &str, definitions: &Definitions) -> BTreeSet<(usize, usize)> {
    let notices = [
        "ОписаниеОповещения",
        "NotifyDescription",
        "CallbackDescription",
    ];
    let mut out = BTreeSet::new();
    for creator in notices {
        add_bodies(repo, format!("{creator} {name}").as_str(), &mut out);
    }
    for creator in ["ПодключитьОбработчикОжидания", "AttachIdleHandler"]
    {
        add_bodies(repo, format!("{creator} {name}").as_str(), &mut out);
    }
    let mut near = BTreeSet::new();
    for own in ["ЭтотОбъект", "ЭтаФорма", "ThisObject", "ThisForm"] {
        add_bodies(repo, format!("{name} {own}").as_str(), &mut near);
    }
    for (module, _) in &definitions.common {
        add_bodies(repo, format!("{name} {module}").as_str(), &mut near);
    }
    if near.is_empty() {
        return out;
    }
    let mut noticed = BTreeSet::new();
    for creator in notices {
        add_bodies(repo, creator, &mut noticed);
    }
    for body in &near {
        if noticed.contains(body) {
            out.insert(*body);
        }
    }
    out
}

/// Кто назначает процедуру `name` обработчиком. `path` — файл её определения, если нужна
/// только она, а не тёзки.
pub fn callback_bindings(repo: &BslRepo, name: &str, path: Option<&str>) -> Vec<Json> {
    let mut out = Vec::new();
    if name.is_empty() || name.contains('.') || name.contains(':') {
        return out;
    }
    let definitions = Definitions::of(repo, name);
    if definitions.all.is_empty() {
        return out;
    }
    let key = name_key(name);
    let mut bytes = MAX_BYTES;
    let mut total = 0;
    let mut is_partial = false;
    let mut seen = 0;
    for (file, item) in candidates(repo, name, &definitions) {
        let at = Ref { file, item };
        let Some(function) = repo.index.function(at) else {
            continue;
        };
        let body = repo.index.body(at.file, &function.body);
        if seen == MAX_BODIES || body.len() > bytes {
            is_partial = true;
            break;
        }
        seen += 1;
        bytes -= body.len();
        let caller_path = repo.index.files[at.file].path.as_str();
        let mut done: BTreeSet<&str> = BTreeSet::new();
        let site = Site {
            is_form: is_form_module_path(caller_path),
            is_ordinary_form: is_ordinary_form_module(repo.index, caller_path),
        };
        for named in named_in(body.as_str(), key.as_str(), &site) {
            let Some(file) = definitions.find(&named.place, at.file) else {
                continue;
            };
            let target = repo.index.files[file].path.as_str();
            if path.is_some_and(|path| path != target) || !done.insert(named.by) {
                continue;
            }
            total += 1;
            if out.len() >= MAX_SHOWN {
                continue;
            }
            out.push(object(vec![
                ("kind", text("callback_binding")),
                (
                    "caller",
                    Json::String(format!("{}(\"{name}\") в {}", named.by, function.name)),
                ),
                ("callee", text(name)),
                ("path", text(caller_path)),
                ("line", count(function.line_start)),
                ("definition", text(target)),
            ]));
        }
    }
    if total > out.len() || is_partial {
        let shown = out.len();
        let what = if is_partial {
            "просмотрены не все процедуры, где есть это имя".to_string()
        } else {
            format!("всего назначений {total}, показано {shown}")
        };
        out.push(object(vec![
            ("kind", text("callback_binding")),
            (
                "caller",
                Json::String(format!("Обработчик по имени строкой: {what}")),
            ),
            ("callee", text(name)),
            (
                "hint",
                Json::String(format!(
                    "Остальные назначения: grep_code по строке \"{name}\"."
                )),
            ),
        ]));
    }
    out
}
