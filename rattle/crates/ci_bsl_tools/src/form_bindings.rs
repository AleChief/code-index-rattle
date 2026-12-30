//! Обработчики форм: процедуру вызывает платформа по записи в описании формы, поэтому
//! в графе вызовов её вызывающих нет.
//!
//! Связь ищется по файлу модуля, а не по имени обработчика: `ПриОткрытии` встречается в
//! сотнях форм.

use crate::BslRepo;
use crate::externals::external_form_owner;
use crate::json::{object, parse, parse_texts, set, str_of, text};
use crate::names::{nfc, sql_like};
use crate::qualified_callers::places_in_any_case;
use ci_base::segment::Names;
use ci_bsl_graph::forms::form_dir;
use ci_json::Json;

/// Форма, которой принадлежит модуль.
struct FormLocation {
    /// `Catalogs.Контрагенты`, у общей формы — `CommonForms.<Имя>`.
    owner: String,
    name: String,
    /// Путь описания формы.
    descriptor: String,
}

impl FormLocation {
    /// Раскладки Конфигуратора (`…/Forms/Y/Ext/Form/Module.bsl`) и 1C:EDT
    /// (`…/Forms/Y/Module.bsl`); для прочих модулей — `None`.
    fn from_module_path(path: &str) -> Option<FormLocation> {
        let parts: Vec<&str> = path.split('/').collect();
        let (count, is_edt) = form_dir(&parts)?;
        let dir = parts.get(..count)?;
        let root = dir.join("/");
        // У обычной формы модуль и описание — один файл.
        let descriptor = if path.ends_with("/Ext/Form.bin") {
            path.to_string()
        } else if is_edt {
            format!("{root}/Form.form")
        } else {
            format!("{root}/Ext/Form.xml")
        };
        let name = *dir.get(count.checked_sub(1)?)?;
        let owner = if dir.get(count.checked_sub(2)?) == Some(&"CommonForms") {
            format!("CommonForms.{name}")
        } else {
            // Слева от `Forms` нужны папка вида и сам объект.
            let object = dir.get(count.checked_sub(3)?)?;
            let folder = dir.get(count.checked_sub(4)?)?;
            format!("{folder}.{object}")
        };
        // В таблице форм имена в NFC, а папки выгрузки с macOS бывают в разложенной форме.
        Some(FormLocation {
            owner: nfc(owner.as_str()),
            name: nfc(name),
            descriptor,
        })
    }

    /// Владелец, под которым форма записана в индексе. У внешних обработок и отчётов имя
    /// своё, по пути модуля его не узнать, поэтому форма ищется по файлу описания.
    fn stored(mut self, repo: &BslRepo) -> FormLocation {
        for row in repo.data.forms() {
            if row.owner_full_name != self.owner || row.form_name != self.name {
                continue;
            }
            let sources = parse_texts(row.source_paths_json.as_str());
            if sources.is_empty() || sources.contains(&self.descriptor) {
                return self;
            }
        }
        if let Some(owner) =
            external_form_owner(repo.data, self.name.as_str(), self.descriptor.as_str())
        {
            self.owner = owner;
        }
        self
    }
}

/// Кто вызывает: форма, вид привязки и элемент, если обработчик назначен ему.
fn caller_label(form: &FormLocation, event: &str, element: Option<&str>, binding: &str) -> String {
    let what = if binding == "command" {
        "команда"
    } else {
        "событие"
    };
    match element {
        Some(element) => {
            format!(
                "Форма {}/{}, элемент {element}, {what} {event}",
                form.owner, form.name
            )
        }
        None => format!("Форма {}/{}, {what} {event}", form.owner, form.name),
    }
}

/// Привязки процедуры в одной форме.
fn bindings_of_form(repo: &BslRepo, form: &FormLocation, name: &str) -> Vec<Json> {
    let mut out = Vec::new();
    let mut source = None;
    for row in repo.data.forms() {
        if row.owner_full_name == form.owner && row.form_name == form.name {
            source = row.handlers_json.as_deref();
            break;
        }
    }
    let handlers = match source {
        Some(source) => match parse(source) {
            Some(Json::Array(handlers)) => handlers,
            _ => return out,
        },
        None => return out,
    };
    let wanted = name.to_lowercase();
    // Путь описания даём, только если файл в индексе: он уходит в `dependent_files`.
    let is_indexed = repo.index.find(form.descriptor.as_str()).is_some();
    for handler in &handlers {
        let is_own = match str_of(handler, "source_path") {
            Some(path) => path == form.descriptor,
            None => true,
        };
        let callee = match str_of(handler, "handler") {
            Some(callee) => callee,
            None => continue,
        };
        if !is_own || callee.to_lowercase() != wanted {
            continue;
        }
        let event = str_of(handler, "event").unwrap_or("");
        let element = str_of(handler, "element");
        let is_command = str_of(handler, "kind") == Some("command");
        let binding = if is_command { "command" } else { "event" };
        let mut record = object(vec![
            ("kind", text("form_binding")),
            ("binding", text(binding)),
            (
                "caller",
                Json::String(caller_label(form, event, element, binding)),
            ),
            ("callee", text(callee)),
            ("event", text(event)),
        ]);
        if let Some(element) = element {
            set(&mut record, "element", text(element));
        }
        if is_indexed {
            set(&mut record, "path", text(form.descriptor.as_str()));
        }
        out.push(record);
    }
    out
}

/// Привязки по имени процедуры. Одна процедура — её привязки целиком; одноимённые в
/// нескольких формах — одна запись о том, как спросить про нужную форму.
pub fn form_bindings(repo: &BslRepo, name: &str) -> Vec<Json> {
    let mut confirmed: Option<(FormLocation, Vec<Json>)> = None;
    if name.is_empty() {
        return Vec::new();
    }
    for function in places_in_any_case(repo.index, Names::Functions, name) {
        let path = repo.index.files[function.file].path.as_str();
        if !sql_like("%/Forms/%", path, None)
            && !sql_like("%/CommonForms/%", path, None)
            && !sql_like("CommonForms/%", path, None)
        {
            continue;
        }
        let form = match FormLocation::from_module_path(path) {
            Some(form) => form.stored(repo),
            None => continue,
        };
        // Имя может просто повторяться: нужна запись в описании этой формы.
        let bindings = bindings_of_form(repo, &form, name);
        if bindings.is_empty() {
            continue;
        }
        if let Some((first, _)) = &confirmed {
            return vec![ambiguous_name(first, name)];
        }
        confirmed = Some((form, bindings));
    }
    match confirmed {
        Some((_, bindings)) => bindings,
        None => Vec::new(),
    }
}

/// Привязки процедуры, объявленной в модуле формы `path`.
pub fn form_bindings_of_module(repo: &BslRepo, name: &str, path: &str) -> Vec<Json> {
    match FormLocation::from_module_path(path) {
        Some(form) => bindings_of_form(repo, &form.stored(repo), name),
        None => Vec::new(),
    }
}

fn ambiguous_name(example: &FormLocation, name: &str) -> Json {
    object(vec![
        ("kind", text("form_binding_ambiguous")),
        ("callee", text(name)),
        (
            "caller",
            Json::String(format!(
                "Обработчик формы: имя «{name}» носит не одна процедура — они в разных формах, \
                 у каждой своя привязка"
            )),
        ),
        (
            "hint",
            Json::String(format!(
                "Поимённый список не отдаём: он ничего не говорит о нужной вам процедуре. \
                 Спросите обработчики КОНКРЕТНОЙ формы — образец вызова, форма в нём взята \
                 для примера: get_form_handlers(owner_full_name='{}', form_name='{}')",
                example.owner, example.name
            )),
        ),
    ])
}
