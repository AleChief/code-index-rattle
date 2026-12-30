//! Граф по базам, набранным вручную: те тесты оригинала, которые не собирали граф целиком и
//! поэтому не попали в `original_graph.rs`.

use ci_base::index::{Category, FileEntry, Index};
use ci_base::types::{ParsedCall, ParsedFunction};
use ci_bsl_base::{BslData, EventSubscription, MetadataForm, MetadataModule};
use std::collections::BTreeMap;

#[derive(Default)]
struct Repo {
    files: BTreeMap<String, FileEntry>,
    data: BslData,
}

impl Repo {
    fn file(&mut self, path: &str) -> &mut FileEntry {
        self.files
            .entry(path.to_string())
            .or_insert_with(|| FileEntry {
                path: path.to_string(),
                language: "bsl".to_string(),
                ..FileEntry::default()
            })
    }

    fn function(&mut self, path: &str, name: &str, args: &str) {
        let (name, args) = (name.to_string(), Some(args.to_string()));
        let function = ParsedFunction {
            name,
            args,
            ..ParsedFunction::default()
        };
        self.file(path).parsed.functions.push(function);
    }

    fn calls(&mut self, path: &str, caller: &str, callees: &[&str]) {
        for callee in callees {
            let (caller, callee) = (caller.to_string(), callee.to_string());
            self.file(path).parsed.calls.push(ParsedCall {
                caller,
                callee,
                line: 1,
            });
        }
    }

    fn module(&mut self, object_name: &str, module_type: &str, code_path: &str) {
        self.data.modules.push(MetadataModule {
            full_name: format!("{object_name}.{module_type}"),
            object_name: object_name.to_string(),
            module_type: module_type.to_string(),
            code_path: Some(code_path.to_string()),
            ..MetadataModule::default()
        });
    }

    /// Рёбра `(вызываемая, адрес, вид)` в порядке таблицы.
    fn edges(mut self) -> Vec<(String, Option<String>, String)> {
        let index = Index::build(String::new(), self.files.into_values().collect());
        ci_bsl_graph::collect(&index, &mut self.data);
        let edges = self.data.call_graph.into_iter();
        edges
            .map(|e| {
                let key = e.callee_proc_key.map(|key| key.to_string());
                (e.callee_proc_name.to_string(), key, e.call_type.to_string())
            })
            .collect()
    }
}

fn edge(callee: &str, key: Option<&str>, kind: &str) -> (String, Option<String>, String) {
    (
        callee.to_string(),
        key.map(|key| key.to_string()),
        kind.to_string(),
    )
}

#[test]
fn non_direct_edges_get_callee_address() {
    let (common, form) = (
        "CommonModules/М/Ext/Module.bsl",
        "Documents/X/Forms/Ф/Ext/Form/Module.bsl",
    );
    let mut repo = Repo::default();
    repo.function(common, "П", "() Экспорт");
    repo.function(form, "ПриОткрытии", "()");
    repo.module("CommonModules.М", "Module", common);
    repo.module("Documents.X.Form.Ф", "FormModule", form);
    repo.data.subscriptions.push(EventSubscription {
        event: "ПриЗаписи".to_string(),
        handler_module: "М".to_string(),
        handler_proc: "П".to_string(),
        ..EventSubscription::default()
    });
    repo.data.forms.push(MetadataForm {
        owner_full_name: "Documents.X".to_string(),
        form_name: "Ф".to_string(),
        handlers_json: Some(r#"[{"event":"ПриОткрытии","handler":"ПриОткрытии"}]"#.to_string()),
        source_paths_json: r#"["Documents/X/Forms/Ф/Ext/Form.xml"]"#.to_string(),
        ..MetadataForm::default()
    });
    assert_eq!(
        repo.edges(),
        [
            edge(
                "М.П",
                Some("CommonModules/М/Ext/Module.bsl::П"),
                "subscription"
            ),
            edge(
                "Documents.X::Ф::ПриОткрытии",
                Some("Documents/X/Forms/Ф/Ext/Form/Module.bsl::ПриОткрытии"),
                "form_event"
            ),
        ]
    );
}

#[test]
fn platform_function_keeps_edge_without_address() {
    let mut repo = Repo::default();
    let path = "CommonModules/М/Ext/Module.bsl";
    repo.function(path, "П", "()");
    repo.calls(path, "П", &["Число", "Число"]);
    assert_eq!(repo.edges(), [edge("Число", None, "platform")]);
}

#[test]
fn addresses_are_given_only_to_unambiguous_calls() {
    let document = "Documents/Реализация/Ext/ObjectModule.bsl";
    let mut repo = Repo::default();
    repo.function(document, "ОбработкаПроведения", "()");
    repo.function(document, "МестныйПомощник", "()");
    repo.function(
        "CommonModules/Util/Ext/Module.bsl",
        "ОбщийУникальный",
        "() Экспорт",
    );
    repo.function("CommonModules/A/Ext/Module.bsl", "Дубликат", "() Экспорт");
    repo.function("CommonModules/B/Ext/Module.bsl", "Дубликат", "() Экспорт");
    repo.function("CommonModules/Модуль/Ext/Module.bsl", "Метод", "() Экспорт");
    let callees = [
        "МестныйПомощник",
        "ОбщийУникальный",
        "Дубликат",
        "Модуль.Метод",
        "Модуль.НетТакого",
    ];
    repo.calls(document, "ОбработкаПроведения", &callees);
    assert_eq!(
        repo.edges(),
        [
            edge("Дубликат", None, "direct"),
            edge(
                "МестныйПомощник",
                Some("Documents/Реализация/Ext/ObjectModule.bsl::МестныйПомощник"),
                "direct"
            ),
            edge(
                "Модуль.Метод",
                Some("CommonModules/Модуль/Ext/Module.bsl::Метод"),
                "direct"
            ),
            edge("Модуль.НетТакого", None, "direct"),
            edge(
                "ОбщийУникальный",
                Some("CommonModules/Util/Ext/Module.bsl::ОбщийУникальный"),
                "direct"
            ),
        ]
    );
}

/// Имя объекта модуля делится на владельца и форму так же, как в оригинале, поэтому часть форм
/// своего модуля не находит.
#[test]
fn form_module_is_found_by_the_name_of_its_object() {
    for (owner, form, object, is_found) in [
        ("CommonForms.Ф", "Ф", "CommonForms.Ф", true),
        ("CommonForms.Ф", "Ф", "CommonForms.Ф.Form.Ф", false),
        ("CommonForms.Ф", "У", "CommonForms.Ф.Form.У", false),
        ("CommonForms.Ф", "У", "CommonForms.Ф", false),
        ("Catalogs.А", "У", "Catalogs.А.Form.У", true),
        ("Catalogs.Form", "У", "Catalogs.Form.Form.У", false),
    ] {
        let path = "М/Module.bsl";
        let mut repo = Repo::default();
        repo.function(path, "О", "()");
        repo.module(object, "FormModule", path);
        repo.data.forms.push(MetadataForm {
            owner_full_name: owner.to_string(),
            form_name: form.to_string(),
            handlers_json: Some(r#"[{"event":"С","handler":"О"}]"#.to_string()),
            source_paths_json: r#"["Form.xml"]"#.to_string(),
            ..MetadataForm::default()
        });
        let key = if is_found {
            Some("М/Module.bsl::О")
        } else {
            None
        };
        let callee = format!("{owner}::{form}::О");
        assert_eq!(repo.edges(), [edge(&callee, key, "form_event")], "{object}");
    }
}

#[test]
fn form_call_resolves_to_own_object_module() {
    let object = "DataProcessors/Обр/Ext/ObjectModule.bsl";
    let form = "DataProcessors/Обр/Forms/Форма/Ext/Form/Module.bsl";
    let common = "CommonModules/Общий/Ext/Module.bsl";
    let mut repo = Repo::default();
    repo.function(object, "Метод", "() Экспорт");
    repo.function(object, "Локальный", "()");
    repo.function(common, "Метод", "() Экспорт");
    let callees = [
        "ОбработкаОбъект.Метод",
        "ОбработкаОбъект.Локальный",
        "Запрос.Выполнить",
        "Общий.Метод",
    ];
    repo.calls(form, "ПриСоздании", &callees);
    // Неэкспортный метод модуля объекта и метод платформы отсеяны.
    assert_eq!(
        repo.edges(),
        [
            edge(
                "ОбработкаОбъект.Метод",
                Some(&format!("{object}::Метод")),
                "direct"
            ),
            edge("Общий.Метод", Some(&format!("{common}::Метод")), "direct"),
        ]
    );
}

/// Ребро с вызывающей: `(вызывающая, вызываемая, адрес, вид)`.
type Row = [String; 4];

impl Repo {
    fn rows(mut self) -> Vec<Row> {
        let index = Index::build(String::new(), self.files.into_values().collect());
        ci_bsl_graph::collect(&index, &mut self.data);
        let mut rows = Vec::new();
        for e in self.data.call_graph {
            let key = e.callee_proc_key.map(|key| key.to_string());
            rows.push([
                e.caller_proc_key.to_string(),
                e.callee_proc_name.to_string(),
                key.unwrap_or_default(),
                e.call_type.to_string(),
            ]);
        }
        rows
    }

    fn subscription(&mut self, module: &str, procedure: &str) {
        self.data.subscriptions.push(EventSubscription {
            event: "OnWrite".to_string(),
            handler_module: module.to_string(),
            handler_proc: procedure.to_string(),
            ..EventSubscription::default()
        });
    }
}

/// Регистр процедуры не важен, префикс `CommonModule.` необязателен, а одноимённые процедуры в
/// модулях двух областей адреса не дают.
#[test]
fn subscription_handlers_are_found_in_any_case() {
    let mut repo = Repo::default();
    for name in ["ПриЗаписи", "Общая", "Соседняя"] {
        repo.function("base/М.bsl", name, "()");
    }
    repo.function("ext/М.bsl", "ОБЩАЯ", "()");
    repo.module("CommonModules.М", "Module", "base/М.bsl");
    repo.module("CommonModules.М", "Module", "ext/М.bsl");
    repo.data.modules[1].extension_name = Some("ext".to_string());
    for (module, procedure) in [
        ("CommonModule.М", "ПРИЗАПИСИ"),
        ("М", "ПриЗаписи"),
        ("CommonModule.М", "Общая"),
        ("CommonModule.М", "НетТакой"),
        ("", ""),
    ] {
        repo.subscription(module, procedure);
    }
    let found = Some("base/М.bsl::ПриЗаписи");
    assert_eq!(
        repo.edges(),
        [
            edge("CommonModule.М.ПРИЗАПИСИ", found, "subscription"),
            edge("М.ПриЗаписи", found, "subscription"),
            edge("CommonModule.М.Общая", None, "subscription"),
            edge("CommonModule.М.НетТакой", None, "subscription"),
        ]
    );
}

/// В одном модуле имя, записанное как в подписке, важнее отличающегося регистром.
#[test]
fn exact_subscription_handler_wins_in_a_single_module() {
    let mut repo = Repo::default();
    repo.function("М.bsl", "ОБЩАЯ", "()");
    repo.function("М.bsl", "Общая", "()");
    repo.module("CommonModules.М", "Module", "М.bsl");
    repo.subscription("М", "Общая");
    repo.subscription("М", "общая");
    let found = Some("М.bsl::Общая");
    assert_eq!(
        repo.edges(),
        [
            edge("М.Общая", found, "subscription"),
            edge("М.общая", found, "subscription"),
        ]
    );
}

#[test]
fn form_handlers_are_found_in_any_case() {
    let path = "Documents/X/Forms/Ф/Ext/Form/Module.bsl";
    let mut repo = Repo::default();
    repo.function(path, "ПриОткрытии", "()");
    repo.function(path, "Дважды", "()");
    repo.function(path, "ДВАЖДЫ", "()");
    repo.module("Documents.X.Form.Ф", "FormModule", path);
    repo.data.forms.push(MetadataForm {
        owner_full_name: "Documents.X".to_string(),
        form_name: "Ф".to_string(),
        handlers_json: Some(
            r#"[{"event":"С1","handler":"ПРИОТКРЫТИИ"},{"event":"С2","handler":"дважды"}]"#
                .to_string(),
        ),
        source_paths_json: r#"["Documents/X/Forms/Ф/Ext/Form.xml"]"#.to_string(),
        ..MetadataForm::default()
    });
    let found = format!("{path}::ПриОткрытии");
    assert_eq!(
        repo.edges(),
        [
            edge(
                "Documents.X::Ф::ПРИОТКРЫТИИ",
                Some(found.as_str()),
                "form_event"
            ),
            edge("Documents.X::Ф::дважды", None, "form_event"),
        ]
    );
}

/// Встроенный язык регистр не различает: граф одного и того же кода, записанного другим
/// регистром, тот же. `add` на JavaScript остаётся отдельным именем.
#[test]
fn call_graph_does_not_depend_on_name_case() {
    let object = "DataProcessors/Обр/Ext/ObjectModule.bsl";
    let form = "DataProcessors/Обр/Forms/Форма/Ext/Form/Module.bsl";
    let manager = "Catalogs/Товары/Ext/ManagerModule.bsl";
    let graph = |up: bool| {
        let case = |name: &str| {
            if up {
                name.to_uppercase()
            } else {
                name.to_string()
            }
        };
        let mut repo = Repo::default();
        repo.function(object, "Метод", "() Экспорт");
        repo.function(manager, "Найти", "() Экспорт");
        repo.function("CommonModules/Общий/Ext/Module.bsl", "Число", "() Экспорт");
        repo.function(form, "Сервер", "()");
        repo.function(form, "Клиент", "()");
        repo.file(form).parsed.functions[1].docstring =
            Some(format!("procedure {}", case("&НаКлиенте")));
        for (caller, callee) in [
            ("Сервер", "Справочники.Товары.Найти"),
            ("Сервер", "Справочники.Товары.ПустаяСсылка"),
            ("Сервер", "ОбработкаОбъект.Метод"),
            ("Клиент", "ОбработкаОбъект.Метод"),
            ("Сервер", "Общий.НетТакого"),
            ("Сервер", "Таблица.Колонка"),
            ("Сервер", "ЗаполнитьЗначенияСвойств"),
            ("Сервер", "ОписаниеТипов"),
            ("Сервер", "Число"),
            ("Сервер", "ТекущаяДата"),
        ] {
            repo.calls(form, caller, &[case(callee).as_str()]);
        }
        repo.file("web/a.js").language = "javascript".to_string();
        repo.file("web/a.js").category = Category::Code;
        repo.calls("web/a.js", "run", &["add", "Add"]);
        let mut rows = repo.rows();
        for row in &mut rows {
            if !row[0].contains("a.js") {
                row[1] = row[1].to_lowercase();
            }
        }
        rows.sort();
        rows
    };
    let row = |caller: &str, callee: &str, key: &str, kind: &str| {
        let caller = if caller == "run" {
            format!("web/a.js::{caller}")
        } else {
            format!("{form}::{caller}")
        };
        [
            caller,
            callee.to_string(),
            key.to_string(),
            kind.to_string(),
        ]
    };
    let found = [
        row("Сервер", "общий.неттакого", "", "direct"),
        row(
            "Сервер",
            "обработкаобъект.метод",
            &format!("{object}::Метод"),
            "direct",
        ),
        row(
            "Сервер",
            "справочники.товары.найти",
            &format!("{manager}::Найти"),
            "direct",
        ),
        row("Сервер", "текущаядата", "", "platform"),
        row(
            "Сервер",
            "число",
            "CommonModules/Общий/Ext/Module.bsl::Число",
            "direct",
        ),
        row("run", "add", "", "direct"),
    ];
    let mut found = found.to_vec();
    found.sort();
    assert_eq!(graph(false), found);
    assert_eq!(graph(true), found);
}

/// Общий модуль без экспортных процедур — тоже модуль: вызов через его имя не ведёт в модуль
/// объекта формы.
#[test]
fn common_module_without_exports_is_not_the_form_object() {
    let object = "DataProcessors/Обр/Ext/ObjectModule.bsl";
    let form = "DataProcessors/Обр/Forms/Форма/Ext/Form/Module.bsl";
    let mut repo = Repo::default();
    repo.function(object, "Метод", "() Экспорт");
    repo.function("CommonModules/Пустой/Ext/Module.bsl", "Своя", "()");
    repo.calls(form, "П", &["Пустой.Метод", "МодульПустой.Метод"]);
    assert_eq!(repo.edges(), [edge("Пустой.Метод", None, "direct")]);
}

/// `ЭтотОбъект.Метод` и `ЭтаФорма.Метод` ведут в модуль вызывателя, а не в модуль объекта формы.
#[test]
fn own_module_receiver_leads_to_the_callers_module() {
    let object = "DataProcessors/Обр/Ext/ObjectModule.bsl";
    let form = "DataProcessors/Обр/Forms/Форма/Ext/Form/Module.bsl";
    let ordinary = "DataProcessors/Обр/Forms/Обычная/Ext/Form.bin";
    let common = "CommonModules/Общий/Ext/Module.bsl";
    let mut repo = Repo::default();
    for path in [object, form, ordinary, common] {
        repo.function(path, "Метод", "() Экспорт");
    }
    repo.function(form, "Локальный", "()");
    repo.function(object, "ТолькоВОбъекте", "() Экспорт");
    let calls = [
        "ЭтотОбъект.Метод",
        "этаформа.МЕТОД",
        "ThisForm.Метод",
        "ЭтотОбъект.Локальный",
        "ЭтотОбъект.ТолькоВОбъекте",
        "ЭтотОбъект.Закрыть",
    ];
    repo.calls(form, "П", &calls);
    repo.calls(object, "П", &["ThisObject.Метод"]);
    // `ЭтаФорма` вне формы — чужая форма в параметре.
    repo.calls(common, "П", &["ЭтотОбъект.Метод", "ЭтаФорма.Метод"]);
    repo.calls(ordinary, "П", &["ЭтотОбъект.Метод"]);
    let mut found = Vec::new();
    for row in repo.rows() {
        found.push(format!("{} {} {}", row[0], row[1], row[2]));
    }
    assert_eq!(
        found,
        [
            format!("{common}::П ЭтотОбъект.Метод {common}::Метод"),
            format!("{object}::П ThisObject.Метод {object}::Метод"),
            // В обычной форме `ЭтотОбъект` — объект.
            format!("{ordinary}::П ЭтотОбъект.Метод {object}::Метод"),
            format!("{form}::П ThisForm.Метод {form}::Метод"),
            format!("{form}::П ЭтотОбъект.Метод {form}::Метод"),
            // Нет в своём модуле — решает правило о модуле объекта.
            format!("{form}::П ЭтотОбъект.ТолькоВОбъекте {object}::ТолькоВОбъекте"),
            format!("{form}::П этаформа.МЕТОД {form}::Метод"),
        ]
    );
}

/// Модуль обычной формы бывает распакован рядом с её `Form.bin`: `ЭтотОбъект` в нём — объект.
#[test]
fn own_object_of_an_unpacked_ordinary_form_is_not_the_form() {
    let object = "bddRunner/bddRunner/Ext/ObjectModule.bsl";
    let form = "bddRunner/bddRunner/Forms/Форма/Ext/Form/Module.bsl";
    for is_ordinary in [true, false] {
        let mut repo = Repo::default();
        for path in [object, form] {
            repo.function(path, "Метод", "() Экспорт");
        }
        repo.function(form, "ТолькоВФорме", "() Экспорт");
        repo.calls(
            form,
            "П",
            &[
                "ЭтаФорма.Метод",
                "ЭтотОбъект.Метод",
                "ЭтотОбъект.ТолькоВФорме",
            ],
        );
        if is_ordinary {
            repo.function(
                "bddRunner/bddRunner/Forms/Форма/Ext/Form.bin",
                "Другая",
                "()",
            );
        }
        let mut found = Vec::new();
        for row in repo.rows() {
            found.push(format!("{} {}", row[1], row[2]));
        }
        let mut want = vec![format!("ЭтаФорма.Метод {form}::Метод")];
        if is_ordinary {
            // Процедура формы через объект недоступна: у такого вызова адреса нет.
            want.push(format!("ЭтотОбъект.Метод {object}::Метод"));
        } else {
            want.push(format!("ЭтотОбъект.Метод {form}::Метод"));
            want.push(format!("ЭтотОбъект.ТолькоВФорме {form}::ТолькоВФорме"));
        }
        assert_eq!(found, want);
    }
}
