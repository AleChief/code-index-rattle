//! Таблицы по выгрузке 1C:EDT. Раскладки и ожидания — из `index_extras/tests.rs`
//! и `tests/event_subscriptions.rs`.

use common::{Repo, edt_stand, links, pairs};

mod common;

fn mdo(kind: &str, name: &str, body: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <mdclass:{kind} xmlns:mdclass=\"http://g5.1c.ru/v8/dt/metadata/mdclass\" uuid=\"x\">\n\
         <name>{name}</name>\n<synonym><key>ru</key><value>Синоним {name}</value></synonym>\n{body}\
         </mdclass:{kind}>"
    )
}

fn form(handler: &str) -> String {
    format!(
        r#"<form:Form xmlns:form="http://g5.1c.ru/v8/dt/form">
        <handlers><event>OnOpen</event><name>{handler}</name></handlers></form:Form>"#
    )
}

#[test]
fn namesake_subsystems() {
    let mut repo = Repo::new();
    edt_stand(&mut repo, "");
    for (path, items) in common::NAMESAKES {
        let name = path.rsplit('/').next().unwrap();
        let mut body = String::new();
        for item in *items {
            body.push_str(&format!("  <content>{item}</content>\n"));
        }
        repo.write(
            &format!("src/Subsystems/{path}/{name}.mdo"),
            &mdo("Subsystem", name, &body),
        );
    }
    let data = repo.collect();
    let mut found = links(&data, "subsystem_content");
    found.sort();
    assert_eq!(found, common::namesake_links());
}

#[test]
fn role_rights() {
    let mut repo = Repo::new();
    edt_stand(&mut repo, "");
    repo.write(
        "src/Roles/Бухгалтер/Rights.rights",
        r#"<Rights xmlns="http://v8.1c.ru/8.2/roles" xmlns:xsi="x" xsi:type="Rights">
    <object>
        <name>Catalog.Контрагенты</name>
        <right><name>Read</name><value>true</value></right>
        <right><name>Update</name><value>false</value></right>
    </object>
    <object>
        <name>Document.ЗаказКлиента</name>
        <right><name>Posting</name><value>true</value></right>
    </object>
</Rights>"#,
    );
    // Роль без файла прав проход не роняет.
    std::fs::create_dir_all(repo.path("src/Roles/ПустаяРоль")).unwrap();
    let data = repo.collect();
    let rows: Vec<(&str, &str, &str)> = data
        .role_rights
        .iter()
        .map(|row| {
            (
                row.role_name.as_str(),
                row.object_name_key.as_str(),
                row.right_name.as_str(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("Бухгалтер", "catalog.контрагенты", "Read"),
            ("Бухгалтер", "document.заказклиента", "Posting"),
        ]
    );
    assert_eq!(data.role_flags.len(), 1);
}

/// У общей формы нет папки `Forms`: она сама объект.
#[test]
fn common_form() {
    let mut repo = Repo::new();
    edt_stand(&mut repo, "");
    repo.write(
        "src/CommonForms/ВыборПериода/ВыборПериода.mdo",
        &mdo("CommonForm", "ВыборПериода", ""),
    );
    repo.write("src/CommonForms/ВыборПериода/Form.form", &form("Открыть"));
    let data = repo.collect();
    assert_eq!(data.forms.len(), 1);
    assert_eq!(data.forms[0].owner_full_name, "CommonForms.ВыборПериода");
    assert_eq!(data.forms[0].form_name, "ВыборПериода");
    assert_eq!(
        data.forms[0].handlers_json.as_deref(),
        Some("[{\"event\":\"ПриОткрытии\",\"handler\":\"Открыть\"}]")
    );
}

/// Имя папки над проектом на разбор не влияет.
#[test]
fn objects_named_forms() {
    for parent in ["plain", "Forms", "Commands"] {
        let mut repo = Repo::under(&format!("{parent}/proj"));
        edt_stand(&mut repo, "");
        repo.write(
            "src/CommonForms/Forms/Forms.mdo",
            &mdo("CommonForm", "Forms", ""),
        );
        repo.write(
            "src/Catalogs/Forms/Forms.mdo",
            &mdo(
                "Catalog",
                "Forms",
                "<forms uuid=\"nested\"><name>Forms</name></forms>",
            ),
        );
        repo.write("src/CommonForms/Forms/Form.form", "<Form/>");
        repo.write("src/Catalogs/Forms/Forms/Forms/Form.form", "<Form/>");
        let data = repo.collect();
        let rows: Vec<(&str, &str)> = data
            .forms
            .iter()
            .map(|row| (row.owner_full_name.as_str(), row.form_name.as_str()))
            .collect();
        assert_eq!(
            rows,
            [("Catalogs.Forms", "Forms"), ("CommonForms.Forms", "Forms")],
            "{parent}"
        );
    }
}

/// Форма основы и расширения — одна строка с путями; форма вне проекта EDT и
/// форма без объекта не берутся.
#[test]
fn shared_form() {
    let mut repo = Repo::new();
    edt_stand(&mut repo, "");
    edt_stand(&mut repo, "extensions/Feature/");
    let inner = "src/Catalogs/Товары/Forms/ItemForm/Form.form";
    repo.write(inner, &form("SharedOpen"));
    repo.write(&format!("extensions/Feature/{inner}"), &form("EditedOpen"));
    repo.write(
        "src/Catalogs/Товары/Forms/Control/Form.form",
        &form("ControlOpen"),
    );
    repo.write(&format!("other/{inner}"), &form("NotAnEdtProject"));
    repo.write("src/Catalogs/Удалён/Forms/Ф/Form.form", &form("NoObject"));
    let data = repo.collect();
    assert_eq!(data.forms.len(), 2);
    assert_eq!(data.forms[0].form_name, "Control");
    assert!(
        !data.forms[0]
            .handlers_json
            .clone()
            .unwrap_or_default()
            .contains("source_path")
    );
    assert_eq!(data.forms[1].form_name, "ItemForm");
    let handlers = data.forms[1].handlers_json.clone().unwrap_or_default();
    assert_eq!(
        handlers,
        format!(
            "[{{\"event\":\"ПриОткрытии\",\"handler\":\"EditedOpen\",\
             \"source_path\":\"extensions/Feature/{inner}\"}},\
             {{\"event\":\"ПриОткрытии\",\"handler\":\"SharedOpen\",\"source_path\":\"{inner}\"}}]"
        )
    );
}

#[test]
fn report_templates_and_schema() {
    let mut repo = Repo::new();
    edt_stand(&mut repo, "");
    repo.write(
        "src/Reports/Отчет/Отчет.mdo",
        &mdo(
            "Report",
            "Отчет",
            "<templates><name>Схема</name><synonym><key>ru</key><value>Схема компоновки</value>\
             </synonym><templateType>DataCompositionSchema</templateType></templates>\
             <templates><name>Печать</name></templates>",
        ),
    );
    repo.write(
        "src/Reports/Отчет/Templates/Схема/Template.dcs",
        common::DCS_WITH_QUERY,
    );
    repo.write(
        "src/Reports/Отчет/Templates/Печать/Template.mxlx",
        "mxlx-байты",
    );
    let data = repo.collect();
    assert_eq!(data.objects.len(), 2);
    assert_eq!(data.objects[0].full_name, "Report.Отчет.Template.Схема");
    assert_eq!(data.objects[0].synonym.as_deref(), Some("Схема компоновки"));
    let passport = data.objects[0].attributes_json.clone().unwrap_or_default();
    assert!(passport.contains("Template.dcs"), "{passport}");
    assert!(passport.contains("\"content_indexed\":true"), "{passport}");
    let passport = data.objects[1].attributes_json.clone().unwrap_or_default();
    // Вид макета по умолчанию EDT не пишет: это табличный документ.
    assert!(
        passport.contains("\"template_type\":\"SpreadsheetDocument\""),
        "{passport}"
    );
    assert!(passport.contains("табличный документ"), "{passport}");
    assert_eq!(data.dcs_schemas.len(), 1);
    assert_eq!(data.dcs_schemas[0].owner_full_name, "Report.Отчет");
    assert_eq!(
        links(&data, "dcs_query"),
        pairs(&[("Report.Отчет", "Catalog.Контрагенты")])
    );
}

#[test]
fn schema_of_a_common_template() {
    let mut repo = Repo::new();
    edt_stand(&mut repo, "");
    repo.write(
        "src/CommonTemplates/ОбщаяСхема/ОбщаяСхема.mdo",
        &mdo(
            "CommonTemplate",
            "ОбщаяСхема",
            "<templateType>DataCompositionSchema</templateType>",
        ),
    );
    repo.write(
        "src/CommonTemplates/ОбщаяСхема/Template.dcs",
        common::DCS_WITH_QUERY,
    );
    repo.object("CommonTemplate", "ОбщаяСхема");
    let data = repo.collect();
    assert_eq!(data.dcs_schemas.len(), 1);
    assert_eq!(
        data.dcs_schemas[0].owner_full_name,
        "CommonTemplate.ОбщаяСхема"
    );
    assert_eq!(data.dcs_schemas[0].data_sets_count, 1);
    assert_eq!(
        links(&data, "dcs_query"),
        pairs(&[("CommonTemplate.ОбщаяСхема", "Catalog.Контрагенты")])
    );
}

#[test]
fn adopted_subscription() {
    let mut repo = Repo::new();
    edt_stand(&mut repo, "");
    repo.write(
        "src/EventSubscriptions/ПриЗаписи/ПриЗаписи.mdo",
        &mdo(
            "EventSubscription",
            "ПриЗаписи",
            "<objectBelonging>Adopted</objectBelonging>\
             <source><types>DocumentObject.Расш1Документ</types></source>",
        ),
    );
    let data = repo.collect();
    assert_eq!(data.subscriptions.len(), 1);
    let row = &data.subscriptions[0];
    assert!(row.adopted);
    assert_eq!((row.name.as_str(), row.event.as_str()), ("ПриЗаписи", ""));
    assert_eq!(
        row.sources_json.as_deref(),
        Some("[\"cfg:DocumentObject.Расш1Документ\"]")
    );
    // Областей в этом формате нет.
    assert_eq!(row.owner.as_str(), "");
    assert_eq!(
        row.source_path.as_str(),
        "src/EventSubscriptions/ПриЗаписи/ПриЗаписи.mdo"
    );
}

/// Расширение идёт после основы, хотя его папка стоит раньше.
#[test]
fn second_project_goes_after_the_base() {
    let mut repo = Repo::new();
    edt_stand(&mut repo, "");
    edt_stand(&mut repo, "a/Feature/");
    repo.write(
        "a/Feature/src/Configuration/Configuration.mdo",
        &mdo(
            "Configuration",
            "Фича",
            "<configurationExtensionPurpose>AddOn</configurationExtensionPurpose>",
        ),
    );
    let rights = |name: &str| {
        format!(
            "<Rights><object><name>Catalog.{name}</name><right><name>Read</name><value>true</value></right></object></Rights>"
        )
    };
    repo.write(
        "a/Feature/src/Roles/ф_Роль/Rights.rights",
        &rights("ф_Склады"),
    );
    repo.write("src/Roles/Роль/Rights.rights", &rights("Товары"));
    let data = repo.collect();
    let roles: Vec<&str> = data
        .role_rights
        .iter()
        .map(|row| row.role_name.as_str())
        .collect();
    assert_eq!(roles, ["Роль", "ф_Роль"]);
}
