//! Вид модуля по пути, модуль объекта формы, фабрики внутри модуля: тесты оригинала.

use ci_bsl_graph::ballast::METADATA_COLLECTIONS;
use ci_bsl_graph::forms::form_owner_object_module_candidates;
use ci_bsl_graph::local_factories::{argument_places, is_wrapper, parameter_position};
use ci_bsl_graph::modules::{classify_module, common_module_name};
use ci_bsl_graph::receivers::Context;
use ci_bsl_graph::tokens::lex;
use std::collections::{HashMap, HashSet};

const TEST_OBJ: &str = "DataProcessors/Обр/Ext/ObjectModule.bsl";
const TEST_FORM: &str = "DataProcessors/Обр/Forms/Форма/Ext/Form/Module.bsl";
const TEST_CM: &str = "CommonModules/Общий/Ext/Module.bsl";

fn classified(path: &str) -> (&str, Option<String>, Option<String>) {
    let found = classify_module(path);
    (found.kind, found.owner, found.folder)
}

#[test]
fn module_kind_is_taken_from_path() {
    assert_eq!(
        classified("base/CommonModules/ОбщегоНазначения/Ext/Module.bsl"),
        ("common", Some("ОбщегоНазначения".to_string()), None)
    );
    // Раскладка 1C:EDT — без каталога Ext.
    assert_eq!(
        classified("src/CommonModules/ОбщегоНазначения/Module.bsl"),
        ("common", Some("ОбщегоНазначения".to_string()), None)
    );
    assert_eq!(
        classified("base/Catalogs/Контрагенты/Ext/ManagerModule.bsl"),
        (
            "manager",
            Some("Контрагенты".to_string()),
            Some("Catalogs".to_string())
        )
    );
    assert_eq!(
        classified("src/Documents/ЗаказКлиента/ManagerModule.bsl"),
        (
            "manager",
            Some("ЗаказКлиента".to_string()),
            Some("Documents".to_string())
        )
    );
    // Модуль формы — ни общий, ни менеджера.
    assert_eq!(
        classified("base/Catalogs/Контрагенты/Forms/ФормаЭлемента/Ext/Form/Module.bsl"),
        ("other", None, None)
    );
}

#[test]
fn metadata_collections_have_english_pairs() {
    let ru = METADATA_COLLECTIONS
        .iter()
        .filter(|c| !c.is_ascii())
        .count();
    let en = METADATA_COLLECTIONS.iter().filter(|c| c.is_ascii()).count();
    assert_eq!(ru, en, "у каждой коллекции метаданных две формы");
    for c in ["FilterCriteria", "DefinedTypes"] {
        assert!(METADATA_COLLECTIONS.contains(&c), "{c}");
    }
}

#[test]
fn form_owner_candidates_layouts() {
    assert_eq!(form_owner_object_module_candidates(TEST_FORM), [TEST_OBJ]);
    // 1C:EDT — между `/Forms/<Форма>/` и `Module.bsl` ничего нет.
    assert_eq!(
        form_owner_object_module_candidates("src/DataProcessors/Обр/Forms/Форма/Module.bsl"),
        ["src/DataProcessors/Обр/ObjectModule.bsl"]
    );
    // Внешняя обработка или отчёт: два кандидата.
    assert_eq!(
        form_owner_object_module_candidates("external/Обр/Form/Форма/Form.obj.bsl"),
        [
            "external/Обр/ExternalDataProcessor.obj.bsl",
            "external/Обр/ExternalReport.obj.bsl"
        ]
    );
    // Не модуль формы объекта — кандидатов нет.
    assert!(form_owner_object_module_candidates("CommonForms/Ф/Ext/Form/Module.bsl").is_empty());
    assert!(form_owner_object_module_candidates(TEST_OBJ).is_empty());
    assert!(form_owner_object_module_candidates(TEST_CM).is_empty());
}

/// Объекты и формы с именами служебных папок (issue_71).
#[test]
fn reserved_names_in_designer_paths() {
    for object in ["Forms", "CommonForms", "CommonModules"] {
        let module = format!("Catalogs/{object}/Forms/Forms/Ext/Form/Module.bsl");
        assert_eq!(
            form_owner_object_module_candidates(&module),
            [format!("Catalogs/{object}/Ext/ObjectModule.bsl")]
        );
        assert_eq!(classified(&module).0, "other");
    }
    assert_eq!(
        classified("src/Catalogs/Ext/ManagerModule.bsl"),
        ("manager", Some("Ext".into()), Some("Catalogs".into()))
    );
    assert_eq!(
        common_module_name("base/CommonModules/CommonModules/Ext/Module.bsl").as_deref(),
        Some("CommonModules")
    );
    assert_eq!(
        common_module_name("src/CommonModules/Ext/Module.bsl").as_deref(),
        Some("Ext")
    );
}

#[test]
fn only_proven_local_factories_are_accepted() {
    let known = HashMap::from([("commonmodule".to_string(), false)]);
    let context = Context {
        qualifiers: HashMap::from([("common".to_string(), known)]),
        bare: HashMap::new(),
        globals: HashSet::new(),
        module_vars: HashSet::new(),
    };
    let checked = r#"Функция ОбщийМодуль(Имя)
        Если Метаданные.ОбщиеМодули.Найти(Имя) <> Неопределено Тогда
            УстановитьБезопасныйРежим(Истина);
            Модуль = Вычислить(Имя);
        Иначе
            Модуль = Неопределено;
        КонецЕсли;
        Если ТипЗнч(Модуль) <> Тип("ОбщийМодуль") Тогда
            ВызватьИсключение "Ошибка";
        КонецЕсли;
        Возврат Модуль;
    КонецФункции"#;
    assert!(is_wrapper(&lex(checked), &context));
    let other = checked.replace("Вычислить(Имя)", "Вычислить(Другое)");
    assert!(!is_wrapper(&lex(&other), &context));
    for body in [
        "Return 42;",
        "Return Common.CommonModule(Other);",
        "Return Eval(Name);",
        "Return Common.CommonModule(Name).Other();",
        "Return Unknown.CommonModule(Name);",
    ] {
        let text = format!("Function CommonModule(Name) {body} EndFunction");
        assert!(!is_wrapper(&lex(&text), &context), "{body}");
    }
}

#[test]
fn ambiguous_arguments_and_mutable_parameters_are_rejected() {
    for s in [
        "Handle();",
        "Handle(Other());",
        "Handle(M); Handle();",
        "Handle(M.Field);",
        "Obj.Handle(M);",
    ] {
        assert!(argument_places(&lex(s), "handle", 0).is_none(), "{s}");
    }
    for s in [
        "Procedure Handle(M) Export M.Open();",
        "Procedure Handle(M) M = Other; M.Open();",
        "Procedure Handle(M) Change(M); M.Open();",
        "Procedure Handle(M=Undefined) M.Open();",
        "Procedure Handle(M) #If Client Then M.Open();",
    ] {
        assert!(parameter_position(&lex(s), "m").is_none(), "{s}");
    }
}
