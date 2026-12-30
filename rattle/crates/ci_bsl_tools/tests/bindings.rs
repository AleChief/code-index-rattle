//! Привязки 1С: разбор путей модулей форм, строки с именем процедуры, описания сервисов.

mod support;

use ci_base::segment::Names;
use ci_bsl_tools::declarative_bindings::service_bindings;
use ci_bsl_tools::form_bindings::form_bindings_of_module;
use ci_bsl_tools::literals::contains_literal;
use ci_bsl_tools::qualified_callers::spellings;
use ci_json::Json;
use ci_tools::bindings::Bindings;
use support::{Loader, Tables};

/// Форма `owner`/`name` с описанием `descriptor`, у которой есть событие, команда и
/// событие элемента.
fn form(owner: &str, name: &str, descriptor: &str) -> Tables {
    let mut loader = Loader::default();
    loader.rows(
        "files",
        "id path language",
        &format!(r#"[[1,"{descriptor}","xml"]]"#),
    );
    let handlers = Json::text(
        r#"[{"event":"ПриОткрытии","handler":"Открыть"},
            {"event":"Заполнить","handler":"Заполнить","kind":"command"},
            {"event":"ПриИзменении","handler":"Пересчитать","element":"Сумма"}]"#,
    );
    let row = format!(r#"[["{owner}","{name}",{}]]"#, handlers.to_text());
    loader.rows(
        "metadata_forms",
        "owner_full_name form_name handlers_json",
        &row,
    );
    loader.finish("")
}

fn check_form(module: &str, owner: &str, name: &str, descriptor: &str) {
    let tables = form(owner, name, descriptor);
    let found = form_bindings_of_module(&tables.repo(), "Открыть", module);
    assert_eq!(found.len(), 1, "{module}");
    let caller = format!("Форма {owner}/{name}, событие ПриОткрытии");
    assert_eq!(
        found[0].get("caller").unwrap().as_str(),
        Some(caller.as_str())
    );
    assert_eq!(
        found[0].get("path").unwrap().as_str(),
        Some(descriptor),
        "{module}"
    );
}

#[test]
fn configurator_form_module_leads_to_its_descriptor() {
    for (dir, owner, name) in [
        (
            "base/Catalogs/Контрагенты/Forms/ФормаЭлемента",
            "Catalogs.Контрагенты",
            "ФормаЭлемента",
        ),
        (
            "base/CommonForms/ОбщаяФормаВыбора",
            "CommonForms.ОбщаяФормаВыбора",
            "ОбщаяФормаВыбора",
        ),
        // `Forms` бывает и именем объекта: форму определяет хвост пути.
        (
            "base/Catalogs/Forms/Forms/ФормаЭлемента",
            "Catalogs.Forms",
            "ФормаЭлемента",
        ),
    ] {
        check_form(
            &format!("{dir}/Ext/Form/Module.bsl"),
            owner,
            name,
            &format!("{dir}/Ext/Form.xml"),
        );
    }
}

#[test]
fn edt_form_module_leads_to_its_descriptor() {
    for (dir, owner) in [
        (
            "src/Documents/Заказ/Forms/ФормаДокумента",
            "Documents.Заказ",
        ),
        (
            "src/Catalogs/CommonForms/Forms/ФормаСписка",
            "Catalogs.CommonForms",
        ),
        ("src/Catalogs/Products/Forms/Ext", "Catalogs.Products"),
        ("src/CommonForms/Ext", "CommonForms.Ext"),
        ("src/Catalogs/Bots/Forms/Ext", "Catalogs.Bots"),
        (
            "src/Catalogs/CommonModules/Forms/Ext",
            "Catalogs.CommonModules",
        ),
        (
            "src/Catalogs/HTTPServices/Forms/Ext",
            "Catalogs.HTTPServices",
        ),
        ("src/Catalogs/WebServices/Forms/Ext", "Catalogs.WebServices"),
        (
            "src/Catalogs/IntegrationServices/Forms/Ext",
            "Catalogs.IntegrationServices",
        ),
        ("Catalogs/Products/Forms/Ext", "Catalogs.Products"),
        ("Catalogs/Bots/Forms/Ext", "Catalogs.Bots"),
        (
            "Catalogs/IntegrationServices/Forms/Ext",
            "Catalogs.IntegrationServices",
        ),
        (
            "src/ExternalDataSources/Shop/Tables/Bots/Forms/Ext",
            "Tables.Bots",
        ),
        (
            "ExternalDataSources/Shop/Tables/IntegrationServices/Forms/Ext",
            "Tables.IntegrationServices",
        ),
    ] {
        let name = dir.rsplit('/').next().unwrap();
        check_form(
            &format!("{dir}/Module.bsl"),
            owner,
            name,
            &format!("{dir}/Form.form"),
        );
    }
}

/// Владелец и имя, которые получились бы, прими разбор такой путь за форму.
#[test]
fn other_modules_are_not_forms() {
    for path in [
        "base/Catalogs/Контрагенты/Ext/ObjectModule.bsl",
        "base/CommonModules/ОбщегоНазначения/Ext/Module.bsl",
        "base/Catalogs/Контрагенты/Forms/ФормаЭлемента/Ext/Form/Command/Module.bsl",
        "Forms/Ф/Module.bsl",
        "Forms/Ext/Module.bsl",
        "Catalogs/CommonModules/Forms/Ext/Module.bsl",
        "Tables/HTTPServices/Forms/Ext/Module.bsl",
        "CommonModules/Forms/Ext/Module.bsl",
        "Bots/Forms/Ext/Module.bsl",
        "IntegrationServices/CommonForms/Ext/Module.bsl",
        "base/CommonModules/Forms/Ext/Module.bsl",
        "base/HTTPServices/CommonForms/Ext/Module.bsl",
        "base/WebServices/Forms/Ext/Module.bsl",
        "base/Bots/Forms/Ext/Module.bsl",
        "base/IntegrationServices/CommonForms/Ext/Module.bsl",
        "src/cf/CommonModules/Forms/Ext/Module.bsl",
        "src/cf/HTTPServices/Forms/Ext/Module.bsl",
        "src/cf/Bots/Forms/Ext/Module.bsl",
        "src/cf/IntegrationServices/Forms/Ext/Module.bsl",
    ] {
        let parts: Vec<&str> = path.split('/').collect();
        let mut loader = Loader::default();
        for pair in parts.windows(2) {
            for name in &parts {
                let row = format!(
                    r#"[["{}.{}","{name}","[{{\"event\":\"ПриОткрытии\",\"handler\":\"Открыть\"}}]"]]"#,
                    pair[0], pair[1]
                );
                loader.rows(
                    "metadata_forms",
                    "owner_full_name form_name handlers_json",
                    &row,
                );
            }
        }
        let tables = loader.finish("");
        assert!(
            form_bindings_of_module(&tables.repo(), "Открыть", path).is_empty(),
            "{path}"
        );
    }
}

#[test]
fn caller_names_the_command_and_the_element() {
    let module = "base/Documents/X/Forms/Ф/Ext/Form/Module.bsl";
    let tables = form("Documents.X", "Ф", "base/Documents/X/Forms/Ф/Ext/Form.xml");
    for (handler, caller) in [
        ("заполнить", "Форма Documents.X/Ф, команда Заполнить"),
        (
            "Пересчитать",
            "Форма Documents.X/Ф, элемент Сумма, событие ПриИзменении",
        ),
    ] {
        let found = form_bindings_of_module(&tables.repo(), handler, module);
        assert_eq!(found[0].get("caller").unwrap().as_str(), Some(caller));
    }
}

#[test]
fn literal_is_distinct_from_a_direct_call() {
    for literal in [
        r#"Handler.Procedure = "Alpha.Fill";"#,
        r#"Job.Insert("MethodName", "ALPHA.fill");"#,
    ] {
        assert!(contains_literal(literal, "alpha.fill"), "{literal}");
    }
    for other in [
        r#"Alpha.Fill(Undefined); // "Alpha.Fill""#,
        r#""Alpha.FillMore""#,
        r#""text ""Alpha.Fill"" text""#,
        "\"Alpha.Fill\n|more\"",
        "",
        "\"",
    ] {
        assert!(!contains_literal(other, "alpha.fill"), "{other}");
    }
}

#[test]
fn service_handler_is_read_from_its_own_element() {
    let http = "<HTTPMethod><Properties><Handler>Ответить</Handler></Properties></HTTPMethod>";
    let web =
        "<Operation><Properties><ProcedureName>Выполнить</ProcedureName></Properties></Operation>";
    for (folder, xml, name, is_named) in [
        ("HTTPServices", http, "ответить", true),
        ("WebServices", web, "Выполнить", true),
        ("WebServices", http, "Ответить", false),
        ("HTTPServices", web, "Выполнить", false),
        ("WebServices", web, "ЧужойМетод", false),
        ("CommonModules", http, "Ответить", false),
        ("HTTPServices", "<Handler>Ответить", "Ответить", false),
    ] {
        let mut loader = Loader::default();
        loader.rows(
            "files",
            "id path language",
            &format!(r#"[[1,"{folder}/С.xml","xml"]]"#),
        );
        loader.rows(
            "text_contents",
            "file_id content_blob",
            &format!(r#"[[1,"{xml}"]]"#),
        );
        let tables = loader.finish("");
        let found = service_bindings(&tables.repo(), &format!("{folder}/С/Ext/Module.bsl"), name);
        assert_eq!(found.is_some(), is_named, "{folder} {xml} {name}");
    }
}

/// Имена, которые отличаются только регистром: точное написание идёт первым, остальные по
/// порядку байтов. Так упорядочены ответы оригинала (`bsl_spellings`).
#[test]
fn exact_spelling_comes_first() {
    let mut loader = Loader::default();
    loader.rows("files", "id path language", r#"[[1,"M.bsl","bsl"]]"#);
    loader.rows(
        "calls",
        "file_id caller callee line",
        r#"[[1,"А","ПРОВЕРИТЬ",1],[1,"А","Проверить",2],[1,"А","проверить",3],[1,"А","Другая",4]]"#,
    );
    let tables = loader.finish("");
    let found = |name: &str| spellings(&tables.index, Names::Callees, name);
    assert_eq!(found("Проверить"), ["Проверить", "ПРОВЕРИТЬ", "проверить"]);
    assert_eq!(found("проверить"), ["проверить", "ПРОВЕРИТЬ", "Проверить"]);
    assert_eq!(found("ПроВерить"), ["ПРОВЕРИТЬ", "Проверить", "проверить"]);
}

/// Перехватчиков показывается пять: по пути файла, внутри файла — по имени, а не по
/// строке.
#[test]
fn overriders_go_by_path_and_name() {
    let mut loader = Loader::default();
    let files = r#"[[1,"ext/b.bsl","bsl"],[2,"ext/a.bsl","bsl"]]"#;
    loader.rows("files", "id path language", files);
    let columns = "file_id name line_start override_type override_target";
    let functions = r#"[[1,"Ж",1,"Перед","Т"],[1,"В",5,"После","Т"],[1,"Б",9,"Вместо","Т"],
        [1,"А",12,"Вместо","Другая"],[2,"Я",1,"Перед","Т"],[2,"Б",5,"Вместо","Т"],
        [2,"Б",9,"Перед","Т"]]"#;
    loader.rows("functions", columns, functions);
    let tables = loader.finish("");
    let repo = tables.repo();
    let mut found = Vec::new();
    for row in repo.declarative_callers(repo.index, "Т") {
        let cell = |key: &str| row.get(key).unwrap().as_str().unwrap().to_string();
        found.push([cell("path"), cell("extension_proc"), cell("override_type")].join(" "));
    }
    assert_eq!(
        found,
        [
            "ext/a.bsl Б Вместо",
            "ext/a.bsl Б Перед",
            "ext/a.bsl Я Перед",
            "ext/b.bsl Б Вместо",
            "ext/b.bsl В После",
        ]
    );
}
