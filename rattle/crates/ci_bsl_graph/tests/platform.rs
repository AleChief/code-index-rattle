//! Глобальные имена платформы, обработчики событий и виды модулей: тесты оригинала.

use ci_bsl_graph::module_constants::*;
use ci_bsl_graph::platform_conventions::*;
use ci_bsl_graph::platform_globals::*;

#[test]
fn list_has_no_duplicates_after_lowercasing() {
    let lower = platform_globals_lower();
    let raw: std::collections::BTreeSet<String> =
        PLATFORM_GLOBALS.iter().map(|n| n.to_lowercase()).collect();
    assert_eq!(
        lower.len(),
        raw.len(),
        "после сворачивания регистра должны остаться только уникальные имена"
    );
}

#[test]
fn known_platform_names_are_present() {
    for name in [
        "Число",
        "Дата",
        "НРег",
        "Окр",
        "ПоказатьВопрос",
        "НачалоДня",
    ] {
        assert!(
            PLATFORM_GLOBALS.contains(&name),
            "{name} обязана быть в списке платформенных"
        );
    }
}

/// Английский вариант языка: те же функции под английскими именами.
#[test]
fn english_platform_names_are_present() {
    let lower = platform_globals_lower();
    for name in [
        "Number",
        "NStr",
        "ValueIsFilled",
        "StrReplace",
        "TypeOf",
        "CurrentSessionDate",
        "ShowQueryBox",
        "BegOfDay",
        "Documents.AllRefsType",
        "Eval",
    ] {
        assert!(
            lower.contains(&name.to_lowercase()),
            "{name} обязана быть в списке платформенных"
        );
    }
}
#[test]
fn posting_handler_is_recognized_in_object_module() {
    let d = convention(
        "base/Documents/Реализация/Ext/ObjectModule.bsl",
        "ОбработкаПроведения",
    );
    assert!(d.is_some_and(|d| d.contains("проведение")));
}

#[test]
fn english_handlers_are_recognized_like_russian_ones() {
    let object = "base/Documents/GoodsIssueNote/Ext/ObjectModule.bsl";
    assert!(convention(object, "Posting").is_some_and(|d| d.contains("проведение")));
    assert!(convention(object, "BeforeWrite").is_some());
    assert!(
        convention(
            "base/Documents/GoodsIssueNote/Forms/DocumentForm/Ext/Form/Module.bsl",
            "OnCreateAtServer"
        )
        .is_some()
    );
    assert!(
        convention(
            "base/AccumulationRegisters/ProductStock/Ext/RecordSetModule.bsl",
            "OnWrite"
        )
        .is_some()
    );
    assert!(
        convention(
            "base/Catalogs/Products/Ext/ManagerModule.bsl",
            "FormGetProcessing"
        )
        .is_some()
    );
}

/// Таблицы сверены с синтакс-помощником: события, которых в нём нет, не
/// опознаются, а частые и прежде пропущенные — опознаются.
#[test]
fn tables_follow_the_syntax_helper() {
    let constant = "base/Constants/UseVAT/Ext/ValueManagerModule.bsl";
    assert!(convention(constant, "OnWrite").is_some());
    assert!(convention(constant, "ПередЗаписью").is_some());
    assert!(convention(constant, "ОбработкаПолученияДанныхВыбора").is_none());
    assert!(
        convention(
            "base/Reports/Sales/Ext/ObjectModule.bsl",
            "ПриКомпоновкеРезультата"
        )
        .is_some()
    );
    let manager = "base/Catalogs/Products/Ext/ManagerModule.bsl";
    assert!(convention(manager, "PresentationGetProcessing").is_some());
    assert!(convention(manager, "ОбработкаВыбора").is_none());
    let object = "base/Catalogs/Products/Ext/ObjectModule.bsl";
    assert!(convention(object, "ПриУстановкеНовогоКода").is_some());
    assert!(convention(object, "ПослеЗаписи").is_none());
    let form = "base/Catalogs/Products/Forms/ItemForm/Ext/Form/Module.bsl";
    assert!(convention(form, "AfterWrite").is_some());
    assert!(convention(form, "ПриЗагрузкеДанныхИзНастроекНаСервере").is_some());
}

/// Выгрузка Конфигуратора кладёт модуль команды в `.../Ext/CommandModule.bsl`.
#[test]
fn command_module_of_a_dump_is_recognized() {
    for path in [
        "base/Catalogs/Контрагенты/Commands/Открыть/Ext/CommandModule.bsl",
        "base/CommonCommands/Печать/Ext/CommandModule.bsl",
    ] {
        assert!(convention(path, "ОбработкаКоманды").is_some(), "{path}");
        assert!(convention(path, "CommandProcessing").is_some(), "{path}");
    }
}

/// Выгрузка 1C:EDT кладёт модуль прямо в папку объекта, без `Ext`:
/// `Documents/<Имя>/ObjectModule.bsl`, `…/Forms/<Форма>/Module.bsl`.
#[test]
fn edt_layout_modules_are_recognized() {
    for (path, name) in [
        (
            "src/Documents/Реализация/ObjectModule.bsl",
            "ОбработкаПроведения",
        ),
        (
            "src/Catalogs/Products/ManagerModule.bsl",
            "FormGetProcessing",
        ),
        (
            "src/InformationRegisters/Цены/RecordSetModule.bsl",
            "ПередЗаписью",
        ),
        ("src/Constants/UseVAT/ValueManagerModule.bsl", "OnWrite"),
        (
            "src/Documents/Заказ/Commands/Печать/CommandModule.bsl",
            "ОбработкаКоманды",
        ),
        (
            "src/Documents/Заказ/Forms/ФормаДокумента/Module.bsl",
            "ПриСозданииНаСервере",
        ),
        ("src/CommonForms/ВыборПериода/Module.bsl", "OnOpen"),
        ("src/Catalogs/Products/Forms/Ext/Module.bsl", "OnOpen"),
        ("src/CommonForms/Ext/Module.bsl", "OnOpen"),
    ] {
        assert!(convention(path, name).is_some(), "{path}");
    }
    // Общий модуль и модуль сервиса в EDT тоже `Module.bsl` — это не форма.
    for path in [
        "src/CommonModules/Обмен/Module.bsl",
        "src/HTTPServices/Обмен/Module.bsl",
    ] {
        assert_eq!(convention(path, "ПередЗаписью"), None, "{path}");
    }
}

/// Общая форма — тоже форма: `CommonForms/<Имя>/Ext/Form/Module.bsl`.
#[test]
fn common_form_module_is_recognized() {
    let form = "base/CommonForms/ВыборПериода/Ext/Form/Module.bsl";
    assert!(convention(form, "ПриСозданииНаСервере").is_some());
    assert!(convention(form, "NotificationProcessing").is_some());
    assert_eq!(convention(form, "ЗаполнитьПериод"), None);
}

/// Форму определяет хвост пути, а не первый сегмент `Forms`: слева от него
/// может не быть папки вида (выгрузка внешней обработки в корне репозитория),
/// а `Forms` и `CommonForms` бывают именами объектов.
#[test]
fn form_module_is_recognized_by_path_tail() {
    for path in [
        "Загрузка/Forms/Форма/Ext/Form/Module.bsl",
        "base/Catalogs/Forms/Forms/ФормаЭлемента/Ext/Form/Module.bsl",
        "base/Catalogs/CommonForms/Forms/ФормаЭлемента/Ext/Form/Module.bsl",
        "src/Catalogs/Forms/Forms/ФормаЭлемента/Module.bsl",
    ] {
        assert!(convention(path, "ПриОткрытии").is_some(), "{path}");
    }
    // Общий модуль и сервис с именем `Forms` формой не становятся.
    for path in [
        "base/CommonModules/Forms/Ext/Module.bsl",
        "base/HTTPServices/Forms/Ext/Module.bsl",
        "base/Bots/Forms/Ext/Module.bsl",
        "base/Bots/CommonForms/Ext/Module.bsl",
        "base/IntegrationServices/Forms/Ext/Module.bsl",
        "base/IntegrationServices/CommonForms/Ext/Module.bsl",
        "src/cf/CommonModules/Forms/Ext/Module.bsl",
        "src/cf/Bots/Forms/Ext/Module.bsl",
        "src/CommonModules/Forms/Module.bsl",
    ] {
        assert_eq!(convention(path, "ПриОткрытии"), None, "{path}");
    }
}

#[test]
fn misspelled_russian_names_are_matched_by_their_real_spelling() {
    let object = "base/Documents/Реализация/Ext/ObjectModule.bsl";
    assert!(convention(object, "ПриУстановкеНовогоНомера").is_some());
    let form = "base/Documents/Реализация/Forms/ФормаДокумента/Ext/Form/Module.bsl";
    for name in [
        "ПослеЗаписиНаСервере",
        "ПриПовторномОткрытии",
        "ОбработкаПроверкиЗаполненияНаСервере",
    ] {
        assert!(convention(form, name).is_some(), "{name}");
    }
}

#[test]
fn same_name_in_common_module_is_not_a_handler() {
    // `ПередЗаписью` в общем модуле — обычная процедура: её кто-то зовёт кодом.
    assert_eq!(
        convention("base/CommonModules/Обмен/Ext/Module.bsl", "ПередЗаписью"),
        None
    );
}

#[test]
fn form_and_command_modules_are_recognized() {
    assert!(
        convention(
            "base/Documents/X/Forms/ФормаДокумента/Ext/Form/Module.bsl",
            "ПриСозданииНаСервере"
        )
        .is_some()
    );
    assert!(
        convention(
            "base/Documents/X/Forms/ФормаДокумента/Ext/Form/Command/Module.bsl",
            "ОбработкаКоманды"
        )
        .is_some()
    );
    assert!(
        convention(
            "base/Documents/X/Ext/Command/Module.bsl",
            "ОбработкаКоманды"
        )
        .is_some()
    );
}

/// Имя в таблице записано в нижнем регистре (с ним сравнивается имя процедуры)
/// и встречается в ней один раз.
#[test]
fn table_names_are_lowercase_and_unique() {
    for (kind, table) in [
        ("object", OBJECT_HANDLERS),
        ("manager", MANAGER_HANDLERS),
        ("recordset", RECORDSET_HANDLERS),
        ("valuemanager", VALUE_MANAGER_HANDLERS),
        ("command", COMMAND_HANDLERS),
        ("form", FORM_HANDLERS),
    ] {
        let mut seen = std::collections::HashSet::new();
        for (name, _) in table {
            assert_eq!(*name, name.to_lowercase(), "{kind}: {name}");
            assert!(seen.insert(*name), "{kind}: повтор {name}");
        }
    }
}

#[test]
fn unknown_procedure_is_not_a_handler() {
    assert_eq!(
        convention("base/Documents/X/Ext/ObjectModule.bsl", "ЗаполнитьТовары"),
        None
    );
}
#[test]
fn module_type_lookup_works() {
    assert_eq!(
        module_type_by_filename("ManagerModule.bsl"),
        Some("ManagerModule")
    );
    assert_eq!(module_type_by_filename("Module.bsl"), Some("Module"));
    assert_eq!(
        module_type_by_filename("ObjectModule.bsl"),
        Some("ObjectModule")
    );
    assert_eq!(module_type_by_filename("Random.bsl"), None);
}

#[test]
fn property_id_lookup_works() {
    // Совпадает со словарём dbgs-debug
    assert_eq!(
        property_id_by_type("Module"),
        Some("d5963243-262e-4398-b4d7-fb16d06484f6")
    );
    assert_eq!(
        property_id_by_type("ManagerModule"),
        Some("d1b64a2c-8078-4982-8190-8f81aefda192")
    );
    assert_eq!(property_id_by_type("UnknownType"), None);
}

#[test]
fn all_module_types_have_property_ids() {
    // Каждый тип в BSL_FILE_MODULE_TYPE должен иметь property_id.
    // Защита от опечаток / расхождений между двумя списками.
    for (_file, mtype) in BSL_FILE_MODULE_TYPE {
        assert!(
            property_id_by_type(mtype).is_some(),
            "Тип модуля '{}' не имеет property_id — нарушена синхронизация словарей",
            mtype
        );
    }
}

#[test]
fn form_module_has_property_id_even_without_file() {
    // FormModule НЕ присутствует в BSL_FILE_MODULE_TYPE (модуль формы
    // лежит в Forms/<Name>/Ext/Form/Module.bsl и определяется иначе),
    // но property_id для него обязан существовать.
    assert!(property_id_by_type("FormModule").is_some());
}
