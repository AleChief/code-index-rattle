//! Встроенный язык не различает регистр имён, а виды объектов называют и по-русски: ответ
//! инструментов и привязок от написания не зависит (тесты оригинала 1.29.1, #234, #240, #241).

mod support;

use ci_bsl_tools::common::resolve_object_name;
use ci_bsl_tools::names::{
    META_FORMS, OBJECT_FOLDERS, RU_KINDS, english_kind, normalize_object_ref, sql_object_ref,
};
use ci_json::Json;
use support::{Loader, Tables, answer};

/// Ответ инструмента: поле `result`, а где его нет — ответ целиком.
fn ask(tables: &Tables, tool: &str, args: &str) -> Json {
    let found = answer(&tables.repo(), tool, &Json::parse(args).unwrap());
    match found.get("result") {
        Some(result) => result.clone(),
        None => found,
    }
}

fn number(value: &Json, key: &str) -> i64 {
    let found = value.get(key).and_then(|found| found.as_i64());
    found.unwrap_or_else(|| panic!("нет {key}: {}", value.to_text()))
}

fn text<'a>(value: &'a Json, key: &str) -> &'a str {
    let found = value.get(key).and_then(|found| found.as_str());
    found.unwrap_or_else(|| panic!("нет {key}: {}", value.to_text()))
}

fn quote(text: &str) -> String {
    Json::text(text).to_text()
}

const FUNCTIONS: &str = "file_id name line_start line_end";
const GRAPH: &str = "caller_proc_key callee_proc_name callee_proc_key call_type";

// ── find_path_bsl ─────────────────────────────────────────────────────────

/// Регистр имени в `from`, `to` и в самом коде на путь не влияет.
#[test]
fn path_ignores_name_case() {
    let mut loader = Loader::default();
    loader.rows(
        "files",
        "id path language",
        r#"[[1,"М/Module.bsl","bsl"],[2,"Р/Module.bsl","bsl"]]"#,
    );
    loader.rows(
        "functions",
        FUNCTIONS,
        r#"[[1,"Начать",1,2],[1,"Средняя",3,4],[2,"Расш_Цель",1,2]]"#,
    );
    loader.rows(
        "calls",
        "file_id caller callee line",
        r#"[[1,"Начать","СРЕДНЯЯ",1],[1,"Средняя","ЦЕЛЬ",3]]"#,
    );
    loader.rows(
        "proc_call_graph",
        GRAPH,
        r#"[["form::О.Х::Ф::ПриОткрытии","О.Х::Ф::Начать","М/Module.bsl::Начать","form_event"],
            ["М/Module.bsl::Начать","СРЕДНЯЯ","М/Module.bsl::Средняя","direct"],
            ["М/Module.bsl::Средняя","ЦЕЛЬ",null,"direct"],
            ["Цель","Расш_Цель","Р/Module.bsl::Расш_Цель","extension_override"]]"#,
    );
    let tables = loader.finish("");
    for (from, to, edges) in [
        ("Начать", "Средняя", 1),
        ("НАЧАТЬ", "средняя", 1),
        ("м/module.bsl::начать", "М/Module.bsl::СРЕДНЯЯ", 1),
        ("приоткрытии", "средняя", 2),
        ("начать", "цель", 2),
        // Перехват записан именем исходного метода, вызов — другим регистром.
        ("начать", "расш_цель", 3),
        // Цель — обработчик формы под именем, каким его хранит граф.
        ("ПриОткрытии", "о.х::ф::начать", 1),
    ] {
        let args = format!(r#"{{"from":"{from}","to":"{to}","max_depth":5}}"#);
        let found = ask(&tables, "find_path_bsl", &args);
        let path = found.get("path").and_then(|path| path.as_array());
        assert_eq!(
            path.map(|path| path.len()),
            Some(edges),
            "{from} → {to}: {}",
            found.to_text()
        );
    }
}

/// Начальный ключ в ответе — как в графе; процедуры чужого модуля полный ключ не находит.
#[test]
fn path_reports_the_declared_key() {
    let mut loader = Loader::default();
    loader.rows(
        "files",
        "id path language",
        r#"[[1,"m.bsl","bsl"],[2,"n.bsl","bsl"]]"#,
    );
    loader.rows(
        "functions",
        FUNCTIONS,
        r#"[[1,"Верх",1,2],[1,"Середина",3,4],[2,"Низ",1,2]]"#,
    );
    loader.rows(
        "proc_call_graph",
        GRAPH,
        r#"[["m.bsl::Верх","Середина","m.bsl::Середина","direct"],
            ["m.bsl::Середина","Общий.НИЗ","n.bsl::Низ","direct"]]"#,
    );
    let tables = loader.finish("");
    for (from, to) in [
        ("Верх", "Низ"),
        ("верх", "НИЗ"),
        ("m.bsl::ВЕРХ", "n.bsl::низ"),
    ] {
        let args = format!(r#"{{"from":"{from}","to":"{to}","max_depth":3}}"#);
        let found = ask(&tables, "find_path_bsl", &args);
        assert_eq!(text(&found, "from_key"), "m.bsl::Верх", "{from} → {to}");
        assert_eq!(found.get("path").unwrap().as_array().unwrap().len(), 2);
    }
    let found = ask(
        &tables,
        "find_path_bsl",
        r#"{"from":"n.bsl::верх","to":"низ"}"#,
    );
    assert_eq!(found.get("from_found"), Some(&Json::Bool(false)));
    assert_eq!(found.get("to_found"), Some(&Json::Bool(true)));
}

// ── query_call_sites и get_node_structure ─────────────────────────────────

const MODULE: &str = "base/Documents/X/Ext/ObjectModule.bsl";

/// Модули с текстом; в каждом одна процедура, её имя — во втором поле.
fn modules(rows: &[(&str, &str, &str)]) -> Loader {
    let mut loader = Loader::default();
    let mut id = 0;
    for (path, name, source) in rows {
        id += 1;
        loader.rows(
            "files",
            "id path language",
            &format!(r#"[[{id},"{path}","bsl"]]"#),
        );
        loader.rows(
            "file_contents",
            "file_id content_blob",
            &format!("[[{id},{}]]", quote(source)),
        );
        let lines = source.lines().count();
        loader.rows(
            "functions",
            FUNCTIONS,
            &format!(r#"[[{id},"{name}",1,{lines}]]"#),
        );
    }
    loader
}

#[test]
fn structural_tools_ignore_name_case() {
    let source = "Процедура Тест()\n    ВЫЗЫВАЕМАЯ(); Общий.Расчет();\nКонецПроцедуры\n";
    let mut loader = modules(&[(MODULE, "Тест", source)]);
    loader.rows(
        "calls",
        "file_id caller callee line",
        r#"[[1,"Тест","ВЫЗЫВАЕМАЯ",2],[1,"Тест","Общий.Расчет",2],
            [1,"Тест","().Метод",2]]"#,
    );
    let tables = loader.finish("");
    for (args, count) in [
        (r#"{"callee":"Вызываемая"}"#, 1),
        (r#"{"callee":"общий.расчет"}"#, 1),
        (r#"{"callee":"МЕТОД"}"#, 1),
        (r#"{"caller":"тест"}"#, 3),
        (r#"{"callee":"вызываемая","caller":"ТЕСТ"}"#, 1),
        (r#"{"callee":"НетТакой"}"#, 0),
    ] {
        let found = ask(&tables, "query_call_sites", args);
        assert_eq!(number(&found, "count"), count, "{args}");
    }
    let found = ask(&tables, "get_node_structure", r#"{"name":"тест"}"#);
    assert_eq!(text(&found, "procedure"), "Тест");
    assert_eq!(number(&found, "calls_count"), 3);
}

/// Имя в другом регистре не меняет ни полных чисел, ни признака продолжения.
#[test]
fn node_structure_pages_variables_for_any_case() {
    let source = "Процедура Тест()\n    Перем А, Б, В;\nКонецПроцедуры\n";
    let tables = modules(&[(MODULE, "Тест", source)]).finish("");
    let declared = ask(
        &tables,
        "get_node_structure",
        r#"{"name":"Тест","limit":2}"#,
    );
    assert_eq!(number(&declared, "variables_count"), 3);
    assert_eq!(declared.get("truncated"), Some(&Json::Bool(true)));
    for args in [
        r#"{"name":"ТЕСТ","limit":2}"#.to_string(),
        format!(r#"{{"name":"тест","path":"{MODULE}","limit":2}}"#),
    ] {
        assert_eq!(ask(&tables, "get_node_structure", &args), declared);
    }
}

/// Модуль с точным написанием имени важнее модуля, где оно отличается регистром.
#[test]
fn node_structure_prefers_the_exact_spelling() {
    let first = "base/CommonModules/А/Ext/Module.bsl";
    let second = "base/CommonModules/Б/Ext/Module.bsl";
    let tables = modules(&[
        (first, "ТЕСТ", "Процедура ТЕСТ()\nКонецПроцедуры\n"),
        (second, "Тест", "Процедура Тест()\nКонецПроцедуры\n"),
    ])
    .finish("");
    for (name, path) in [("Тест", second), ("ТЕСТ", first), ("тест", first)] {
        let args = format!(r#"{{"name":"{name}"}}"#);
        let found = ask(&tables, "get_node_structure", &args);
        assert_eq!(text(&found, "path"), path, "{name}");
    }
}

// ── Привязки ──────────────────────────────────────────────────────────────

fn kinds(tables: &Tables, name: &str) -> Vec<String> {
    let args = Json::Array(vec![Json::text(name)]);
    let found = answer(&tables.repo(), "fn:declarative_bindings", &args);
    let mut out = Vec::new();
    for binding in found.as_array().unwrap() {
        out.push(text(binding, "kind").to_string());
    }
    out
}

#[test]
fn bindings_ignore_name_case() {
    let mut loader = Loader::default();
    loader.rows(
        "files",
        "id path language",
        r#"[[1,"Catalogs/Т/Forms/Ф/Ext/Form/Module.bsl","bsl"],
            [2,"Documents/Д/Ext/ObjectModule.bsl","bsl"],
            [3,"CommonModules/М/Ext/Module.bsl","bsl"],
            [4,"Extensions/Р/CommonModules/М/Ext/Module.bsl","bsl"]]"#,
    );
    loader.rows(
        "functions",
        "file_id name line_start line_end override_type override_target",
        r#"[[1,"ВЫБОРтовара",1,3,null,null],[2,"ОбработкаПРОВЕДЕНИЯ",1,3,null,null],
            [3,"ПриЗаписиОбъекта",1,3,null,null],[3,"Расчет",5,6,null,null],
            [4,"Расш_Расчет",1,3,"Вместо","РАСЧЕТ"]]"#,
    );
    loader.rows(
        "metadata_forms",
        "owner_full_name form_name handlers_json",
        &format!(
            r#"[["Catalogs.Т","Ф",{}]]"#,
            quote(r#"[{"event":"Выбор","handler":"ВыборТовара"}]"#)
        ),
    );
    loader.rows(
        "event_subscriptions",
        "name event handler_module handler_proc sources_json",
        r#"[["П","ПередЗаписью","CommonModule.М","ПРИзаписиобъекта","[]"]]"#,
    );
    loader.rows(
        "metadata_modules",
        "full_name object_name module_type code_path",
        r#"[["CommonModules.М.Module","CommonModules.М","Module","CommonModules/М/Ext/Module.bsl"]]"#,
    );
    let tables = loader.finish("");
    for (name, kind) in [
        ("выборТовара", "form_binding"),
        ("ВЫБОРтовара", "form_binding"),
        ("ОбработкаПроведения", "platform_convention"),
        ("приЗаписиОбъекта", "subscription"),
        ("расш_расчет", "extension_override"),
        ("расчет", "extension_override_target"),
    ] {
        assert_eq!(kinds(&tables, name), [kind], "{name}");
    }
    // Обработчик подписки объявлен в модуле, хотя записан другим регистром.
    let args = Json::Array(vec![Json::text("ПриЗаписиОбъекта")]);
    let found = answer(&tables.repo(), "fn:declarative_bindings", &args);
    assert_eq!(found.as_array().unwrap()[0].get("note"), None);
}

// ── Связи и обращения ─────────────────────────────────────────────────────

/// Определяемый тип и обобщённый узел как конец пути находятся в любом регистре.
#[test]
fn data_path_target_ignores_case() {
    let mut loader = Loader::default();
    loader.rows(
        "metadata_objects",
        "full_name meta_type name",
        r#"[["Document.Акт","Document","Акт"],["DefinedType.Инн","DefinedType","Инн"]]"#,
    );
    loader.rows(
        "data_links",
        "from_object from_path to_object to_object_key link_kind",
        r#"[["Document.Акт","ИНН","*DefinedType.Инн","*definedtype.инн","attr"],
            ["Document.Акт","Предмет","*CatalogRef","*catalogref","attr"]]"#,
    );
    let tables = loader.finish("");
    for to in [
        "*DefinedType.Инн",
        "*definedtype.ИНН",
        "*DEFINEDTYPE.инн",
        "*CATALOGref",
    ] {
        let args = format!(r#"{{"from":"document.АКТ","to":"{to}"}}"#);
        let found = ask(&tables, "find_data_path", &args);
        assert_eq!(found.get("found"), Some(&Json::Bool(true)), "{to}");
    }
}

/// Обращение, записанное в коде другим регистром, — тот же объект.
#[test]
fn profile_counts_usages_in_any_case() {
    let mut loader = Loader::default();
    loader.rows(
        "metadata_objects",
        "full_name meta_type name",
        r#"[["Catalog.Склад1А","Catalog","Склад1А"],["Catalog.Склад_А","Catalog","Склад_А"]]"#,
    );
    loader.rows(
        "metadata_code_usages",
        "object_ref object_ref_key usage_kind file_path line",
        r#"[["Catalog.Склад1А.Template.Ценник","catalog.склад1а.template.ценник","template","form.bsl",1],
            ["Catalog.СКЛАД1А","catalog.склад1а","manager","form.bsl",1]]"#,
    );
    let tables = loader.finish("");
    for (name, total) in [("Склад1А", 2), ("СКЛАД1а", 2), ("Склад_А", 0)] {
        let args = format!(r#"{{"full_name":"Catalog.{name}"}}"#);
        let found = ask(&tables, "get_object_profile", &args);
        let links = found.get("data_links").unwrap();
        let usage = links.get("usage_channels").unwrap();
        assert_eq!(number(usage, "code_total"), total, "{name}");
    }
}

// ── Русские имена видов ───────────────────────────────────────────────────

fn named(names: &[&str]) -> Loader {
    let mut loader = Loader::default();
    for name in names {
        let kind = name.split('.').next().unwrap();
        loader.rows(
            "metadata_objects",
            "full_name meta_type name",
            &format!(r#"[["{name}","{kind}","{name}"]]"#),
        );
    }
    loader
}

#[test]
fn object_name_accepts_russian_kinds() {
    let tables = named(&[
        "CommonModule.Общий",
        "Role.Полная",
        "DefinedType.Сумма",
        "CommonModule.Роль",
        "Subsystem.Продажи",
        "Subsystem.Продажи.Subsystem.Опт",
        "Report.Остатки.Template.Схема",
    ])
    .finish("");
    for (given, expected) in [
        ("ОбщийМодуль.Общий", Some("CommonModule.Общий")),
        ("общиемодули.ОБЩИЙ", Some("CommonModule.Общий")),
        ("Роль.Полная", Some("Role.Полная")),
        ("ОпределяемыйТип.Сумма", Some("DefinedType.Сумма")),
        // Имя объекта, похожее на вид, не переводится.
        ("ОбщийМодуль.Роль", Some("CommonModule.Роль")),
        ("Подсистема.Продажи", Some("Subsystem.Продажи")),
        (
            "Подсистема.Продажи.Подсистема.Опт",
            Some("Subsystem.Продажи.Subsystem.Опт"),
        ),
        (
            "Отчет.Остатки.Макет.Схема",
            Some("Report.Остатки.Template.Схема"),
        ),
        ("ОбщийМодуль.НетТакого", None),
        ("Выдумка.Общий", None),
    ] {
        let found = resolve_object_name(&tables.data, given);
        assert_eq!(found.as_deref(), expected, "{given}");
    }
}

#[test]
fn literals_accept_russian_kinds() {
    for (given, expected) in [
        ("Роль.Полная", Some("Role.Полная")),
        ("ОбщийМодуль.%", Some("CommonModule.%")),
        ("ОбщиеМодули.Общий", Some("CommonModules.Общий")),
        (
            "Report.Остатки.Макет.Схема",
            Some("Report.Остатки.Template.Схема"),
        ),
        (
            "Подсистема.Продажи.Подсистема.Опт",
            Some("Subsystem.Продажи.Subsystem.Опт"),
        ),
        ("CommonModules.Роль", None),
        (
            "ВнешнийОтчет.Свод (a.b/x)",
            Some("ExternalReport.Свод (a.b/x)"),
        ),
        ("ВнешниеОбработки.%", Some("ExternalDataProcessors.%")),
        ("Роль", None),
        // В запросе сравнивается точное написание, как у остальных видов.
        ("роль.Полная", None),
    ] {
        assert_eq!(sql_object_ref(given).as_deref(), expected, "{given}");
    }
}

/// У каждого вида объекта, который попадает в индекс, есть английское имя по папке, и отбор по
/// виду понимает его в любом регистре.
#[test]
fn every_folder_leads_to_its_kind() {
    for (folder, kind) in OBJECT_FOLDERS.iter() {
        assert_eq!(english_kind(folder), Some(*kind), "{folder}");
        assert_eq!(english_kind(&kind.to_lowercase()), Some(*kind), "{kind}");
    }
    for (one, many, english) in RU_KINDS.iter() {
        assert_eq!(english_kind(one), Some(*english), "{one}");
        assert_eq!(english_kind(&many.to_uppercase()), Some(*english), "{many}");
    }
    // У каждого вида есть и русское имя.
    for (_, kind) in OBJECT_FOLDERS.iter() {
        let is_named = RU_KINDS.iter().any(|row| row.2 == *kind)
            || META_FORMS.iter().any(|row| row.0 == *kind);
        assert!(is_named, "{kind}");
    }
}

#[test]
fn nested_kinds_are_translated_but_names_are_not() {
    for (given, expected) in [
        ("Документы.Заказ", "Document.Заказ"),
        (
            "Подсистема.Продажи.Подсистема.Опт",
            "Subsystem.Продажи.Subsystem.Опт",
        ),
        ("Отчет.Остатки.Макет.Схема", "Report.Остатки.Template.Схема"),
        ("Документ.План.Задачи", "Document.План.Задачи"),
        ("Документ.План.Задачи.Срок", "Document.План.Задачи.Срок"),
        ("Документ.План.Макет", "Document.План.Макет"),
        ("ОбщийМодуль", "ОбщийМодуль"),
    ] {
        assert_eq!(normalize_object_ref(given), expected, "{given}");
    }
}

/// Русский вид подходит всем инструментам, которые спрашивают объект, и отбору `meta_type`.
#[test]
fn tools_accept_russian_kinds() {
    let mut loader = named(&["CommonModule.Общий", "Role.Полная", "Subsystem.Продажи"]);
    loader.rows(
        "role_rights",
        "role_name object_name right_name object_name_key",
        r#"[["Полная","Catalog.А","Read","catalog.а"]]"#,
    );
    let tables = loader.finish("");
    for (given, full_name) in [
        ("ОбщийМодуль.Общий", "CommonModule.Общий"),
        ("Подсистемы.Продажи", "Subsystem.Продажи"),
        ("роль.полная", "Role.Полная"),
    ] {
        for tool in ["get_object_profile", "get_object_structure"] {
            let args = format!(r#"{{"full_name":"{given}"}}"#);
            let found = ask(&tables, tool, &args);
            assert_eq!(text(&found, "full_name"), full_name, "{tool} {given}");
        }
    }
    let found = ask(&tables, "get_role_rights", r#"{"role":"Роли.Полная"}"#);
    assert_eq!(text(&found, "role"), "Полная");
    let found = ask(
        &tables,
        "get_object_structure",
        r#"{"name_like":"Общий","meta_type":"ОбщиеМодули"}"#,
    );
    assert!(found.to_text().contains("CommonModule.Общий"));
}
